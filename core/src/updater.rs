//! Per-component SemVer release checking, Ed25519 signature verification,
//! and minimal-restart delta updater.

use crate::ipc::{call_daemon, daemon_socket_exists};
use crate::json::{jstr, obj, Json, JsonParser};
use crate::state::{
    configured_repo, create_secure_temp_dir, merged_installed_versions, read_installed_map,
    trusted_pubkey_path, user_config_dir, user_state_dir, write_atomic_file, write_installed_map,
    InstalledEntry, InstalledMap,
};
use crate::user_mods::{
    cheapdac_script_path, passtrue_so_path, rechargeables_so_path, restart_steamvr, systemctl_user,
};
use std::cmp::Ordering as CmpOrdering;
use std::collections::BTreeSet;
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

pub fn is_valid_release_tag(tag: &str) -> bool {
    tag.starts_with('v')
        && tag.len() >= 2
        && tag.len() <= 64
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && SemVer::parse(tag).is_some()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentRelease {
    pub id: String,
    pub name: String,
    pub version: String,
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
    pub components: Vec<ComponentRelease>,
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
            let artifact = entry
                .get("artifact")
                .and_then(Json::as_str)
                .ok_or_else(|| format!("component {id} missing artifact"))?
                .to_string();
            let sha256 = entry
                .get("sha256")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string();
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
                artifact,
                sha256,
                restart,
                scope,
                summary,
                pc_companion_version,
            });
        }
        Ok(Self { tag, components })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentDelta {
    pub id: String,
    pub name: String,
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
                    if *pc_ver != crate::state::bundled_passtrue_pc_version() {
                        passtrue_pc_bumped = Some(pc_ver.clone());
                    }
                }
            }
            deltas.push(ComponentDelta {
                id: comp.id.clone(),
                name: comp.name.clone(),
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

    Some(AvailableUpdate {
        tag: manifest.tag.clone(),
        is_prerelease,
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

pub fn verify_release_manifest(
    repo: &str,
    tag: &str,
    pubkey_path: &Path,
    tmp_dir: &Path,
) -> Result<(ReleaseManifest, String), String> {
    let key = fs::read_to_string(pubkey_path)
        .map_err(|_| "No trusted release signing public key is installed.".to_string())?;
    let key = key.trim();
    if key.lines().count() != 1 || !key.starts_with("ssh-ed25519 ") {
        return Err("Trusted release signing public key is invalid.".into());
    }

    let base = format!("https://github.com/{repo}/releases/download/{tag}");
    let sums_path = tmp_dir.join("SHA256SUMS.txt");
    let sig_path = tmp_dir.join("SHA256SUMS.txt.sig");
    let manifest_path = tmp_dir.join("manifest.json");
    let signers_path = tmp_dir.join("allowed_signers");
    fs::write(&signers_path, format!("cornice {key}\n")).map_err(|e| e.to_string())?;

    curl_download(&format!("{base}/SHA256SUMS.txt"), &sums_path)?;
    curl_download(&format!("{base}/SHA256SUMS.txt.sig"), &sig_path)?;
    curl_download(&format!("{base}/manifest.json"), &manifest_path)?;

    let manifest_file = fs::File::open(&sums_path).map_err(|e| e.to_string())?;
    let verified = Command::new("ssh-keygen")
        .args([
            "-Y",
            "verify",
            "-I",
            "cornice",
            "-n",
            "cornice-release",
            "-f",
        ])
        .arg(&signers_path)
        .arg("-s")
        .arg(&sig_path)
        .stdin(manifest_file)
        .status()
        .map_err(|e| format!("Could not verify release signature: {e}"))?;
    if !verified.success() {
        return Err("Release Ed25519 signature verification failed.".into());
    }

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
        ) || !is_valid_release_tag(tag)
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
    pub checking: Mutex<bool>,
    last_check: Mutex<Option<Result<(), String>>>,
    trigger_lock: Mutex<u64>,
    trigger_cv: Condvar,
}

impl SharedUpdateState {
    pub fn new() -> Self {
        Self {
            available: Mutex::new(None),
            checking: Mutex::new(false),
            last_check: Mutex::new(None),
            trigger_lock: Mutex::new(0),
            trigger_cv: Condvar::new(),
        }
    }

    pub fn available(&self) -> Option<AvailableUpdate> {
        self.available.lock().ok().and_then(|g| g.clone())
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
    if crate::user_mods::read_passtrue_status().enabled {
        set.insert("passtrue".to_string());
    }
    if crate::user_mods::read_cheapdac_status().enabled {
        set.insert("cheapdac".to_string());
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

pub fn check_for_update() -> Result<Option<AvailableUpdate>, String> {
    if env::var("CORNICE_NO_UPDATE_CHECK").as_deref() == Ok("1") {
        return Ok(None);
    }
    if let Ok(test_tag) = env::var("CORNICE_TEST_UPDATE") {
        let trimmed = test_tag.trim();
        if is_valid_release_tag(trimmed) {
            let is_pre = SemVer::parse(trimmed)
                .map(|v| v.is_prerelease())
                .unwrap_or(false);
            let test_comp =
                env::var("CORNICE_TEST_UPDATE_COMPONENT").unwrap_or_else(|_| "slo".to_string());
            let delta = ComponentDelta {
                id: test_comp.clone(),
                name: match test_comp.as_str() {
                    "slo" => "Single-Link Operation",
                    "rechargeables" => "Rechargeables",
                    "passtrue" => "PassTrue",
                    "fixdacsleep" => "Fix DAC Sleep",
                    "cheapdac" => "I Have a Cheap DAC",
                    _ => "Cornice Core",
                }
                .to_string(),
                from_version: "0.1.0".to_string(),
                to_version: trimmed.trim_start_matches('v').to_string(),
                restart: match test_comp.as_str() {
                    "slo" => "slo",
                    "fixdacsleep" => "dsp_service",
                    "cheapdac" => "cheapdac",
                    "rechargeables" | "passtrue" => "steamvr",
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
            return Ok(Some(AvailableUpdate {
                tag: trimmed.to_string(),
                is_prerelease: is_pre,
                force_notify: true,
                restarts: vec![delta.restart.clone()],
                deltas: vec![delta],
                affects_enabled: true,
                passtrue_pc_bumped: None,
            }));
        }
    }

    let current_core = SemVer::parse(env!("CARGO_PKG_VERSION")).ok_or("invalid package version")?;
    let repo = configured_repo(false);
    let Some((tag, is_pre)) = resolve_latest_release_tag(&repo, current_core.is_prerelease())?
    else {
        return Ok(None);
    };
    let Some(pubkey) = trusted_pubkey_path(false) else {
        return Err("No trusted release signing public key installed.".into());
    };
    let tmp = create_secure_temp_dir(&env::temp_dir(), "cornice-check")?;
    let res = verify_release_manifest(&repo, &tag, &pubkey, &tmp);
    let _ = fs::remove_dir_all(&tmp);
    let (manifest, _) = res?;

    let installed = merged_installed_versions();
    let enabled = current_enabled_modules();
    Ok(compute_component_delta(
        &manifest, &installed, &enabled, is_pre, false,
    ))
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
            state.wait_or_trigger(UPDATE_INITIAL_DELAY, &mut seen_seq);
        }
        let mut retry_delay = UPDATE_RETRY_DELAY;
        loop {
            if let Ok(mut g) = state.checking.lock() {
                *g = true;
            }
            let (result, delay) = match check_for_update() {
                Ok(upd) => {
                    if let Ok(mut g) = state.available.lock() {
                        *g = upd;
                    }
                    retry_delay = UPDATE_RETRY_DELAY;
                    (Ok(()), UPDATE_CHECK_INTERVAL)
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

pub fn launch_update(tag: &str) -> Result<(), String> {
    if !is_valid_release_tag(tag) {
        return Err("Invalid release tag.".into());
    }
    if updater_is_running() == Some(true) {
        return Err("An update is already in progress.".into());
    }
    let lock = operation_lock_path();
    if let Some(p) = lock.parent() {
        let _ = fs::create_dir_all(p);
    }
    let binary = env::current_exe().map_err(|e| e.to_string())?;
    UpdateStatus::new("verifying", tag, "Starting updater...").write()?;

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
        .arg(tag)
        .output();
    match result {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => {
            let msg = format!(
                "Could not start updater: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
            let _ = UpdateStatus::new("error", tag, &msg).write();
            Err(msg)
        }
        Err(e) => {
            let msg = format!("Could not start updater: {e}");
            let _ = UpdateStatus::new("error", tag, &msg).write();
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

pub fn run_update_worker(tag: &str) -> Result<(), String> {
    if !is_valid_release_tag(tag) {
        return Err("Invalid release tag.".into());
    }
    let repo = configured_repo(false);
    let pubkey =
        trusted_pubkey_path(false).ok_or("No trusted release signing public key installed.")?;
    let runtime = env::var_os("RUNTIME_DIRECTORY")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let tmp = create_secure_temp_dir(&runtime, "release")?;

    let outcome = (|| -> Result<(), String> {
        UpdateStatus::new(
            "verifying",
            tag,
            &format!("Verifying signature for {tag}..."),
        )
        .write()?;
        let (manifest, sums_text) = verify_release_manifest(&repo, tag, &pubkey, &tmp)?;
        let installed = merged_installed_versions();
        let enabled = current_enabled_modules();
        let Some(delta) = compute_component_delta(&manifest, &installed, &enabled, false, false)
        else {
            UpdateStatus::new("complete", tag, "Already up to date.").write()?;
            return Ok(());
        };

        let mut root_ids = Vec::new();
        let mut user_ids = Vec::new();
        for d in &delta.deltas {
            if matches!(d.id.as_str(), "core" | "slo" | "fixdacsleep") {
                root_ids.push(d.id.clone());
            } else {
                user_ids.push(d.id.clone());
            }
        }

        let mut need_steamvr_restart = false;
        let mut need_ui_restart = false;

        // A failed download must leave both the system and user install intact.
        let mut staged = Vec::new();
        if !user_ids.is_empty() {
            UpdateStatus::new(
                "downloading",
                tag,
                &format!("Downloading user components ({})...", user_ids.join(", ")),
            )
            .write()?;
            for id in &user_ids {
                let Some(comp) = manifest.components.iter().find(|c| c.id == *id) else {
                    continue;
                };
                let artifact =
                    download_and_verify_artifact(&repo, tag, &comp.artifact, &sums_text, &tmp)?;
                staged.push((id, comp, artifact));
            }
        }

        if !root_ids.is_empty() {
            if !daemon_socket_exists() {
                return Err("System helper (corniced.socket) is not running.".into());
            }
            UpdateStatus::new(
                "installing",
                tag,
                &format!("Updating system components ({})...", root_ids.join(", ")),
            )
            .write()?;
            let req = obj(vec![
                ("op", jstr("apply_root_update")),
                ("tag", jstr(tag)),
                ("components", Json::Arr(root_ids.iter().map(jstr).collect())),
            ]);
            let resp = call_daemon(&req, Duration::from_secs(600))?;
            if resp.get("ok").and_then(Json::as_bool) != Some(true) {
                let err = resp
                    .get("error")
                    .and_then(Json::as_str)
                    .unwrap_or("System component update failed.");
                return Err(err.to_string());
            }
            if resp.get("coreUpdated").and_then(Json::as_bool) == Some(true) {
                need_ui_restart = true;
            }
        }

        if !staged.is_empty() {
            let user_installed_path = user_state_dir().join("installed.json");
            let mut user_installed = read_installed_map(&user_installed_path);

            for (id, comp, artifact) in staged {
                UpdateStatus::new("installing", tag, &format!("Installing {}...", comp.name))
                    .write()?;

                match id.as_str() {
                    "rechargeables" => {
                        atomic_install_user(&artifact, &rechargeables_so_path(), 0o755)?;
                        if enabled.contains("rechargeables") {
                            need_steamvr_restart = true;
                        }
                    }
                    "passtrue" => {
                        atomic_install_user(&artifact, &passtrue_so_path(), 0o755)?;
                        if enabled.contains("passtrue") {
                            need_steamvr_restart = true;
                        }
                    }
                    "cheapdac" => {
                        let extract = tmp.join("cheapdac-extract");
                        fs::create_dir_all(&extract).map_err(|e| e.to_string())?;
                        let st = Command::new("tar")
                            .args(["-xzf"])
                            .arg(&artifact)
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
                        if enabled.contains("cheapdac") {
                            let _ = systemctl_user(&["restart", "cornice-cheapdac.service"]);
                        }
                    }
                    _ => {}
                }

                user_installed.insert(
                    comp.id.clone(),
                    InstalledEntry {
                        version: comp.version.clone(),
                        sha256: comp.sha256.clone(),
                    },
                );
            }
            write_installed_map(&user_installed_path, &user_installed)
                .map_err(|e| format!("Failed to save user installed ledger: {e}"))?;
        }

        if need_steamvr_restart {
            UpdateStatus::new(
                "installing",
                tag,
                "Restarting SteamVR to apply driver updates...",
            )
            .write()?;
            restart_steamvr()?;
        }

        UpdateStatus::new("complete", tag, &format!("Installed {tag}.")).write()?;

        if need_ui_restart {
            let _ = systemctl_user(&["restart", "cornice-ui.service"]);
        }
        Ok(())
    })();

    let _ = fs::remove_dir_all(&tmp);
    if let Err(ref e) = outcome {
        let _ = UpdateStatus::new("error", tag, e).write();
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_ordering() {
        let v010 = SemVer::parse("v0.1.0").unwrap();
        let rc1 = SemVer::parse("v0.2.0-rc.1").unwrap();
        let rc2 = SemVer::parse("v0.2.0-rc.2").unwrap();
        let v020 = SemVer::parse("0.2.0").unwrap();
        assert!(v010 < rc1 && rc1 < rc2 && rc2 < v020);
        assert!(is_valid_release_tag("v0.1.0"));
        assert!(!is_valid_release_tag("v0.1.0;rm -rf /"));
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
            },
        );
        installed.insert(
            "rechargeables".into(),
            InstalledEntry {
                version: "0.2.2".into(),
                sha256: "bbb".into(),
            },
        );
        installed.insert(
            "slo".into(),
            InstalledEntry {
                version: "0.1.0".into(),
                sha256: "old".into(),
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
}
