//! Shared paths, configuration schemas, atomic IO helpers, and live status types.

#[cfg(not(unix))]
use crate::cdp::next_nonce_bytes;
use crate::json::{jopt_str, jstr, obj, Json, JsonParser};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
#[cfg(unix)]
use std::io::Read;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const DEFAULT_REPO: &str = "kekkodance/cornice";
const EMBEDDED_STATUS_SH: &str = include_str!("../../status.sh");
const EMBEDDED_UNINSTALL_SH: &str = include_str!("../../uninstall.sh");
#[cfg(unix)]
pub const SYSTEM_LIB_DIR: &str = "/var/lib/cornice";
#[cfg(unix)]
pub const SYSTEM_SLO_ENV: &str = "/etc/default/cornice-slo";
#[cfg(unix)]
pub const SYSTEM_OWNER_UID_FILE: &str = "/var/lib/cornice/owner-uid";
pub const SYSTEM_PUBKEY_FILE: &str = "/var/lib/cornice/release-signing.pub";
pub const SYSTEM_REPO_FILE: &str = "/var/lib/cornice/release-repo";
pub const SYSTEM_INSTALLED_FILE: &str = "/var/lib/cornice/installed.json";

pub fn user_config_dir() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("cornice");
        }
    }
    if let Ok(home) = env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".config").join("cornice");
        }
    }
    PathBuf::from("/tmp/cornice-config")
}

pub fn user_share_dir() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("cornice");
        }
    }
    if let Ok(home) = env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".local/share/cornice");
        }
    }
    PathBuf::from("/tmp/cornice-share")
}

pub fn user_state_dir() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_STATE_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("cornice");
        }
    }
    if let Ok(home) = env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".local/state/cornice");
        }
    }
    PathBuf::from("/tmp/cornice-state")
}

pub fn systemd_user_dir() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("systemd/user");
        }
    }
    if let Ok(home) = env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".config/systemd/user");
        }
    }
    PathBuf::from("/tmp/cornice-systemd-user")
}

pub fn random_hex_16() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    #[cfg(unix)]
    {
        let mut f = fs::File::open("/dev/urandom")
            .map_err(|e| format!("failed to open /dev/urandom: {e}"))?;
        f.read_exact(&mut bytes)
            .map_err(|e| format!("failed to read /dev/urandom: {e}"))?;
    }
    #[cfg(not(unix))]
    {
        let nonce = next_nonce_bytes();
        bytes.copy_from_slice(&nonce[..16]);
    }
    let mut hex = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{:02x}", b);
    }
    Ok(hex)
}

pub fn write_atomic_bytes(dst: &Path, tmp_prefix: &str, contents: &[u8]) -> io::Result<()> {
    let dir = dst
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing parent dir"))?;
    fs::create_dir_all(dir)?;
    let suffix = random_hex_16().map_err(io::Error::other)?;
    let tmp = dir.join(format!("{tmp_prefix}.{suffix}"));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let result = (|| {
        f.write_all(contents)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, dst)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn write_atomic_file(dst: &Path, tmp_prefix: &str, contents: &str) -> io::Result<()> {
    write_atomic_bytes(dst, tmp_prefix, contents.as_bytes())
}

pub fn create_secure_temp_dir(base: &Path, prefix: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(base).map_err(|e| format!("failed to create {}: {e}", base.display()))?;
    let builder = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            let mut b = fs::DirBuilder::new();
            b.mode(0o700);
            b
        }
        #[cfg(not(unix))]
        {
            fs::DirBuilder::new()
        }
    };
    for _ in 0..16 {
        let suffix = random_hex_16()?;
        let candidate = base.join(format!("{prefix}-{suffix}"));
        match builder.create(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("failed to create temp dir: {e}")),
        }
    }
    Err("failed to create unique temp dir after retries".to_string())
}

pub fn is_valid_repo(s: &str) -> bool {
    let Some((owner, name)) = s.split_once('/') else {
        return false;
    };
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return false;
    }
    let ok_part = |p: &str| {
        !p.contains("..")
            && p != "."
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    ok_part(owner) && ok_part(name)
}

pub fn configured_repo(is_root: bool) -> String {
    if !is_root {
        if let Ok(r) = env::var("CORNICE_REPO") {
            if is_valid_repo(&r) {
                return r.to_ascii_lowercase();
            }
        }
    }
    let candidates = if is_root {
        vec![PathBuf::from(SYSTEM_REPO_FILE)]
    } else {
        vec![
            user_config_dir().join("release-repo"),
            PathBuf::from(SYSTEM_REPO_FILE),
        ]
    };
    for path in candidates {
        if let Ok(text) = fs::read_to_string(path) {
            let trimmed = text.trim();
            if is_valid_repo(trimmed) {
                return trimmed.to_ascii_lowercase();
            }
        }
    }
    DEFAULT_REPO.to_string()
}

pub fn trusted_pubkey_path(is_root: bool) -> Option<PathBuf> {
    if is_root {
        let p = PathBuf::from(SYSTEM_PUBKEY_FILE);
        return p.is_file().then_some(p);
    }
    let sys = PathBuf::from(SYSTEM_PUBKEY_FILE);
    if sys.is_file() {
        return Some(sys);
    }
    let usr = user_config_dir().join("release-signing.pub");
    usr.is_file().then_some(usr)
}

/* ---- Single-Link Operation config schema & strict validation ---- */

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SloConfig {
    pub router_teardown_wlanap: bool,
    pub dongle_suppress_wlan0: bool,
    pub reload_ath12k_on_resume: bool,
    pub disable_aspm_on_stream: u8, // 0, 1, 2
    pub tag_vrlink_uplink_qos: bool,
    pub drop_vrlink_mtu_probe: u8, // 0, 1, 2
    pub regdom_target: String,     // "" or 2 uppercase ASCII letters
}

impl Default for SloConfig {
    fn default() -> Self {
        Self {
            router_teardown_wlanap: true,
            dongle_suppress_wlan0: true,
            reload_ath12k_on_resume: true,
            disable_aspm_on_stream: 1,
            tag_vrlink_uplink_qos: true,
            drop_vrlink_mtu_probe: 1,
            regdom_target: String::new(),
        }
    }
}

pub fn is_valid_regdom(code: &str) -> bool {
    code.is_empty() || (code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()))
}

impl SloConfig {
    #[cfg(any(unix, test))]
    pub fn parse_env(text: &str) -> Self {
        let mut cfg = Self::default();
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            match key {
                "ROUTER_TEARDOWN_WLANAP" => cfg.router_teardown_wlanap = val != "0",
                "DONGLE_SUPPRESS_WLAN0" => cfg.dongle_suppress_wlan0 = val != "0",
                "RELOAD_ATH12K_ON_RESUME" => cfg.reload_ath12k_on_resume = val != "0",
                "DISABLE_ASPM_ON_STREAM" => {
                    if let Ok(n) = val.parse::<u8>() {
                        if n <= 2 {
                            cfg.disable_aspm_on_stream = n;
                        }
                    }
                }
                "TAG_VRLINK_UPLINK_QOS" => cfg.tag_vrlink_uplink_qos = val != "0",
                "DROP_VRLINK_MTU_PROBE" => {
                    if let Ok(n) = val.parse::<u8>() {
                        if n <= 2 {
                            cfg.drop_vrlink_mtu_probe = n;
                        }
                    }
                }
                "REGDOM_TARGET" => {
                    let up = val.to_ascii_uppercase();
                    if is_valid_regdom(&up) {
                        cfg.regdom_target = up;
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    #[cfg(any(unix, test))]
    pub fn render_env(&self) -> String {
        format!(
            "# Cornice Single-Link Operation runtime configuration\n\
             ROUTER_TEARDOWN_WLANAP={}\n\
             DONGLE_SUPPRESS_WLAN0={}\n\
             RELOAD_ATH12K_ON_RESUME={}\n\
             DISABLE_ASPM_ON_STREAM={}\n\
             TAG_VRLINK_UPLINK_QOS={}\n\
             DROP_VRLINK_MTU_PROBE={}\n\
             REGDOM_TARGET=\"{}\"\n",
            u8::from(self.router_teardown_wlanap),
            u8::from(self.dongle_suppress_wlan0),
            u8::from(self.reload_ath12k_on_resume),
            self.disable_aspm_on_stream,
            u8::from(self.tag_vrlink_uplink_qos),
            self.drop_vrlink_mtu_probe,
            self.regdom_target
        )
    }

    pub fn from_json(val: &Json) -> Result<Self, String> {
        let mut cfg = Self::default();
        if let Some(b) = val.get("routerTeardownWlanap").and_then(Json::as_bool) {
            cfg.router_teardown_wlanap = b;
        }
        if let Some(b) = val.get("dongleSuppressWlan0").and_then(Json::as_bool) {
            cfg.dongle_suppress_wlan0 = b;
        }
        if let Some(b) = val.get("reloadAth12kOnResume").and_then(Json::as_bool) {
            cfg.reload_ath12k_on_resume = b;
        }
        if let Some(n) = val.get("disableAspmOnStream").and_then(Json::as_u64) {
            if n > 2 {
                return Err("disableAspmOnStream must be 0, 1, or 2".into());
            }
            cfg.disable_aspm_on_stream = n as u8;
        }
        if let Some(b) = val.get("tagVrlinkUplinkQos").and_then(Json::as_bool) {
            cfg.tag_vrlink_uplink_qos = b;
        }
        if let Some(n) = val.get("dropVrlinkMtuProbe").and_then(Json::as_u64) {
            if n > 2 {
                return Err("dropVrlinkMtuProbe must be 0, 1, or 2".into());
            }
            cfg.drop_vrlink_mtu_probe = n as u8;
        }
        if let Some(s) = val.get("regdomTarget").and_then(Json::as_str) {
            let up = s.trim().to_ascii_uppercase();
            if !is_valid_regdom(&up) {
                return Err(
                    "regdomTarget must be empty or a 2-letter uppercase country code".into(),
                );
            }
            cfg.regdom_target = up;
        }
        Ok(cfg)
    }

    pub fn to_json(&self) -> Json {
        obj(vec![
            (
                "routerTeardownWlanap",
                Json::Bool(self.router_teardown_wlanap),
            ),
            (
                "dongleSuppressWlan0",
                Json::Bool(self.dongle_suppress_wlan0),
            ),
            (
                "reloadAth12kOnResume",
                Json::Bool(self.reload_ath12k_on_resume),
            ),
            (
                "disableAspmOnStream",
                Json::Uint(self.disable_aspm_on_stream as u64),
            ),
            ("tagVrlinkUplinkQos", Json::Bool(self.tag_vrlink_uplink_qos)),
            (
                "dropVrlinkMtuProbe",
                Json::Uint(self.drop_vrlink_mtu_probe as u64),
            ),
            ("regdomTarget", jstr(&self.regdom_target)),
        ])
    }
}

/* ---- Installed per-component version/hash ledger ---- */

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledEntry {
    pub version: String,
    pub sha256: String,
    pub pc_companion_version: Option<String>,
}

pub type InstalledMap = BTreeMap<String, InstalledEntry>;

pub fn read_installed_map(path: &Path) -> InstalledMap {
    let mut map = BTreeMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return map;
    };
    let Some(parsed) = JsonParser::parse(&text) else {
        return map;
    };
    let Some(comps) = parsed.get("components").and_then(Json::as_obj) else {
        return map;
    };
    for (id, entry) in comps {
        let ver = entry
            .get("version")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string();
        let sha = entry
            .get("sha256")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string();
        let pc_companion_version = entry
            .get("pc_companion_version")
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if !ver.is_empty() {
            map.insert(
                id.clone(),
                InstalledEntry {
                    version: ver,
                    sha256: sha,
                    pc_companion_version,
                },
            );
        }
    }
    map
}

pub fn write_installed_map(path: &Path, map: &InstalledMap) -> io::Result<()> {
    let mut entries = Vec::with_capacity(map.len());
    for (id, entry) in map {
        let mut fields = vec![
            ("version", jstr(&entry.version)),
            ("sha256", jstr(&entry.sha256)),
        ];
        if let Some(pc_ver) = &entry.pc_companion_version {
            fields.push(("pc_companion_version", jstr(pc_ver)));
        }
        entries.push((id.clone(), obj(fields)));
    }
    let root = obj(vec![
        ("schema", Json::Uint(1)),
        ("components", Json::Obj(entries)),
    ]);
    write_atomic_file(path, ".installed.tmp", &(root.to_json_string() + "\n"))
}

pub fn default_bundled_versions() -> InstalledMap {
    let mut map = BTreeMap::new();
    let bundled = include_str!("../../components.json");
    if let Some(parsed) = JsonParser::parse(bundled) {
        if let Some(comps) = parsed.get("components").and_then(Json::as_obj) {
            for (id, entry) in comps {
                if let Some(ver) = entry.get("version").and_then(Json::as_str) {
                    let pc_companion_version = entry
                        .get("pc_companion_version")
                        .and_then(Json::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    map.insert(
                        id.clone(),
                        InstalledEntry {
                            version: ver.to_string(),
                            sha256: String::new(),
                            pc_companion_version,
                        },
                    );
                }
            }
        }
    }
    map
}

pub const ALL_MODULE_IDS: [&str; 8] = [
    "rechargeables",
    "laser-first",
    "passtrue",
    "slo",
    "fixdacsleep",
    "cheapdac",
    "arcturus-tweaks",
    "fresh-paint",
];

pub fn module_artifact_path(id: &str) -> Option<PathBuf> {
    match id {
        "rechargeables" => {
            Some(user_share_dir().join("modules/rechargeables/libframe_rechargeables.so"))
        }
        "laser-first" => Some(user_share_dir().join("modules/laser-first/cornice-laser-first")),
        "passtrue" => Some(user_share_dir().join("modules/passtrue/libVkLayer_frame_passtrue.so")),
        "cheapdac" => Some(user_share_dir().join("modules/cheapdac/usb-dac-keepalive.sh")),
        "arcturus-tweaks" => {
            Some(user_share_dir().join("modules/arcturus-tweaks/libcornice_arcturus_ui.so"))
        }
        "fresh-paint" => {
            Some(user_share_dir().join("modules/fresh-paint/libcornice_fresh_paint.so"))
        }
        "slo" => Some(PathBuf::from("/var/lib/cornice/modules/slo/frame-slo.sh")),
        "fixdacsleep" => Some(PathBuf::from(
            "/var/lib/cornice/modules/fixdacsleep/libtypec_unbind_guard.so",
        )),
        _ => None,
    }
}

pub fn known_modules_path() -> PathBuf {
    user_state_dir().join("known-modules")
}

pub fn read_known_modules() -> Option<BTreeSet<String>> {
    let text = fs::read_to_string(known_modules_path()).ok()?;
    let mut set = BTreeSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if ALL_MODULE_IDS.contains(&trimmed) {
            set.insert(trimmed.to_string());
        }
    }
    Some(set)
}

pub fn write_known_modules(mods: &BTreeSet<String>) -> io::Result<()> {
    let mut body = String::new();
    for id in ALL_MODULE_IDS {
        if mods.contains(id) {
            body.push_str(id);
            body.push('\n');
        }
    }
    write_atomic_file(&known_modules_path(), ".known-modules.tmp", &body)
}

pub fn ensure_known_modules_initialized() {
    if known_modules_path().is_file() {
        return;
    }
    let mut present = BTreeSet::new();
    for id in ALL_MODULE_IDS {
        if module_artifact_path(id).is_some_and(|p| p.is_file()) {
            present.insert(id.to_string());
        }
    }
    let _ = write_known_modules(&present);
}

pub fn mark_modules_known(ids: &[&str]) -> io::Result<()> {
    let mut known = read_known_modules().unwrap_or_default();
    let mut changed = false;
    for id in ids {
        let trimmed = id.trim();
        if ALL_MODULE_IDS.contains(&trimmed) && known.insert(trimmed.to_string()) {
            changed = true;
        }
    }
    if changed {
        write_known_modules(&known)?;
    }
    Ok(())
}

pub fn compute_new_modules(
    known: &BTreeSet<String>,
    installed: &BTreeSet<String>,
    enabled: &BTreeSet<String>,
) -> Vec<String> {
    ALL_MODULE_IDS
        .iter()
        .filter(|id| installed.contains(**id) && !known.contains(**id) && !enabled.contains(**id))
        .map(|id| (*id).to_string())
        .collect()
}

pub fn prune_missing_installed_with<F>(map: &mut InstalledMap, is_present: F)
where
    F: Fn(&str) -> bool,
{
    for id in ALL_MODULE_IDS {
        if !is_present(id) {
            map.remove(id);
        }
    }
}

pub fn sync_embedded_scripts_in(dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    for (name, content) in [
        ("status.sh", EMBEDDED_STATUS_SH),
        ("uninstall.sh", EMBEDDED_UNINSTALL_SH),
    ] {
        let dst = dir.join(name);
        if fs::read(&dst).ok().as_deref() == Some(content.as_bytes()) {
            continue;
        }
        let Ok(suffix) = random_hex_16() else {
            continue;
        };
        let tmp = dir.join(format!(".{name}.{suffix}"));
        if fs::write(&tmp, content.as_bytes()).is_err() {
            let _ = fs::remove_file(&tmp);
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755));
        }
        if fs::rename(&tmp, &dst).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
}

pub fn merged_installed_versions() -> InstalledMap {
    let mut map = default_bundled_versions();
    for (k, v) in read_installed_map(Path::new(SYSTEM_INSTALLED_FILE)) {
        map.insert(k, v);
    }
    for (k, v) in read_installed_map(&user_state_dir().join("installed.json")) {
        // Older installers also wrote a user copy of core. A root update
        // changes only the system ledger, so that copy must never shadow it.
        if matches!(
            k.as_str(),
            "rechargeables"
                | "laser-first"
                | "passtrue"
                | "cheapdac"
                | "arcturus-tweaks"
                | "fresh-paint"
        ) {
            map.insert(k, v);
        }
    }
    prune_missing_installed_with(&mut map, |id| {
        module_artifact_path(id).is_none_or(|p| p.is_file())
    });
    map
}

pub fn bundled_passtrue_pc_version() -> String {
    let bundled = include_str!("../../components.json");
    JsonParser::parse(bundled)
        .and_then(|j| {
            j.get("components")?
                .get("passtrue")?
                .get("pc_companion_version")?
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "0.1.2".to_string())
}

pub fn installed_passtrue_pc_version() -> String {
    merged_installed_versions()
        .get("passtrue")
        .and_then(|e| e.pc_companion_version.clone())
        .unwrap_or_else(bundled_passtrue_pc_version)
}

/* ---- Status snapshot structs ---- */

#[derive(Debug, Clone, Default)]
pub struct RechargeablesStatus {
    pub installed: bool,
    pub enabled: bool,
    pub loaded_in_vrserver: bool,
    pub chemistry: String,
    pub version: String,
}

impl RechargeablesStatus {
    pub fn to_json(&self) -> Json {
        obj(vec![
            ("installed", Json::Bool(self.installed)),
            ("enabled", Json::Bool(self.enabled)),
            ("loadedInVrserver", Json::Bool(self.loaded_in_vrserver)),
            ("chemistry", jstr(&self.chemistry)),
            ("version", jstr(&self.version)),
        ])
    }
}

#[derive(Debug, Clone, Default)]
pub struct LaserFirstStatus {
    pub installed: bool,
    pub enabled: bool,
    pub active: bool,
    pub prefer_gamepad_mode: bool,
    pub applied_live: bool,
    pub vrserver_running: bool,
    pub version: String,
}

impl LaserFirstStatus {
    pub fn to_json(&self) -> Json {
        obj(vec![
            ("installed", Json::Bool(self.installed)),
            ("enabled", Json::Bool(self.enabled)),
            ("active", Json::Bool(self.active)),
            ("preferGamepadMode", Json::Bool(self.prefer_gamepad_mode)),
            ("appliedLive", Json::Bool(self.applied_live)),
            ("vrserverRunning", Json::Bool(self.vrserver_running)),
            ("version", jstr(&self.version)),
        ])
    }
}

#[derive(Debug, Clone, Default)]
pub struct PasstrueStatus {
    pub installed: bool,
    pub enabled: bool,
    pub loaded_in_vrcompositor: bool,
    pub distort_patched: u64,
    pub fsharp_patched: u64,
    pub fallback_count: u64,
    pub pc_status: String,
    pub dismissed_pc_hosts: Vec<String>,
    pub last_note: String,
    pub version: String,
    pub pc_companion_version: String,
}

impl PasstrueStatus {
    pub fn to_json(&self) -> Json {
        obj(vec![
            ("installed", Json::Bool(self.installed)),
            ("enabled", Json::Bool(self.enabled)),
            (
                "loadedInVrcompositor",
                Json::Bool(self.loaded_in_vrcompositor),
            ),
            ("distortPatched", Json::Uint(self.distort_patched)),
            ("fsharpPatched", Json::Uint(self.fsharp_patched)),
            ("fallbackCount", Json::Uint(self.fallback_count)),
            ("pcStatus", jstr(&self.pc_status)),
            (
                "dismissedPcHosts",
                Json::Arr(self.dismissed_pc_hosts.iter().map(jstr).collect()),
            ),
            ("lastNote", jstr(&self.last_note)),
            ("version", jstr(&self.version)),
            ("pcCompanionVersion", jstr(&self.pc_companion_version)),
        ])
    }
}

#[derive(Debug, Clone, Default)]
pub struct CheapDacStatus {
    pub installed: bool,
    pub enabled: bool,
    pub active: bool,
    pub tone_ready: bool,
    pub usb_sink: Option<String>,
    pub version: String,
}

impl CheapDacStatus {
    pub fn to_json(&self) -> Json {
        obj(vec![
            ("installed", Json::Bool(self.installed)),
            ("enabled", Json::Bool(self.enabled)),
            ("active", Json::Bool(self.active)),
            ("toneReady", Json::Bool(self.tone_ready)),
            ("usbSink", jopt_str(self.usb_sink.as_deref())),
            ("version", jstr(&self.version)),
        ])
    }
}

#[derive(Debug, Clone)]
pub struct ArcturusTweaksConfig {
    pub wb_enabled: bool,
    pub led_preview_enabled: bool,
    pub wb_mode: String,
    pub wb_kelvin: i32,
    pub wb_tamed_min: i32,
    pub wb_tamed_max: i32,
    pub notif_size_enabled: bool,
    pub notif_size_pct: i32,
}

impl Default for ArcturusTweaksConfig {
    fn default() -> Self {
        Self {
            wb_enabled: true,
            led_preview_enabled: true,
            wb_mode: "auto".to_string(),
            wb_kelvin: 4500,
            wb_tamed_min: 3500,
            wb_tamed_max: 5500,
            notif_size_enabled: true,
            notif_size_pct: 100,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ArcturusTweaksStatus {
    pub installed: bool,
    pub app_installed: bool,
    pub enabled: bool,
    pub loaded_in_cc: bool,
    pub wb_enabled: bool,
    pub led_preview_enabled: bool,
    pub wb_mode: String,
    pub wb_kelvin: i32,
    pub wb_tamed_min: i32,
    pub wb_tamed_max: i32,
    pub notif_size_enabled: bool,
    pub notif_size_pct: i32,
    pub live_cct_k: Option<i32>,
    pub version: String,
}

impl ArcturusTweaksStatus {
    pub fn to_json(&self) -> Json {
        let live_json = match self.live_cct_k {
            Some(v) if v > 0 => Json::Uint(v as u64),
            _ => Json::Null,
        };
        obj(vec![
            ("installed", Json::Bool(self.installed)),
            ("appInstalled", Json::Bool(self.app_installed)),
            ("enabled", Json::Bool(self.enabled)),
            ("loadedInCc", Json::Bool(self.loaded_in_cc)),
            ("wbEnabled", Json::Bool(self.wb_enabled)),
            ("ledPreviewEnabled", Json::Bool(self.led_preview_enabled)),
            ("wbMode", jstr(&self.wb_mode)),
            ("wbKelvin", Json::Uint(self.wb_kelvin.max(0) as u64)),
            ("wbTamedMin", Json::Uint(self.wb_tamed_min.max(0) as u64)),
            ("wbTamedMax", Json::Uint(self.wb_tamed_max.max(0) as u64)),
            ("notifSizeEnabled", Json::Bool(self.notif_size_enabled)),
            (
                "notifSizePct",
                Json::Uint(self.notif_size_pct.max(0) as u64),
            ),
            ("liveCctK", live_json),
            ("version", jstr(&self.version)),
        ])
    }
}

#[derive(Debug, Clone, Default)]
pub struct FreshPaintStatus {
    pub installed: bool,
    pub enabled: bool,
    pub loaded_in_vrserver: bool,
    pub css_served: u64,
    pub js_served: u64,
    pub version: String,
}

impl FreshPaintStatus {
    pub fn to_json(&self) -> Json {
        obj(vec![
            ("installed", Json::Bool(self.installed)),
            ("enabled", Json::Bool(self.enabled)),
            ("loadedInVrserver", Json::Bool(self.loaded_in_vrserver)),
            ("cssServed", Json::Uint(self.css_served)),
            ("jsServed", Json::Uint(self.js_served)),
            ("version", jstr(&self.version)),
        ])
    }
}

#[derive(Debug, Clone, Default)]
pub struct SloStatus {
    pub installed: bool,
    pub enabled: bool,
    pub active: bool,
    pub mode: String,
    pub rx_reorder_runtime: String,
    pub ath12k_override_enabled: bool,
    pub ath12k_reboot_needed: bool,
    pub qos_active: bool,
    pub mtu_probe_active: bool,
    pub mtu_probes_dropped: u64,
    pub config: SloConfig,
    pub version: String,
}

impl SloStatus {
    pub fn to_json(&self) -> Json {
        obj(vec![
            ("installed", Json::Bool(self.installed)),
            ("enabled", Json::Bool(self.enabled)),
            ("active", Json::Bool(self.active)),
            ("mode", jstr(&self.mode)),
            ("rxReorderRuntime", jstr(&self.rx_reorder_runtime)),
            (
                "ath12kOverrideEnabled",
                Json::Bool(self.ath12k_override_enabled),
            ),
            ("ath12kRebootNeeded", Json::Bool(self.ath12k_reboot_needed)),
            ("qosActive", Json::Bool(self.qos_active)),
            ("mtuProbeActive", Json::Bool(self.mtu_probe_active)),
            ("mtuProbesDropped", Json::Uint(self.mtu_probes_dropped)),
            ("config", self.config.to_json()),
            ("version", jstr(&self.version)),
        ])
    }

    pub fn from_json(v: &Json) -> Self {
        Self {
            installed: v.get("installed").and_then(Json::as_bool).unwrap_or(false),
            enabled: v.get("enabled").and_then(Json::as_bool).unwrap_or(false),
            active: v.get("active").and_then(Json::as_bool).unwrap_or(false),
            mode: v
                .get("mode")
                .and_then(Json::as_str)
                .unwrap_or("idle")
                .to_string(),
            rx_reorder_runtime: v
                .get("rxReorderRuntime")
                .and_then(Json::as_str)
                .unwrap_or("unknown")
                .to_string(),
            ath12k_override_enabled: v
                .get("ath12kOverrideEnabled")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            ath12k_reboot_needed: v
                .get("ath12kRebootNeeded")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            qos_active: v.get("qosActive").and_then(Json::as_bool).unwrap_or(false),
            mtu_probe_active: v
                .get("mtuProbeActive")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            mtu_probes_dropped: v
                .get("mtuProbesDropped")
                .and_then(Json::as_u64)
                .unwrap_or(0),
            config: v
                .get("config")
                .and_then(|c| SloConfig::from_json(c).ok())
                .unwrap_or_default(),
            version: v
                .get("version")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FixDacSleepStatus {
    pub installed: bool,
    pub enabled: bool,
    pub dsp_service_active: bool,
    pub guard_mapped: bool,
    pub dsp_pid: u64,
    pub partner_present: bool,
    pub version: String,
}

impl FixDacSleepStatus {
    pub fn to_json(&self) -> Json {
        obj(vec![
            ("installed", Json::Bool(self.installed)),
            ("enabled", Json::Bool(self.enabled)),
            ("dspServiceActive", Json::Bool(self.dsp_service_active)),
            ("guardMapped", Json::Bool(self.guard_mapped)),
            ("dspPid", Json::Uint(self.dsp_pid)),
            ("partnerPresent", Json::Bool(self.partner_present)),
            ("version", jstr(&self.version)),
        ])
    }

    pub fn from_json(v: &Json) -> Self {
        Self {
            installed: v.get("installed").and_then(Json::as_bool).unwrap_or(false),
            enabled: v.get("enabled").and_then(Json::as_bool).unwrap_or(false),
            dsp_service_active: v
                .get("dspServiceActive")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            guard_mapped: v
                .get("guardMapped")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            dsp_pid: v.get("dspPid").and_then(Json::as_u64).unwrap_or(0),
            partner_present: v
                .get("partnerPresent")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            version: v
                .get("version")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_slo_config_env_roundtrip() {
        let cfg = SloConfig {
            router_teardown_wlanap: true,
            dongle_suppress_wlan0: false,
            reload_ath12k_on_resume: true,
            disable_aspm_on_stream: 2,
            tag_vrlink_uplink_qos: false,
            drop_vrlink_mtu_probe: 2,
            regdom_target: "US".to_string(),
        };
        let parsed = SloConfig::parse_env(&cfg.render_env());
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn test_slo_config_validation() {
        assert!(is_valid_regdom(""));
        assert!(is_valid_regdom("US"));
        assert!(!is_valid_regdom("usa"));
        assert!(!is_valid_regdom("U1"));
        assert!(!is_valid_regdom("US;rm"));

        let bad_aspm = obj(vec![("disableAspmOnStream", Json::Uint(3))]);
        assert!(SloConfig::from_json(&bad_aspm).is_err());

        let bad_reg = obj(vec![("regdomTarget", jstr("BAD"))]);
        assert!(SloConfig::from_json(&bad_reg).is_err());
    }

    #[test]
    fn test_bundled_components_parse() {
        let map = default_bundled_versions();
        assert!(map.contains_key("core"));
        assert!(map.contains_key("rechargeables"));
        assert!(map.contains_key("laser-first"));
        assert!(map.contains_key("passtrue"));
        assert!(map.contains_key("slo"));
        assert!(map.contains_key("fixdacsleep"));
        assert!(map.contains_key("cheapdac"));
        assert!(map.contains_key("arcturus-tweaks"));
        assert!(map.contains_key("fresh-paint"));
    }

    #[test]
    fn test_prune_missing_installed() {
        let mut map = default_bundled_versions();
        prune_missing_installed_with(&mut map, |id| id != "arcturus-tweaks" && id != "slo");
        assert!(map.contains_key("core"));
        assert!(map.contains_key("rechargeables"));
        assert!(!map.contains_key("arcturus-tweaks"));
        assert!(!map.contains_key("slo"));
    }

    #[test]
    fn test_new_modules_detection() {
        let known: BTreeSet<String> = [
            "rechargeables",
            "passtrue",
            "slo",
            "fixdacsleep",
            "cheapdac",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let mut installed = known.clone();
        installed.insert("arcturus-tweaks".into());
        let mut enabled = BTreeSet::new();
        enabled.insert("rechargeables".into());

        // Newly installed disabled module triggers notification
        assert_eq!(
            compute_new_modules(&known, &installed, &enabled),
            vec!["arcturus-tweaks".to_string()]
        );

        // Once user enables it, no new-module notification is needed
        enabled.insert("arcturus-tweaks".into());
        assert!(compute_new_modules(&known, &installed, &enabled).is_empty());

        // Once recorded as known, no repeat notification even if disabled
        enabled.remove("arcturus-tweaks");
        let mut known_after = known.clone();
        known_after.insert("arcturus-tweaks".into());
        assert!(compute_new_modules(&known_after, &installed, &enabled).is_empty());
    }
}
