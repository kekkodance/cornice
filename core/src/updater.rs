//! Per-component SemVer release checking, Ed25519 signature verification,
//! and minimal-restart delta updater.

use crate::ipc::{call_daemon, daemon_socket_exists};
use crate::json::{jstr, obj, Json, JsonParser};
use crate::state::{
    configured_repo, create_secure_temp_dir, merged_installed_versions, module_artifact_path,
    read_installed_map, trusted_pubkey_path, user_config_dir, user_share_dir, user_state_dir,
    write_atomic_file, write_installed_map, InstalledEntry, InstalledMap,
};
use crate::user_mods::{
    arcturus_ui_so_path, cheapdac_script_path, fresh_paint_so_path, laser_first_bin_path,
    passtrue_so_path, rechargeables_so_path, restart_steamvr, systemctl_user,
};
use std::cmp::Ordering as CmpOrdering;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

pub const UPDATER_UNIT: &str = "cornice-updater.service";
const UPDATE_INITIAL_DELAY: Duration = Duration::from_secs(15);
const UPDATE_RETRY_DELAY: Duration = Duration::from_secs(60);
const UPDATE_RETRY_MAX_DELAY: Duration = Duration::from_secs(3600);
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 3600);
const UPDATE_SLEEP_GRANULARITY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreIdent {
    Num(u64),
    Str(String),
}

impl Ord for PreIdent {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        match (self, other) {
            (PreIdent::Num(a), PreIdent::Num(b)) => a.cmp(b),
            (PreIdent::Num(_), PreIdent::Str(_)) => CmpOrdering::Less,
            (PreIdent::Str(_), PreIdent::Num(_)) => CmpOrdering::Greater,
            (PreIdent::Str(a), PreIdent::Str(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreIdent {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<PreIdent>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let s = s
            .strip_prefix('v')
            .or_else(|| s.strip_prefix('V'))
            .unwrap_or(s);
        let no_build = s.split_once('+').map(|(a, _)| a).unwrap_or(s);
        let (core, pre_opt) = match no_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (no_build, None),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next()?.parse::<u64>().ok()?;
        let patch = parts.next()?.parse::<u64>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let mut pre = Vec::new();
        if let Some(pre_str) = pre_opt {
            if pre_str.is_empty() {
                return None;
            }
            for id in pre_str.split('.') {
                if id.is_empty() {
                    return None;
                }
                if id.bytes().all(|b| b.is_ascii_digit()) {
                    pre.push(PreIdent::Num(id.parse::<u64>().ok()?));
                } else {
                    pre.push(PreIdent::Str(id.to_string()));
                }
            }
        }
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => CmpOrdering::Equal,
                (true, false) => CmpOrdering::Greater,
                (false, true) => CmpOrdering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

pub fn parse_release_tag(tag: &str) -> Option<(Option<&str>, SemVer)> {
    if tag.len() < 2
        || tag.len() > 64
        || tag.contains("..")
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return None;
    }
    if let Some(rest) = tag.strip_prefix('v') {
        if rest.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return SemVer::parse(tag).map(|ver| (None, ver));
        }
        return None;
    }
    let bytes = tag.as_bytes();
    for idx in 1..bytes.len().saturating_sub(2) {
        if bytes[idx] == b'-' && bytes[idx + 1] == b'v' && bytes[idx + 2].is_ascii_digit() {
            let prefix = &tag[..idx];
            if prefix
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_lowercase())
                && !prefix.ends_with('-')
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            {
                if let Some(ver) = SemVer::parse(&tag[idx + 1..]) {
                    return Some((Some(prefix), ver));
                }
            }
        }
    }
    None
}

pub fn is_valid_release_tag(tag: &str) -> bool {
    parse_release_tag(tag).is_some()
}

pub fn is_valid_update_target(target: &str) -> bool {
    if target == "catalog" || is_valid_release_tag(target) {
        return true;
    }
    if let Some(rest) = target.strip_prefix("batch:") {
        return !rest.is_empty()
            && target.len() <= 512
            && !target.contains("..")
            && rest.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'@' | b',' | b'+')
            });
    }
    false
}

fn parse_batch_component_ids(target: &str) -> Option<BTreeSet<String>> {
    let rest = target.strip_prefix("batch:")?;
    let mut ids = BTreeSet::new();
    for item in rest.split(',') {
        let (id, _) = item.split_once('@')?;
        if id.is_empty() {
            return None;
        }
        ids.insert(id.to_string());
    }
    (!ids.is_empty()).then_some(ids)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentRelease {
    pub id: String,
    pub name: String,
    pub version: String,
    pub tag: String,
    pub artifact: String,
    pub sha256: String,
    pub restart: String,
    pub scope: String,
    pub summary: String,
    pub pc_companion_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseManifest {
    pub tag: String,
    pub is_catalog: bool,
    pub components: Vec<ComponentRelease>,
}

fn is_hex_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_components_object(
    comps_obj: &[(String, Json)],
    default_tag: Option<&str>,
    require_sha256: bool,
) -> Result<Vec<ComponentRelease>, String> {
    let mut components = Vec::new();
    for (id, entry) in comps_obj {
        let name = entry
            .get("name")
            .and_then(Json::as_str)
            .unwrap_or(id)
            .to_string();
        let version = entry
            .get("version")
            .and_then(Json::as_str)
            .ok_or_else(|| format!("component {id} missing version"))?
            .to_string();
        if SemVer::parse(&version).is_none() {
            return Err(format!("invalid version for component {id}"));
        }
        let tag = entry
            .get("tag")
            .and_then(Json::as_str)
            .or(default_tag)
            .filter(|t| is_valid_release_tag(t))
            .ok_or_else(|| format!("component {id} missing valid tag"))?
            .to_string();
        let artifact = entry
            .get("artifact")
            .and_then(Json::as_str)
            .filter(|a| !a.is_empty() && !a.contains('/') && !a.contains(".."))
            .ok_or_else(|| format!("component {id} missing valid artifact"))?
            .to_string();
        let sha256 = entry
            .get("sha256")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string();
        if require_sha256 && !is_hex_sha256(&sha256) {
            return Err(format!("component {id} missing valid sha256"));
        }
        let restart = entry
            .get("restart")
            .and_then(Json::as_str)
            .unwrap_or("none")
            .to_string();
        let scope = entry
            .get("scope")
            .and_then(Json::as_str)
            .unwrap_or("user")
            .to_string();
        let summary = entry
            .get("summary")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string();
        let pc_companion_version = entry
            .get("pc_companion_version")
            .and_then(Json::as_str)
            .map(str::to_owned);
        components.push(ComponentRelease {
            id: id.clone(),
            name,
            version,
            tag,
            artifact,
            sha256,
            restart,
            scope,
            summary,
            pc_companion_version,
        });
    }
    Ok(components)
}

impl ReleaseManifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let parsed = JsonParser::parse(text).ok_or("Invalid manifest.json syntax")?;
        let tag = parsed
            .get("tag")
            .and_then(Json::as_str)
            .filter(|t| is_valid_release_tag(t))
            .ok_or("manifest.json missing valid tag")?
            .to_string();
        let comps_obj = parsed
            .get("components")
            .and_then(Json::as_obj)
            .ok_or("manifest.json missing components object")?;
        let components = parse_components_object(comps_obj, Some(&tag), false)?;
        Ok(Self {
            tag,
            is_catalog: false,
            components,
        })
    }

    pub fn parse_catalog(
        text: &str,
        expected_repo: &str,
        expected_channel: &str,
    ) -> Result<Self, String> {
        let parsed = JsonParser::parse(text).ok_or("Invalid catalog.json syntax")?;
        let schema = parsed.get("schema").and_then(Json::as_u64).unwrap_or(0);
        if schema != 2 {
            return Err(format!("Unsupported catalog schema version: {schema}"));
        }
        let repo = parsed
            .get("repo")
            .and_then(Json::as_str)
            .ok_or("catalog.json missing repo")?;
        if !repo.eq_ignore_ascii_case(expected_repo) {
            return Err("Signed catalog belongs to a different repository.".into());
        }
        let channel = parsed
            .get("channel")
            .and_then(Json::as_str)
            .ok_or("catalog.json missing channel")?;
        if channel != expected_channel {
            return Err("Signed catalog belongs to a different release channel.".into());
        }
        let comps_obj = parsed
            .get("components")
            .and_then(Json::as_obj)
            .ok_or("catalog.json missing components object")?;
        let components = parse_components_object(comps_obj, None, true)?;
        if components.is_empty() {
            return Err("catalog.json has no components".into());
        }
        Ok(Self {
            tag: "catalog".to_string(),
            is_catalog: true,
            components,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentDelta {
    pub id: String,
    pub name: String,
    pub tag: String,
    pub from_version: String,
    pub to_version: String,
    pub restart: String,
    pub scope: String,
    pub summary: String,
    pub enabled_now: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub tag: String,
    pub is_prerelease: bool,
    pub force_notify: bool,
    pub deltas: Vec<ComponentDelta>,
    pub restarts: Vec<String>,
    pub affects_enabled: bool,
    pub passtrue_pc_bumped: Option<String>,
}

impl AvailableUpdate {
    pub fn to_json(&self, token: &str) -> Json {
        let comp_arr = self
            .deltas
            .iter()
            .map(|d| {
                obj(vec![
                    ("id", jstr(&d.id)),
                    ("name", jstr(&d.name)),
                    ("tag", jstr(&d.tag)),
                    ("fromVersion", jstr(&d.from_version)),
                    ("toVersion", jstr(&d.to_version)),
                    ("restart", jstr(&d.restart)),
                    ("scope", jstr(&d.scope)),
                    ("summary", jstr(&d.summary)),
                    ("enabled", Json::Bool(d.enabled_now)),
                ])
            })
            .collect();
        obj(vec![
            ("tag", jstr(&self.tag)),
            ("currentVersion", jstr(env!("CARGO_PKG_VERSION"))),
            ("isPrerelease", Json::Bool(self.is_prerelease)),
            ("affectsEnabled", Json::Bool(self.affects_enabled)),
            ("components", Json::Arr(comp_arr)),
            (
                "restarts",
                Json::Arr(self.restarts.iter().map(jstr).collect()),
            ),
            (
                "passtruePcBumped",
                match &self.passtrue_pc_bumped {
                    Some(v) => jstr(v),
                    None => Json::Null,
                },
            ),
            ("token", jstr(token)),
        ])
    }
}

pub fn compute_component_delta(
    manifest: &ReleaseManifest,
    installed: &InstalledMap,
    enabled_modules: &BTreeSet<String>,
    is_prerelease: bool,
    force_notify: bool,
) -> Option<AvailableUpdate> {
    let mut deltas = Vec::new();
    let mut restarts = BTreeSet::new();
    let mut affects_enabled = false;
    let mut passtrue_pc_bumped = None;

    for comp in &manifest.components {
        let local_ver = installed
            .get(&comp.id)
            .map(|e| e.version.as_str())
            .unwrap_or("0.0.0");
        let local_sha = installed
            .get(&comp.id)
            .map(|e| e.sha256.as_str())
            .unwrap_or("");

        let version_newer = match (SemVer::parse(local_ver), SemVer::parse(&comp.version)) {
            (Some(a), Some(b)) if b < a => continue,
            (Some(a), Some(b)) => b > a,
            _ => comp.version != local_ver,
        };
        let sha_changed =
            !comp.sha256.is_empty() && !local_sha.is_empty() && comp.sha256 != local_sha;

        if version_newer || sha_changed {
            let is_enabled = comp.id == "core" || enabled_modules.contains(&comp.id);
            if is_enabled {
                affects_enabled = true;
                if comp.restart != "none" && !comp.restart.is_empty() {
                    restarts.insert(comp.restart.clone());
                }
            }
            if comp.id == "passtrue" && is_enabled {
                if let Some(pc_ver) = &comp.pc_companion_version {
                    if *pc_ver != crate::state::installed_passtrue_pc_version() {
                        passtrue_pc_bumped = Some(pc_ver.clone());
                    }
                }
            }
            deltas.push(ComponentDelta {
                id: comp.id.clone(),
                name: comp.name.clone(),
                tag: comp.tag.clone(),
                from_version: local_ver.to_string(),
                to_version: comp.version.clone(),
                restart: comp.restart.clone(),
                scope: comp.scope.clone(),
                summary: comp.summary.clone(),
                enabled_now: is_enabled,
            });
        }
    }

    if deltas.is_empty() {
        return None;
    }

    let relevant: Vec<&ComponentDelta> = if affects_enabled {
        deltas.iter().filter(|d| d.enabled_now).collect()
    } else {
        deltas.iter().collect()
    };
    let unique_tags: BTreeSet<&str> = relevant.iter().map(|d| d.tag.as_str()).collect();
    let tag = if unique_tags.len() == 1 {
        (*unique_tags.iter().next().unwrap()).to_string()
    } else if !manifest.is_catalog {
        manifest.tag.clone()
    } else {
        let mut parts: Vec<String> = relevant
            .iter()
            .map(|d| format!("{}@{}", d.id, d.to_version))
            .collect();
        parts.sort();
        format!("batch:{}", parts.join(","))
    };
    let any_pre = is_prerelease
        || relevant
            .iter()
            .any(|d| SemVer::parse(&d.to_version).is_some_and(|v| v.is_prerelease()));

    Some(AvailableUpdate {
        tag,
        is_prerelease: any_pre,
        force_notify,
        deltas,
        restarts: restarts.into_iter().collect(),
        affects_enabled,
        passtrue_pc_bumped,
    })
}

/* ---- Signature & SHA-256 verification ---- */

pub fn find_sha256sum_line<'a>(sums_text: &'a str, filename: &str) -> Option<&'a str> {
    let mut matching = sums_text.lines().filter(|line| {
        let bytes = line.as_bytes();
        bytes.len() > 66
            && bytes[..64].iter().all(|b| b.is_ascii_hexdigit())
            && bytes[64] == b' '
            && matches!(bytes[65], b' ' | b'*')
            && &line[66..] == filename
    });
    let line = matching.next()?;
    matching.next().is_none().then_some(line)
}

fn curl_download(url: &str, dst: &Path) -> Result<(), String> {
    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--tlsv1.2",
            "--connect-timeout",
            "15",
            "--max-time",
            "60",
            url,
            "-o",
        ])
        .arg(dst)
        .status()
        .map_err(|e| format!("Failed to invoke curl: {e}"))?;
    if !status.success() {
        return Err(format!("Failed to download {url}"));
    }
    Ok(())
}

fn curl_download_status(url: &str, dst: &Path) -> Result<u16, String> {
    let out = Command::new("curl")
        .args([
            "-sSL",
            "--proto",
            "=https",
            "--tlsv1.2",
            "--connect-timeout",
            "15",
            "--max-time",
            "60",
            "-w",
            "%{http_code}",
            url,
            "-o",
        ])
        .arg(dst)
        .output()
        .map_err(|e| format!("Failed to invoke curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("Failed to fetch {url} ({})", out.status));
    }
    let code = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u16>()
        .map_err(|_| format!("Unexpected HTTP status from {url}"))?;
    Ok(code)
}

fn load_ed25519_pubkey(pubkey_path: &Path) -> Result<String, String> {
    let key = fs::read_to_string(pubkey_path)
        .map_err(|_| "No trusted release signing public key is installed.".to_string())?;
    let key = key.trim();
    if key.lines().count() != 1 || !key.starts_with("ssh-ed25519 ") {
        return Err("Trusted release signing public key is invalid.".into());
    }
    Ok(key.to_string())
}

fn verify_ed25519_file(
    pubkey: &str,
    namespace: &str,
    data_path: &Path,
    sig_path: &Path,
    tmp_dir: &Path,
) -> Result<(), String> {
    let signers_path = tmp_dir.join(format!("allowed_signers_{namespace}"));
    fs::write(&signers_path, format!("cornice {pubkey}\n")).map_err(|e| e.to_string())?;
    let data_file = fs::File::open(data_path).map_err(|e| e.to_string())?;
    let verified = Command::new("ssh-keygen")
        .args(["-Y", "verify", "-I", "cornice", "-n", namespace, "-f"])
        .arg(&signers_path)
        .arg("-s")
        .arg(sig_path)
        .stdin(data_file)
        .status()
        .map_err(|e| format!("Could not verify signature: {e}"))?;
    if !verified.success() {
        return Err("Ed25519 signature verification failed.".into());
    }
    Ok(())
}

pub fn verify_signed_catalog(
    repo: &str,
    include_prereleases: bool,
    pubkey_path: &Path,
    tmp_dir: &Path,
) -> Result<Option<ReleaseManifest>, String> {
    let key = load_ed25519_pubkey(pubkey_path)?;
    let (channel, filename) = if include_prereleases {
        ("prerelease", "catalog-prerelease.json")
    } else {
        ("stable", "catalog.json")
    };
    let base = format!("https://raw.githubusercontent.com/{repo}/main");
    let cat_path = tmp_dir.join(filename);
    let sig_path = tmp_dir.join(format!("{filename}.sig"));

    let status = curl_download_status(&format!("{base}/{filename}"), &cat_path)?;
    if status == 404 {
        return Ok(None);
    }
    if status != 200 {
        return Err(format!("Failed to fetch {filename} (HTTP {status})."));
    }

    curl_download(&format!("{base}/{filename}.sig"), &sig_path)?;
    verify_ed25519_file(&key, "cornice-catalog", &cat_path, &sig_path, tmp_dir)
        .map_err(|_| "Catalog Ed25519 signature verification failed.".to_string())?;

    let text = fs::read_to_string(&cat_path).map_err(|e| e.to_string())?;
    let manifest = ReleaseManifest::parse_catalog(&text, repo, channel)?;
    Ok(Some(manifest))
}

pub fn verify_release_manifest(
    repo: &str,
    tag: &str,
    pubkey_path: &Path,
    tmp_dir: &Path,
) -> Result<(ReleaseManifest, String), String> {
    let key = load_ed25519_pubkey(pubkey_path)?;

    let base = format!("https://github.com/{repo}/releases/download/{tag}");
    let sums_path = tmp_dir.join("SHA256SUMS.txt");
    let sig_path = tmp_dir.join("SHA256SUMS.txt.sig");
    let manifest_path = tmp_dir.join("manifest.json");

    curl_download(&format!("{base}/SHA256SUMS.txt"), &sums_path)?;
    curl_download(&format!("{base}/SHA256SUMS.txt.sig"), &sig_path)?;
    curl_download(&format!("{base}/manifest.json"), &manifest_path)?;

    verify_ed25519_file(&key, "cornice-release", &sums_path, &sig_path, tmp_dir)
        .map_err(|_| "Release Ed25519 signature verification failed.".to_string())?;

    let sums_text = fs::read_to_string(&sums_path).map_err(|e| e.to_string())?;
    let expected_header = format!("# cornice {repo} {tag}");
    if sums_text.lines().next() != Some(expected_header.as_str()) {
        return Err("Signed manifest identifies a different repository or release tag.".into());
    }

    let sum_line = find_sha256sum_line(&sums_text, "manifest.json")
        .ok_or("SHA256SUMS.txt is missing manifest.json entry.")?;
    fs::write(
        tmp_dir.join("verify-manifest.sha256"),
        format!("{sum_line}\n"),
    )
    .map_err(|e| e.to_string())?;
    let chk = Command::new("sha256sum")
        .args(["-c", "verify-manifest.sha256"])
        .current_dir(tmp_dir)
        .status()
        .map_err(|e| format!("Failed to run sha256sum: {e}"))?;
    if !chk.success() {
        return Err("manifest.json SHA-256 verification failed.".into());
    }

    let manifest_text = fs::read_to_string(&manifest_path).map_err(|e| e.to_string())?;
    let manifest = ReleaseManifest::parse(&manifest_text)?;
    if manifest.tag != tag {
        return Err("manifest.json tag mismatch.".into());
    }
    Ok((manifest, sums_text))
}

pub fn download_and_verify_artifact(
    repo: &str,
    tag: &str,
    artifact: &str,
    sums_text: &str,
    tmp_dir: &Path,
) -> Result<PathBuf, String> {
    if artifact.contains('/') || artifact.contains("..") || artifact.is_empty() {
        return Err(format!("Invalid artifact name: {artifact}"));
    }
    let sum_line = find_sha256sum_line(sums_text, artifact)
        .ok_or_else(|| format!("SHA256SUMS.txt missing checksum for {artifact}"))?;
    let dst = tmp_dir.join(artifact);
    let url = format!("https://github.com/{repo}/releases/download/{tag}/{artifact}");
    curl_download(&url, &dst)?;
    let verify_file = tmp_dir.join(format!("verify-{artifact}.sha256"));
    fs::write(&verify_file, format!("{sum_line}\n")).map_err(|e| e.to_string())?;
    let st = Command::new("sha256sum")
        .arg("-c")
        .arg(&verify_file)
        .current_dir(tmp_dir)
        .status()
        .map_err(|e| format!("sha256sum failed: {e}"))?;
    if !st.success() {
        return Err(format!("SHA-256 verification failed for {artifact}"));
    }
    Ok(dst)
}

/* ---- Update status persistence ---- */

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateStatus {
    pub phase: String,
    pub tag: String,
    pub message: String,
}

impl UpdateStatus {
    pub fn new(phase: &str, tag: &str, message: &str) -> Self {
        Self {
            phase: phase.into(),
            tag: tag.into(),
            message: message.into(),
        }
    }

    pub fn path() -> PathBuf {
        user_config_dir().join("update-status")
    }

    pub fn read() -> Option<Self> {
        let text = fs::read_to_string(Self::path()).ok()?;
        let mut lines = text.splitn(3, '\n');
        let phase = lines.next()?;
        let tag = lines.next()?;
        if !matches!(
            phase,
            "verifying" | "downloading" | "installing" | "complete" | "error"
        ) || !is_valid_update_target(tag)
        {
            return None;
        }
        Some(Self::new(phase, tag, lines.next().unwrap_or_default()))
    }

    pub fn write(&self) -> Result<(), String> {
        write_atomic_file(
            &Self::path(),
            ".update-status.tmp",
            &format!("{}\n{}\n{}", self.phase, self.tag, self.message),
        )
        .map_err(|e| format!("Could not save update status: {e}"))
    }

    pub fn active(&self) -> bool {
        matches!(
            self.phase.as_str(),
            "verifying" | "downloading" | "installing"
        )
    }

    pub fn to_json(&self) -> Json {
        obj(vec![
            ("phase", jstr(&self.phase)),
            ("tag", jstr(&self.tag)),
            ("message", jstr(&self.message)),
        ])
    }
}

pub fn read_notified_version() -> Option<String> {
    fs::read_to_string(user_config_dir().join("notified_version"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn write_notified_version(tag: &str) -> Result<(), String> {
    write_atomic_file(
        &user_config_dir().join("notified_version"),
        ".notified_version.tmp",
        &format!("{tag}\n"),
    )
    .map_err(|e| format!("Could not save notified version: {e}"))
}

pub fn updater_is_running() -> Option<bool> {
    let out = systemctl_user(&["show", "-p", "ActiveState", "--value", UPDATER_UNIT]).ok()?;
    match String::from_utf8_lossy(&out.stdout).trim() {
        "activating" | "active" | "reloading" | "deactivating" => Some(true),
        "inactive" | "failed" => Some(false),
        _ => None,
    }
}

pub fn current_update_status() -> Option<UpdateStatus> {
    let status = UpdateStatus::read()?;
    let old_enough = fs::metadata(UpdateStatus::path())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .is_some_and(|age| age >= Duration::from_secs(5));
    if status.active()
        && old_enough
        && updater_is_running() == Some(false)
        && UpdateStatus::read().as_ref() == Some(&status)
    {
        let interrupted = UpdateStatus::new(
            "error",
            &status.tag,
            "The updater stopped before recording a result. Try again.",
        );
        let _ = interrupted.write();
        return Some(interrupted);
    }
    Some(status)
}

/* ---- Background & on-demand update checker ---- */

pub struct SharedUpdateState {
    pub available: Mutex<Option<AvailableUpdate>>,
    catalog: Mutex<Option<(ReleaseManifest, bool)>>,
    pub checking: Mutex<bool>,
    last_check: Mutex<Option<Result<(), String>>>,
    trigger_lock: Mutex<u64>,
    trigger_cv: Condvar,
}

impl SharedUpdateState {
    pub fn new() -> Self {
        Self {
            available: Mutex::new(None),
            catalog: Mutex::new(None),
            checking: Mutex::new(false),
            last_check: Mutex::new(None),
            trigger_lock: Mutex::new(0),
            trigger_cv: Condvar::new(),
        }
    }

    pub fn available(&self) -> Option<AvailableUpdate> {
        self.available.lock().ok().and_then(|g| g.clone())
    }

    pub fn refresh_available(&self, enabled_modules: &BTreeSet<String>) -> Option<AvailableUpdate> {
        let cached = self.catalog.lock().ok().and_then(|g| g.clone());
        if let Some((manifest, is_pre)) = cached {
            let installed = merged_installed_versions();
            let computed =
                compute_component_delta(&manifest, &installed, enabled_modules, is_pre, false);
            if let Ok(mut g) = self.available.lock() {
                *g = computed.clone();
            }
            return computed;
        }
        self.available()
    }

    pub fn is_checking(&self) -> bool {
        self.checking.lock().ok().map(|g| *g).unwrap_or(false)
    }

    pub fn last_check(&self) -> Option<Result<(), String>> {
        self.last_check.lock().ok().and_then(|g| g.clone())
    }

    pub fn request_check_now(&self) {
        if let Ok(mut seq) = self.trigger_lock.lock() {
            *seq = seq.wrapping_add(1);
            self.trigger_cv.notify_all();
        }
    }

    fn wait_or_trigger(&self, target: Duration, seen_seq: &mut u64) {
        let wall_start = SystemTime::now();
        let mono_start = Instant::now();
        loop {
            let wall_elapsed = SystemTime::now()
                .duration_since(wall_start)
                .unwrap_or(Duration::ZERO);
            let elapsed = wall_elapsed.max(mono_start.elapsed());
            if elapsed >= target {
                break;
            }
            let wait = (target - elapsed).min(UPDATE_SLEEP_GRANULARITY);
            let Ok(guard) = self.trigger_lock.lock() else {
                thread::sleep(wait);
                return;
            };
            if *guard != *seen_seq {
                *seen_seq = *guard;
                return;
            }
            if let Ok((g, _)) = self.trigger_cv.wait_timeout(guard, wait) {
                if *g != *seen_seq {
                    *seen_seq = *g;
                    return;
                }
            }
        }
    }
}

fn resolve_latest_release_tag(
    repo: &str,
    include_prereleases: bool,
) -> Result<Option<(String, bool)>, String> {
    if include_prereleases {
        let url = format!("https://api.github.com/repos/{repo}/releases?per_page=15");
        let out = Command::new("curl")
            .args([
                "-fsSL",
                "--proto",
                "=https",
                "--tlsv1.2",
                "--connect-timeout",
                "10",
                "--max-time",
                "20",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "User-Agent: cornice",
                &url,
            ])
            .output()
            .map_err(|e| format!("Failed to run curl: {e}"))?;
        if !out.status.success() {
            return Err(format!("GitHub API query failed ({})", out.status));
        }
        let body = String::from_utf8_lossy(&out.stdout);
        let parsed = JsonParser::parse(&body).ok_or("Invalid GitHub releases JSON")?;
        let items = parsed.as_arr().ok_or("Expected releases array")?;
        let mut best: Option<(SemVer, String, bool)> = None;
        for item in items {
            if item.get("draft").and_then(Json::as_bool) == Some(true) {
                continue;
            }
            let Some(tag) = item.get("tag_name").and_then(Json::as_str) else {
                continue;
            };
            if !is_valid_release_tag(tag) {
                continue;
            }
            let Some(ver) = SemVer::parse(tag) else {
                continue;
            };
            let is_pre = item
                .get("prerelease")
                .and_then(Json::as_bool)
                .unwrap_or_else(|| ver.is_prerelease())
                || ver.is_prerelease();
            if best.as_ref().is_none_or(|(bv, _, _)| ver > *bv) {
                best = Some((ver, tag.to_string(), is_pre));
            }
        }
        return Ok(best.map(|(_, t, p)| (t, p)));
    }

    let url = format!("https://github.com/{repo}/releases/latest");
    let out = Command::new("curl")
        .args([
            "-fsSLI",
            "--proto",
            "=https",
            "--tlsv1.2",
            "--connect-timeout",
            "10",
            "--max-time",
            "20",
            "-o",
            "/dev/null",
            "-w",
            "%{url_effective}",
            &url,
        ])
        .output()
        .map_err(|e| format!("Failed to run curl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "GitHub latest release check failed ({})",
            out.status
        ));
    }
    let eff = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let prefix = format!("https://github.com/{repo}/releases/tag/");
    if !eff
        .to_ascii_lowercase()
        .starts_with(&prefix.to_ascii_lowercase())
    {
        return Ok(None);
    }
    let tag = eff[prefix.len()..].to_string();
    if !is_valid_release_tag(&tag) {
        return Ok(None);
    }
    let is_pre = SemVer::parse(&tag)
        .map(|v| v.is_prerelease())
        .unwrap_or(false);
    Ok(Some((tag, is_pre)))
}

fn current_enabled_modules() -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    set.insert("core".to_string());
    if crate::user_mods::read_rechargeables_status().enabled {
        set.insert("rechargeables".to_string());
    }
    if crate::user_mods::read_laser_first_status().enabled {
        set.insert("laser-first".to_string());
    }
    if crate::user_mods::read_passtrue_status().enabled {
        set.insert("passtrue".to_string());
    }
    if crate::user_mods::read_cheapdac_status().enabled {
        set.insert("cheapdac".to_string());
    }
    if crate::user_mods::read_arcturus_tweaks_status().enabled {
        set.insert("arcturus-tweaks".to_string());
    }
    if crate::user_mods::read_fresh_paint_status().enabled {
        set.insert("fresh-paint".to_string());
    }
    if daemon_socket_exists() {
        if let Ok(resp) = call_daemon(
            &obj(vec![("op", jstr("get_status"))]),
            Duration::from_secs(5),
        ) {
            if resp
                .get("slo")
                .and_then(|s| s.get("enabled"))
                .and_then(Json::as_bool)
                == Some(true)
            {
                set.insert("slo".to_string());
            }
            if resp
                .get("fixdacsleep")
                .and_then(|s| s.get("enabled"))
                .and_then(Json::as_bool)
                == Some(true)
            {
                set.insert("fixdacsleep".to_string());
            }
        }
    }
    set
}

type CachedCatalog = (ReleaseManifest, bool);

fn merge_catalogs(stable: ReleaseManifest, prerelease: ReleaseManifest) -> (ReleaseManifest, bool) {
    let mut by_id: BTreeMap<String, ComponentRelease> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for comp in stable.components {
        order.push(comp.id.clone());
        by_id.insert(comp.id.clone(), comp);
    }
    for comp in prerelease.components {
        match by_id.get(&comp.id) {
            None => {
                order.push(comp.id.clone());
                by_id.insert(comp.id.clone(), comp);
            }
            Some(existing) => {
                let pre_is_newer = match (
                    SemVer::parse(&existing.version),
                    SemVer::parse(&comp.version),
                ) {
                    (Some(s), Some(p)) => p > s,
                    _ => false,
                };
                if pre_is_newer {
                    by_id.insert(comp.id.clone(), comp);
                }
            }
        }
    }
    let components: Vec<ComponentRelease> = order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect();
    let any_pre = components
        .iter()
        .any(|c| SemVer::parse(&c.version).is_some_and(|v| v.is_prerelease()));
    (
        ReleaseManifest {
            tag: if any_pre { prerelease.tag } else { stable.tag },
            is_catalog: true,
            components,
        },
        any_pre,
    )
}

fn fetch_latest_catalog_into(
    repo: &str,
    include_prereleases: bool,
    pubkey: &Path,
    tmp: &Path,
) -> Result<Option<(ReleaseManifest, Option<String>, bool)>, String> {
    if include_prereleases {
        let stable_dir = tmp.join("cat-stable");
        let pre_dir = tmp.join("cat-pre");
        fs::create_dir_all(&stable_dir).map_err(|e| e.to_string())?;
        fs::create_dir_all(&pre_dir).map_err(|e| e.to_string())?;
        let stable = verify_signed_catalog(repo, false, pubkey, &stable_dir)?;
        let pre = verify_signed_catalog(repo, true, pubkey, &pre_dir)?;
        match (stable, pre) {
            (Some(s), Some(p)) => {
                let (merged, any_pre) = merge_catalogs(s, p);
                return Ok(Some((merged, None, any_pre)));
            }
            (Some(s), None) => return Ok(Some((s, None, false))),
            (None, Some(p)) => return Ok(Some((p, None, true))),
            (None, None) => {}
        }
    } else if let Some(catalog) = verify_signed_catalog(repo, false, pubkey, tmp)? {
        return Ok(Some((catalog, None, false)));
    }
    let Some((tag, is_pre)) = resolve_latest_release_tag(repo, include_prereleases)? else {
        return Ok(None);
    };
    let (manifest, sums_text) = verify_release_manifest(repo, &tag, pubkey, tmp)?;
    Ok(Some((manifest, Some(sums_text), is_pre)))
}

fn missing_disabled_modules(enabled: &BTreeSet<String>) -> Vec<&'static str> {
    [
        "rechargeables",
        "laser-first",
        "passtrue",
        "cheapdac",
        "arcturus-tweaks",
        "fresh-paint",
        "slo",
        "fixdacsleep",
    ]
    .into_iter()
    .filter(|id| !enabled.contains(*id) && module_artifact_path(id).is_some_and(|p| !p.is_file()))
    .collect()
}

fn install_user_component_files(
    comp: &ComponentRelease,
    artifact: &Path,
    tmp: &Path,
) -> Result<bool, String> {
    match comp.id.as_str() {
        "rechargeables" => {
            atomic_install_user(artifact, &rechargeables_so_path(), 0o755)?;
            Ok(true)
        }
        "laser-first" => {
            atomic_install_user(artifact, &laser_first_bin_path(), 0o755)?;
            Ok(true)
        }
        "passtrue" => {
            atomic_install_user(artifact, &passtrue_so_path(), 0o755)?;
            Ok(true)
        }
        "cheapdac" => {
            let extract = tmp.join("cheapdac-extract");
            let _ = fs::remove_dir_all(&extract);
            fs::create_dir_all(&extract).map_err(|e| e.to_string())?;
            let st = Command::new("tar")
                .args(["-xzf"])
                .arg(artifact)
                .arg("-C")
                .arg(&extract)
                .status()
                .map_err(|e| format!("Failed to extract cheapdac bundle: {e}"))?;
            if !st.success() {
                return Err("Failed to extract cornice-cheapdac.tar.gz".into());
            }
            atomic_install_user(
                &extract.join("usb-dac-keepalive.sh"),
                &cheapdac_script_path(),
                0o755,
            )?;
            Ok(true)
        }
        "arcturus-tweaks" => {
            atomic_install_user(artifact, &arcturus_ui_so_path(), 0o755)?;
            Ok(true)
        }
        "fresh-paint" => {
            atomic_install_user(artifact, &fresh_paint_so_path(), 0o755)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn autoinstall_missing_disabled_modules(
    manifest: &ReleaseManifest,
    single_sums: Option<&str>,
    enabled: &BTreeSet<String>,
    repo: &str,
    pubkey: &Path,
    tmp: &Path,
) -> (bool, bool) {
    let missing = missing_disabled_modules(enabled);
    if missing.is_empty() {
        return (false, false);
    }

    let mut user_missing: Vec<&ComponentRelease> = Vec::new();
    let mut root_missing: Vec<&ComponentRelease> = Vec::new();
    for id in missing {
        let Some(comp) = manifest.components.iter().find(|c| c.id == id) else {
            continue;
        };
        if matches!(id, "slo" | "fixdacsleep") {
            root_missing.push(comp);
        } else {
            user_missing.push(comp);
        }
    }
    if user_missing.is_empty() && root_missing.is_empty() {
        return (false, false);
    }
    if updater_is_running() == Some(true) {
        return (false, true);
    }

    let mut installed_any = false;
    let mut had_failure = false;

    if !user_missing.is_empty() {
        let user_installed_path = user_state_dir().join("installed.json");
        let mut user_installed = read_installed_map(&user_installed_path);
        let mut verified_tags: BTreeMap<String, (ReleaseManifest, String)> = BTreeMap::new();
        let mut ledger_dirty = false;

        for (idx, comp) in user_missing.iter().enumerate() {
            let res: Result<(), String> = (|| {
                let sums_text = if let Some(s) = single_sums {
                    s
                } else {
                    if !verified_tags.contains_key(&comp.tag) {
                        let tag_dir = tmp.join(format!("auto-tag-{idx}"));
                        fs::create_dir_all(&tag_dir).map_err(|e| e.to_string())?;
                        let verified = verify_release_manifest(repo, &comp.tag, pubkey, &tag_dir)?;
                        verified_tags.insert(comp.tag.clone(), verified);
                    }
                    let (tag_manifest, tag_sums) = &verified_tags[&comp.tag];
                    let tag_comp = tag_manifest
                        .components
                        .iter()
                        .find(|c| c.id == comp.id)
                        .ok_or_else(|| {
                            format!("Release {} does not contain {}.", comp.tag, comp.id)
                        })?;
                    if !comp.sha256.is_empty()
                        && !tag_comp.sha256.eq_ignore_ascii_case(&comp.sha256)
                    {
                        return Err(format!(
                            "SHA-256 mismatch between catalog and {} for {}.",
                            comp.tag, comp.id
                        ));
                    }
                    tag_sums.as_str()
                };
                let dl_dir = tmp.join(format!("auto-dl-{idx}"));
                fs::create_dir_all(&dl_dir).map_err(|e| e.to_string())?;
                let artifact = download_and_verify_artifact(
                    repo,
                    &comp.tag,
                    &comp.artifact,
                    sums_text,
                    &dl_dir,
                )?;
                if install_user_component_files(comp, &artifact, &dl_dir)? {
                    user_installed.insert(
                        comp.id.clone(),
                        InstalledEntry {
                            version: comp.version.clone(),
                            sha256: comp.sha256.clone(),
                            pc_companion_version: comp.pc_companion_version.clone(),
                        },
                    );
                    ledger_dirty = true;
                    installed_any = true;
                }
                Ok(())
            })();
            if let Err(e) = res {
                eprintln!(
                    "[cornice-updater] auto-install of missing disabled module {} failed: {e}",
                    comp.id
                );
                had_failure = true;
            }
        }
        if ledger_dirty {
            if let Err(e) = write_installed_map(&user_installed_path, &user_installed) {
                eprintln!("[cornice-updater] failed to save user installed ledger after auto-install: {e}");
                had_failure = true;
            }
        }
    }

    if !root_missing.is_empty() {
        if daemon_socket_exists() {
            let items_json: Vec<Json> = root_missing
                .iter()
                .map(|c| {
                    obj(vec![
                        ("id", jstr(&c.id)),
                        ("tag", jstr(&c.tag)),
                        ("sha256", jstr(&c.sha256)),
                    ])
                })
                .collect();
            match call_daemon(
                &obj(vec![
                    ("op", jstr("apply_root_update")),
                    ("items", Json::Arr(items_json)),
                ]),
                Duration::from_secs(300),
            ) {
                Ok(resp) if resp.get("ok").and_then(Json::as_bool) == Some(true) => {
                    installed_any = true;
                }
                Ok(resp) => {
                    let err = resp
                        .get("error")
                        .and_then(Json::as_str)
                        .unwrap_or("root auto-install failed");
                    eprintln!("[cornice-updater] auto-install of missing disabled root modules failed: {err}");
                    had_failure = true;
                }
                Err(e) => {
                    eprintln!("[cornice-updater] auto-install of missing disabled root modules failed: {e}");
                    had_failure = true;
                }
            }
        } else {
            had_failure = true;
        }
    }

    (installed_any, had_failure)
}

fn check_for_update_inner() -> Result<(Option<CachedCatalog>, Option<AvailableUpdate>, bool), String>
{
    if env::var("CORNICE_NO_UPDATE_CHECK").as_deref() == Ok("1") {
        return Ok((None, None, false));
    }
    if let Ok(test_tag) = env::var("CORNICE_TEST_UPDATE") {
        let trimmed = test_tag.trim();
        if is_valid_release_tag(trimmed) {
            let is_pre = parse_release_tag(trimmed)
                .map(|(_, v)| v.is_prerelease())
                .unwrap_or(false);
            let test_comp =
                env::var("CORNICE_TEST_UPDATE_COMPONENT").unwrap_or_else(|_| "slo".to_string());
            let ver = parse_release_tag(trimmed)
                .map(|(_, v)| format!("{}.{}.{}", v.major, v.minor, v.patch))
                .unwrap_or_else(|| trimmed.trim_start_matches('v').to_string());
            let delta = ComponentDelta {
                id: test_comp.clone(),
                name: match test_comp.as_str() {
                    "slo" => "Single-Link Operation",
                    "rechargeables" => "Rechargeables",
                    "laser-first" => "Laser First",
                    "passtrue" => "PassTrue",
                    "fixdacsleep" => "Fix DAC Sleep",
                    "cheapdac" => "I Have a Cheap DAC",
                    "arcturus-tweaks" => "Arcturus Tweaks",
                    "fresh-paint" => "Fresh Paint",
                    _ => "Cornice Core",
                }
                .to_string(),
                tag: trimmed.to_string(),
                from_version: "0.1.0".to_string(),
                to_version: ver,
                restart: match test_comp.as_str() {
                    "slo" => "slo",
                    "fixdacsleep" => "dsp_service",
                    "cheapdac" => "cheapdac",
                    "arcturus-tweaks" => "arcturus",
                    "laser-first" => "none",
                    "rechargeables" | "passtrue" | "fresh-paint" => "steamvr",
                    _ => "ui",
                }
                .to_string(),
                scope: if matches!(test_comp.as_str(), "slo" | "fixdacsleep") {
                    "root"
                } else {
                    "user"
                }
                .to_string(),
                summary: "Test simulated component update.".to_string(),
                enabled_now: true,
            };
            return Ok((
                None,
                Some(AvailableUpdate {
                    tag: trimmed.to_string(),
                    is_prerelease: is_pre,
                    force_notify: true,
                    restarts: vec![delta.restart.clone()],
                    deltas: vec![delta],
                    affects_enabled: true,
                    passtrue_pc_bumped: None,
                }),
                false,
            ));
        }
    }

    let current_core = SemVer::parse(env!("CARGO_PKG_VERSION")).ok_or("invalid package version")?;
    let repo = configured_repo(false);
    let Some(pubkey) = trusted_pubkey_path(false) else {
        return Err("No trusted release signing public key installed.".into());
    };
    let tmp = create_secure_temp_dir(&env::temp_dir(), "cornice-check")?;
    let res = fetch_latest_catalog_into(&repo, current_core.is_prerelease(), &pubkey, &tmp);
    let Some((manifest, single_sums, is_pre)) = (match res {
        Ok(v) => v,
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
    }) else {
        let _ = fs::remove_dir_all(&tmp);
        return Ok((None, None, false));
    };

    let enabled = current_enabled_modules();
    let (_, auto_failed) = autoinstall_missing_disabled_modules(
        &manifest,
        single_sums.as_deref(),
        &enabled,
        &repo,
        &pubkey,
        &tmp,
    );
    let _ = fs::remove_dir_all(&tmp);

    let installed = merged_installed_versions();
    let upd = compute_component_delta(&manifest, &installed, &enabled, is_pre, false);
    Ok((Some((manifest, is_pre)), upd, auto_failed))
}

pub fn check_for_update() -> Result<Option<AvailableUpdate>, String> {
    Ok(check_for_update_inner()?.1)
}

pub fn spawn_update_checker(state: Arc<SharedUpdateState>) {
    if env::var("CORNICE_NO_UPDATE_CHECK").as_deref() == Ok("1") {
        return;
    }
    thread::spawn(move || {
        let mut seen_seq = 0u64;
        let is_test = env::var("CORNICE_TEST_UPDATE")
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !is_test {
            let initial_delay = if !missing_disabled_modules(&current_enabled_modules()).is_empty()
            {
                Duration::from_secs(2)
            } else {
                UPDATE_INITIAL_DELAY
            };
            state.wait_or_trigger(initial_delay, &mut seen_seq);
        }
        let mut retry_delay = UPDATE_RETRY_DELAY;
        loop {
            if let Ok(mut g) = state.checking.lock() {
                *g = true;
            }
            let (result, delay) = match check_for_update_inner() {
                Ok((cat, upd, auto_failed)) => {
                    if let Ok(mut g) = state.catalog.lock() {
                        *g = cat;
                    }
                    if let Ok(mut g) = state.available.lock() {
                        *g = upd;
                    }
                    if auto_failed {
                        let delay = retry_delay;
                        retry_delay = (retry_delay * 2).min(UPDATE_RETRY_MAX_DELAY);
                        (Ok(()), delay)
                    } else {
                        retry_delay = UPDATE_RETRY_DELAY;
                        (Ok(()), UPDATE_CHECK_INTERVAL)
                    }
                }
                Err(e) => {
                    let delay = retry_delay;
                    retry_delay = (retry_delay * 2).min(UPDATE_RETRY_MAX_DELAY);
                    (Err(e), delay)
                }
            };
            // Publish the outcome before re-enabling the Check for Updates button.
            if let Ok(mut last) = state.last_check.lock() {
                *last = Some(result);
            }
            if let Ok(mut g) = state.checking.lock() {
                *g = false;
            }
            state.wait_or_trigger(delay, &mut seen_seq);
        }
    });
}

/* ---- Detached update launcher & worker ---- */

fn operation_lock_path() -> PathBuf {
    user_state_dir().join("operation.lock")
}

pub fn launch_update(target: &str) -> Result<(), String> {
    if !is_valid_update_target(target) {
        return Err("Invalid update target.".into());
    }
    if updater_is_running() == Some(true) {
        return Err("An update is already in progress.".into());
    }
    let lock = operation_lock_path();
    if let Some(p) = lock.parent() {
        let _ = fs::create_dir_all(p);
    }
    let binary = env::current_exe().map_err(|e| e.to_string())?;
    UpdateStatus::new("verifying", target, "Starting updater...").write()?;

    let mut cmd = Command::new("systemd-run");
    cmd.args([
        "--user",
        "--collect",
        "--expand-environment=no",
        &format!("--unit={UPDATER_UNIT}"),
        "--property=Type=exec",
        "--property=RuntimeMaxSec=12min",
        "--property=RuntimeDirectory=cornice-updater",
        "--property=RuntimeDirectoryMode=0700",
        &format!("--setenv=CORNICE_REPO={}", configured_repo(false)),
    ]);
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME") {
        let mut s = std::ffi::OsString::from("--setenv=XDG_CONFIG_HOME=");
        s.push(xdg);
        cmd.arg(s);
    }
    let result = cmd
        .args([
            "/bin/sh",
            "-ec",
            "exec 9>>\"$1\"\nflock -n 9\nexec \"$2\" update-worker \"$3\"",
            "_",
        ])
        .arg(&lock)
        .arg(&binary)
        .arg(target)
        .output();
    match result {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => {
            let msg = format!(
                "Could not start updater: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
            let _ = UpdateStatus::new("error", target, &msg).write();
            Err(msg)
        }
        Err(e) => {
            let msg = format!("Could not start updater: {e}");
            let _ = UpdateStatus::new("error", target, &msg).write();
            Err(msg)
        }
    }
}

fn atomic_install_user(src: &Path, dst: &Path, mode: u32) -> Result<(), String> {
    if let Some(p) = dst.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let bytes = fs::read(src).map_err(|e| e.to_string())?;
    let suffix = crate::state::random_hex_16()?;
    let tmp = dst
        .parent()
        .ok_or("missing parent")?
        .join(format!(".cornice-user.{suffix}"));
    fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = mode;
    fs::rename(&tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

pub fn run_update_worker(target: &str) -> Result<(), String> {
    if !is_valid_update_target(target) {
        return Err("Invalid update target.".into());
    }
    let repo = configured_repo(false);
    let pubkey =
        trusted_pubkey_path(false).ok_or("No trusted release signing public key installed.")?;
    let runtime = env::var_os("RUNTIME_DIRECTORY")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let tmp = create_secure_temp_dir(&runtime, "release")?;

    let outcome = (|| -> Result<(), String> {
        let verify_msg = if target == "catalog" || target.starts_with("batch:") {
            "Verifying signed release catalog...".to_string()
        } else {
            format!("Verifying signature for {target}...")
        };
        UpdateStatus::new("verifying", target, &verify_msg).write()?;

        let (manifest, single_sums) = if target == "catalog" || target.starts_with("batch:") {
            let current_core =
                SemVer::parse(env!("CARGO_PKG_VERSION")).ok_or("invalid package version")?;
            let Some((m, sums, _)) =
                fetch_latest_catalog_into(&repo, current_core.is_prerelease(), &pubkey, &tmp)?
            else {
                UpdateStatus::new("complete", target, "Already up to date.").write()?;
                return Ok(());
            };
            (m, sums)
        } else {
            let (m, sums) = verify_release_manifest(&repo, target, &pubkey, &tmp)?;
            (m, Some(sums))
        };

        let installed = merged_installed_versions();
        let enabled = current_enabled_modules();
        let Some(delta) = compute_component_delta(&manifest, &installed, &enabled, false, false)
        else {
            UpdateStatus::new("complete", target, "Already up to date.").write()?;
            return Ok(());
        };

        let batch_filter = parse_batch_component_ids(target);
        let mut root_comps: Vec<&ComponentRelease> = Vec::new();
        let mut user_comps: Vec<&ComponentRelease> = Vec::new();
        for d in &delta.deltas {
            if let Some(ref allowed) = batch_filter {
                if !allowed.contains(&d.id) {
                    continue;
                }
            }
            let Some(comp) = manifest.components.iter().find(|c| c.id == d.id) else {
                continue;
            };
            if matches!(comp.id.as_str(), "core" | "slo" | "fixdacsleep") {
                root_comps.push(comp);
            } else {
                user_comps.push(comp);
            }
        }

        if root_comps.is_empty() && user_comps.is_empty() {
            UpdateStatus::new("complete", target, "Already up to date.").write()?;
            return Ok(());
        }

        let mut need_steamvr_restart = false;
        let mut need_ui_restart = false;

        // Verify each user component's release tag and stage all downloads before installing.
        let mut verified_user_tags: BTreeMap<String, (ReleaseManifest, String)> = BTreeMap::new();
        let mut staged = Vec::new();
        if !user_comps.is_empty() {
            let user_ids: Vec<&str> = user_comps.iter().map(|c| c.id.as_str()).collect();
            UpdateStatus::new(
                "downloading",
                target,
                &format!("Downloading user components ({})...", user_ids.join(", ")),
            )
            .write()?;
            for (idx, comp) in user_comps.iter().enumerate() {
                let sums_text = if let Some(ref s) = single_sums {
                    s.as_str()
                } else {
                    if !verified_user_tags.contains_key(&comp.tag) {
                        let tag_dir = tmp.join(format!("user-tag-{idx}"));
                        fs::create_dir_all(&tag_dir).map_err(|e| e.to_string())?;
                        let verified =
                            verify_release_manifest(&repo, &comp.tag, &pubkey, &tag_dir)?;
                        verified_user_tags.insert(comp.tag.clone(), verified);
                    }
                    let (tag_manifest, tag_sums) = &verified_user_tags[&comp.tag];
                    let tag_comp = tag_manifest
                        .components
                        .iter()
                        .find(|c| c.id == comp.id)
                        .ok_or_else(|| {
                            format!("Release {} does not contain {}.", comp.tag, comp.id)
                        })?;
                    if !comp.sha256.is_empty()
                        && !tag_comp.sha256.eq_ignore_ascii_case(&comp.sha256)
                    {
                        return Err(format!(
                            "SHA-256 mismatch between catalog and {} for {}.",
                            comp.tag, comp.id
                        ));
                    }
                    tag_sums.as_str()
                };
                let dl_dir = tmp.join(format!("user-dl-{idx}"));
                fs::create_dir_all(&dl_dir).map_err(|e| e.to_string())?;
                let artifact = download_and_verify_artifact(
                    &repo,
                    &comp.tag,
                    &comp.artifact,
                    sums_text,
                    &dl_dir,
                )?;
                staged.push((*comp, artifact));
            }
        }

        if !root_comps.is_empty() {
            if !daemon_socket_exists() {
                return Err("System helper (corniced.socket) is not running.".into());
            }
            let root_ids: Vec<&str> = root_comps.iter().map(|c| c.id.as_str()).collect();
            UpdateStatus::new(
                "installing",
                target,
                &format!("Updating system components ({})...", root_ids.join(", ")),
            )
            .write()?;
            let items_json: Vec<Json> = root_comps
                .iter()
                .map(|c| {
                    obj(vec![
                        ("id", jstr(&c.id)),
                        ("tag", jstr(&c.tag)),
                        ("sha256", jstr(&c.sha256)),
                    ])
                })
                .collect();
            let mut req_fields = vec![
                ("op", jstr("apply_root_update")),
                ("items", Json::Arr(items_json)),
            ];
            let unique_root_tags: BTreeSet<&str> =
                root_comps.iter().map(|c| c.tag.as_str()).collect();
            if unique_root_tags.len() == 1 {
                let single_tag = *unique_root_tags.iter().next().unwrap();
                req_fields.push(("tag", jstr(single_tag)));
                req_fields.push((
                    "components",
                    Json::Arr(root_ids.iter().copied().map(jstr).collect()),
                ));
            }
            let resp = call_daemon(&obj(req_fields), Duration::from_secs(600))?;
            if resp.get("ok").and_then(Json::as_bool) != Some(true) {
                let err = resp
                    .get("error")
                    .and_then(Json::as_str)
                    .unwrap_or("System component update failed.");
                return Err(err.to_string());
            }
            if resp.get("coreUpdated").and_then(Json::as_bool) == Some(true) {
                need_ui_restart = true;
                for script_name in ["status.sh", "uninstall.sh"] {
                    let sys_script = Path::new("/var/lib/cornice").join(script_name);
                    if sys_script.is_file() {
                        let _ = atomic_install_user(
                            &sys_script,
                            &user_share_dir().join(script_name),
                            0o755,
                        );
                    }
                }
            }
        }

        if !staged.is_empty() {
            let user_installed_path = user_state_dir().join("installed.json");
            let mut user_installed = read_installed_map(&user_installed_path);

            for (comp, artifact) in staged {
                UpdateStatus::new(
                    "installing",
                    target,
                    &format!("Installing {}...", comp.name),
                )
                .write()?;

                let installed_ok = install_user_component_files(comp, &artifact, &tmp)?;
                if !installed_ok {
                    continue;
                }
                match comp.id.as_str() {
                    "rechargeables" if enabled.contains("rechargeables") => {
                        need_steamvr_restart = true;
                    }
                    "passtrue" if enabled.contains("passtrue") => {
                        need_steamvr_restart = true;
                    }
                    "cheapdac" if enabled.contains("cheapdac") => {
                        let _ = systemctl_user(&["restart", "cornice-cheapdac.service"]);
                    }
                    "arcturus-tweaks" if enabled.contains("arcturus-tweaks") => {
                        let _ = systemctl_user(&["try-restart", "arcturus-camera-control.service"]);
                    }
                    "fresh-paint" if enabled.contains("fresh-paint") => {
                        need_steamvr_restart = true;
                    }
                    _ => {}
                }

                user_installed.insert(
                    comp.id.clone(),
                    InstalledEntry {
                        version: comp.version.clone(),
                        sha256: comp.sha256.clone(),
                        pc_companion_version: comp.pc_companion_version.clone(),
                    },
                );
            }
            write_installed_map(&user_installed_path, &user_installed)
                .map_err(|e| format!("Failed to save user installed ledger: {e}"))?;
        }

        if need_steamvr_restart {
            UpdateStatus::new(
                "installing",
                target,
                "Restarting SteamVR to apply driver updates...",
            )
            .write()?;
            restart_steamvr()?;
        }

        let done_msg = if target == "catalog" || target.starts_with("batch:") {
            "Updates installed.".to_string()
        } else {
            format!("Installed {target}.")
        };
        UpdateStatus::new("complete", target, &done_msg).write()?;

        if need_ui_restart {
            let _ = systemctl_user(&["restart", "cornice-ui.service"]);
        }
        Ok(())
    })();

    let _ = fs::remove_dir_all(&tmp);
    if let Err(ref e) = outcome {
        let _ = UpdateStatus::new("error", target, e).write();
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_ordering_and_component_tags() {
        let v010 = SemVer::parse("v0.1.0").unwrap();
        let rc1 = SemVer::parse("v0.2.0-rc.1").unwrap();
        let rc2 = SemVer::parse("v0.2.0-rc.2").unwrap();
        let v020 = SemVer::parse("0.2.0").unwrap();
        assert!(v010 < rc1 && rc1 < rc2 && rc2 < v020);
        assert!(is_valid_release_tag("v0.1.0"));
        assert!(is_valid_release_tag("slo-v0.1.2"));
        assert!(is_valid_release_tag("arcturus-tweaks-v0.1.0-rc.1"));
        assert_eq!(
            parse_release_tag("arcturus-tweaks-v0.1.0-rc.1").map(|(p, _)| p),
            Some(Some("arcturus-tweaks"))
        );
        assert_eq!(parse_release_tag("v0.2.0").map(|(p, _)| p), Some(None));
        assert!(!is_valid_release_tag("v0.1.0;rm -rf /"));
        assert!(!is_valid_release_tag("../slo-v0.1.0"));
        assert!(!is_valid_release_tag("SLO-v0.1.0"));
        assert!(!is_valid_release_tag("-v0.1.0"));
        assert!(is_valid_update_target("catalog"));
        assert!(is_valid_update_target("batch:core@0.2.1,slo@0.1.2"));
        assert!(!is_valid_update_target("batch:../bad"));
    }

    #[test]
    fn older_hash_mismatch_does_not_downgrade() {
        let manifest = ReleaseManifest::parse(
            r#"{"tag":"v0.1.0","components":{
            "core":{"version":"0.1.0","artifact":"cornice","sha256":"old"}
        }}"#,
        )
        .unwrap();
        let mut installed = InstalledMap::new();
        installed.insert(
            "core".into(),
            InstalledEntry {
                version: "0.2.0".into(),
                sha256: "new".into(),
                pc_companion_version: None,
            },
        );
        assert!(
            compute_component_delta(&manifest, &installed, &BTreeSet::new(), false, false)
                .is_none()
        );
    }

    #[test]
    fn test_slo_only_delta_never_restarts_steamvr() {
        let manifest_json = r#"{
            "tag": "v0.2.0",
            "components": {
                "core": {"name":"Cornice Core","version":"0.1.0","artifact":"cornice","sha256":"aaa","restart":"ui","scope":"core"},
                "rechargeables": {"name":"Rechargeables","version":"0.2.2","artifact":"libframe_rechargeables.so","sha256":"bbb","restart":"steamvr","scope":"user"},
                "slo": {"name":"Single-Link Operation","version":"0.2.0","artifact":"cornice-slo.tar.gz","sha256":"ccc","restart":"slo","scope":"root","summary":"Faster Wi-Fi recovery"}
            }
        }"#;
        let manifest = ReleaseManifest::parse(manifest_json).unwrap();
        let mut installed = InstalledMap::new();
        installed.insert(
            "core".into(),
            InstalledEntry {
                version: "0.1.0".into(),
                sha256: "aaa".into(),
                pc_companion_version: None,
            },
        );
        installed.insert(
            "rechargeables".into(),
            InstalledEntry {
                version: "0.2.2".into(),
                sha256: "bbb".into(),
                pc_companion_version: None,
            },
        );
        installed.insert(
            "slo".into(),
            InstalledEntry {
                version: "0.1.0".into(),
                sha256: "old".into(),
                pc_companion_version: None,
            },
        );

        let mut enabled = BTreeSet::new();
        enabled.insert("core".into());
        enabled.insert("rechargeables".into());
        enabled.insert("slo".into());

        let delta = compute_component_delta(&manifest, &installed, &enabled, false, false).unwrap();
        assert_eq!(delta.deltas.len(), 1);
        assert_eq!(delta.deltas[0].id, "slo");
        assert!(delta.affects_enabled);
        assert_eq!(delta.restarts, vec!["slo".to_string()]);
        assert!(!delta.restarts.contains(&"steamvr".to_string()));

        // When SLO is disabled, affects_enabled must be false (no popup toast spam)
        enabled.remove("slo");
        let silent =
            compute_component_delta(&manifest, &installed, &enabled, false, false).unwrap();
        assert!(!silent.affects_enabled);
        assert!(silent.restarts.is_empty());
    }

    #[test]
    fn test_catalog_independent_tags_and_batch_key() {
        let sha_a = "a".repeat(64);
        let sha_b = "b".repeat(64);
        let sha_c = "c".repeat(64);
        let cat_json = format!(
            r#"{{
            "schema": 2,
            "repo": "kekkodance/cornice",
            "channel": "stable",
            "components": {{
                "core": {{"name":"Cornice Core","version":"0.2.1","tag":"v0.2.1","artifact":"cornice","sha256":"{sha_a}","restart":"ui","scope":"core"}},
                "slo": {{"name":"Single-Link Operation","version":"0.1.2","tag":"slo-v0.1.2","artifact":"cornice-slo.tar.gz","sha256":"{sha_b}","restart":"slo","scope":"root"}}
            }}
        }}"#
        );
        let cat =
            ReleaseManifest::parse_catalog(&cat_json, "kekkodance/cornice", "stable").unwrap();
        assert!(cat.is_catalog);
        assert!(ReleaseManifest::parse_catalog(&cat_json, "other/repo", "stable").is_err());
        assert!(
            ReleaseManifest::parse_catalog(&cat_json, "kekkodance/cornice", "prerelease").is_err()
        );

        // Case 1: only SLO outdated -> update target is exact tag "slo-v0.1.2"
        let mut installed = InstalledMap::new();
        installed.insert(
            "core".into(),
            InstalledEntry {
                version: "0.2.1".into(),
                sha256: sha_a.clone(),
                pc_companion_version: None,
            },
        );
        installed.insert(
            "slo".into(),
            InstalledEntry {
                version: "0.1.1".into(),
                sha256: sha_c.clone(),
                pc_companion_version: None,
            },
        );
        let mut enabled = BTreeSet::new();
        enabled.insert("core".into());
        enabled.insert("slo".into());
        let slo_only = compute_component_delta(&cat, &installed, &enabled, false, false).unwrap();
        assert_eq!(slo_only.tag, "slo-v0.1.2");
        assert_eq!(slo_only.deltas.len(), 1);
        assert_eq!(slo_only.deltas[0].tag, "slo-v0.1.2");

        // Case 2: both core and SLO outdated with SLO enabled -> batch key
        installed.insert(
            "core".into(),
            InstalledEntry {
                version: "0.2.0".into(),
                sha256: sha_c.clone(),
                pc_companion_version: None,
            },
        );
        let both = compute_component_delta(&cat, &installed, &enabled, false, false).unwrap();
        assert_eq!(both.tag, "batch:core@0.2.1,slo@0.1.2");
        assert_eq!(
            parse_batch_component_ids(&both.tag),
            Some(BTreeSet::from(["core".to_string(), "slo".to_string()]))
        );

        // Case 3: both outdated, SLO disabled -> target is core's tag "v0.2.1" only
        enabled.remove("slo");
        let core_only = compute_component_delta(&cat, &installed, &enabled, false, false).unwrap();
        assert_eq!(core_only.tag, "v0.2.1");
        assert!(core_only.affects_enabled);
        assert_eq!(core_only.restarts, vec!["ui".to_string()]);
    }

    #[test]
    fn test_merge_catalogs_prerelease_graduates_to_stable() {
        let sha_a = "a".repeat(64);
        let sha_b = "b".repeat(64);
        let stable_json = format!(
            r#"{{
            "schema": 2,
            "repo": "kekkodance/cornice",
            "channel": "stable",
            "components": {{
                "core": {{"name":"Cornice Core","version":"0.2.0","tag":"v0.2.0","artifact":"cornice","sha256":"{sha_a}","restart":"ui","scope":"core"}},
                "slo": {{"name":"Single-Link Operation","version":"0.1.2","tag":"slo-v0.1.2","artifact":"cornice-slo.tar.gz","sha256":"{sha_a}","restart":"slo","scope":"root"}}
            }}
        }}"#
        );
        let pre_json = format!(
            r#"{{
            "schema": 2,
            "repo": "kekkodance/cornice",
            "channel": "prerelease",
            "components": {{
                "core": {{"name":"Cornice Core","version":"0.2.0-rc.1","tag":"v0.2.0-rc.1","artifact":"cornice","sha256":"{sha_b}","restart":"ui","scope":"core"}},
                "slo": {{"name":"Single-Link Operation","version":"0.1.3-rc.1","tag":"slo-v0.1.3-rc.1","artifact":"cornice-slo.tar.gz","sha256":"{sha_b}","restart":"slo","scope":"root"}}
            }}
        }}"#
        );
        let stable =
            ReleaseManifest::parse_catalog(&stable_json, "kekkodance/cornice", "stable").unwrap();
        let pre =
            ReleaseManifest::parse_catalog(&pre_json, "kekkodance/cornice", "prerelease").unwrap();
        let (merged, any_pre) = merge_catalogs(stable, pre);
        assert!(any_pre);
        let core = merged.components.iter().find(|c| c.id == "core").unwrap();
        let slo = merged.components.iter().find(|c| c.id == "slo").unwrap();
        assert_eq!(core.version, "0.2.0");
        assert_eq!(core.tag, "v0.2.0");
        assert_eq!(slo.version, "0.1.3-rc.1");
        assert_eq!(slo.tag, "slo-v0.1.3-rc.1");
    }

    #[test]
    fn test_long_batch_target_allowed() {
        let target = "batch:arcturus-tweaks@0.10.1-rc.10,cheapdac@0.10.1-rc.10,core@0.10.1-rc.10,fixdacsleep@0.10.1-rc.10,passtrue@0.10.1-rc.10,rechargeables@0.10.1-rc.10,slo@0.10.1-rc.10";
        assert!(target.len() > 160);
        assert!(is_valid_update_target(target));
    }

    #[test]
    fn test_ed25519_catalog_signature_verify_and_tamper_reject() {
        let has_keygen = Command::new("ssh-keygen").arg("-V").output().is_ok();
        if !has_keygen {
            return;
        }
        let tmp = create_secure_temp_dir(&env::temp_dir(), "cornice-sig-test").unwrap();
        let key_path = tmp.join("test_ed25519");
        let gen = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&key_path)
            .status()
            .unwrap();
        assert!(gen.success());
        let pubkey = fs::read_to_string(tmp.join("test_ed25519.pub")).unwrap();
        let pubkey = pubkey.trim();

        let data = tmp.join("catalog.json");
        fs::write(
            &data,
            b"{\"schema\":2,\"repo\":\"kekkodance/cornice\",\"channel\":\"stable\"}\n",
        )
        .unwrap();
        let sign = Command::new("ssh-keygen")
            .args(["-Y", "sign", "-f"])
            .arg(&key_path)
            .args(["-n", "cornice-catalog"])
            .arg(&data)
            .status()
            .unwrap();
        assert!(sign.success());
        let sig = tmp.join("catalog.json.sig");

        assert!(verify_ed25519_file(pubkey, "cornice-catalog", &data, &sig, &tmp).is_ok());
        // Wrong namespace must fail
        assert!(verify_ed25519_file(pubkey, "cornice-release", &data, &sig, &tmp).is_err());
        // Tampered payload must fail
        fs::write(
            &data,
            b"{\"schema\":2,\"repo\":\"evil/cornice\",\"channel\":\"stable\"}\n",
        )
        .unwrap();
        assert!(verify_ed25519_file(pubkey, "cornice-catalog", &data, &sig, &tmp).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }
}
