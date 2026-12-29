//! User-space module management: Rechargeables, PassTrue (Frame), I Have a Cheap DAC,
//! and health-check-guarded SteamVR restart.

use crate::json::{Json, JsonParser};
use crate::state::{
    installed_passtrue_pc_version, merged_installed_versions, systemd_user_dir, user_config_dir,
    user_share_dir, write_atomic_bytes, write_atomic_file, ArcturusTweaksConfig,
    ArcturusTweaksStatus, CheapDacStatus, FreshPaintStatus, LaserFirstStatus, PasstrueStatus,
    RechargeablesStatus,
};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CHEAPDAC_TONE_SIZE: u64 = 48_000 * 10 * 4; // 10s, 48kHz stereo s16le

pub fn rechargeables_so_path() -> PathBuf {
    user_share_dir().join("modules/rechargeables/libframe_rechargeables.so")
}

pub fn laser_first_bin_path() -> PathBuf {
    user_share_dir().join("modules/laser-first/cornice-laser-first")
}

pub fn laser_first_enabled_path() -> PathBuf {
    user_config_dir().join("laser-first/enabled")
}

pub fn fresh_paint_so_path() -> PathBuf {
    user_share_dir().join("modules/fresh-paint/libcornice_fresh_paint.so")
}

pub fn steamvr_dropin_path() -> PathBuf {
    systemd_user_dir().join("steamvr.service.d/zz-cornice-steamvr.conf")
}

pub fn rechargeables_dropin_path() -> PathBuf {
    systemd_user_dir().join("steamvr.service.d/zz-cornice-rechargeables.conf")
}

pub fn arcturus_ui_so_path() -> PathBuf {
    user_share_dir().join("modules/arcturus-tweaks/libcornice_arcturus_ui.so")
}

pub fn arcturus_cc_dropin_path() -> PathBuf {
    systemd_user_dir().join("arcturus-camera-control.service.d/zz-cornice-arcturus.conf")
}

pub fn arcturus_config_path() -> PathBuf {
    user_config_dir().join("arcturus-tweaks.conf")
}

pub fn rechargeables_chemistry_path() -> PathBuf {
    user_config_dir().join("rechargeables/chemistry")
}

pub fn passtrue_so_path() -> PathBuf {
    user_share_dir().join("modules/passtrue/libVkLayer_frame_passtrue.so")
}

pub fn passtrue_manifest_path() -> PathBuf {
    if let Ok(home) = env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home)
                .join(".local/share/vulkan/implicit_layer.d/VkLayer_frame_passtrue.json");
        }
    }
    user_share_dir().join("vulkan/implicit_layer.d/VkLayer_frame_passtrue.json")
}

pub fn passtrue_dismissed_hosts_path() -> PathBuf {
    user_config_dir().join("passtrue/dismissed_hosts")
}

pub fn read_passtrue_dismissed_hosts() -> Vec<String> {
    let Ok(text) = fs::read_to_string(passtrue_dismissed_hosts_path()) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn dismiss_passtrue_pc_host(host: &str) -> Result<(), String> {
    let clean = host.trim();
    if clean.is_empty() || clean.len() > 128 || clean.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("Invalid host identifier.".into());
    }
    let mut hosts = read_passtrue_dismissed_hosts();
    if !hosts.iter().any(|h| h == clean) {
        hosts.push(clean.to_string());
    }
    let body = if hosts.is_empty() {
        String::new()
    } else {
        hosts.join("\n") + "\n"
    };
    write_atomic_file(
        &passtrue_dismissed_hosts_path(),
        ".dismissed_hosts.tmp",
        &body,
    )
    .map_err(|e| format!("Failed to save dismissed PassTrue host: {e}"))?;
    Ok(())
}

pub fn cheapdac_script_path() -> PathBuf {
    user_share_dir().join("modules/cheapdac/usb-dac-keepalive.sh")
}

pub fn cheapdac_tone_path() -> PathBuf {
    user_share_dir().join("cheapdac/tone_21khz_m48db.raw")
}

pub fn cheapdac_unit_path() -> PathBuf {
    systemd_user_dir().join("cornice-cheapdac.service")
}

pub fn systemctl_user(args: &[&str]) -> io::Result<std::process::Output> {
    let mut cmd = Command::new("systemctl");
    cmd.arg("--user").args(args);
    #[cfg(unix)]
    {
        if let Ok(uid_out) = Command::new("id").arg("-u").output() {
            let uid = String::from_utf8_lossy(&uid_out.stdout).trim().to_string();
            if !uid.is_empty() {
                let runtime = format!("/run/user/{uid}");
                let bus = format!("{runtime}/bus");
                if Path::new(&bus).exists() {
                    cmd.env("XDG_RUNTIME_DIR", &runtime);
                    cmd.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={bus}"));
                }
            }
        }
    }
    cmd.output()
}

pub fn find_process_pid_by_comm(target_comm: &str) -> Option<u32> {
    let entries = fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
            if comm.trim() == target_comm {
                return Some(pid);
            }
        }
    }
    None
}

pub fn find_process_pid_by_exe_basename(target_exe: &str) -> Option<u32> {
    let entries = fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if let Ok(exe) = fs::read_link(entry.path().join("exe")) {
            if let Some(fname) = exe.file_name().and_then(|s| s.to_str()) {
                if fname == target_exe || fname.strip_suffix(" (deleted)") == Some(target_exe) {
                    return Some(pid);
                }
            }
        }
    }
    None
}

pub fn process_maps_contains(pid: u32, needle: &str) -> bool {
    fs::read_to_string(format!("/proc/{pid}/maps"))
        .map(|m| m.contains(needle))
        .unwrap_or(false)
}

/* ---- Rechargeables ---- */

pub fn read_chemistry() -> &'static str {
    match fs::read_to_string(rechargeables_chemistry_path()) {
        Ok(s) => match s.trim().to_ascii_lowercase().as_str() {
            "alkaline" => "alkaline",
            "nimh" | "ni-mh" => "nimh",
            _ => "nimh",
        },
        Err(_) => "nimh",
    }
}

pub fn write_chemistry(val: &str) -> Result<&'static str, String> {
    let clean = match val.trim().to_ascii_lowercase().as_str() {
        "alkaline" => "alkaline",
        "nimh" | "ni-mh" => "nimh",
        _ => return Err("Chemistry must be 'alkaline' or 'nimh'.".into()),
    };
    write_atomic_file(
        &rechargeables_chemistry_path(),
        ".chemistry.tmp",
        &format!("{clean}\n"),
    )
    .map_err(|e| format!("Failed to save battery chemistry: {e}"))?;
    Ok(clean)
}

fn parse_ld_preload_from_systemd_env(raw: &str) -> String {
    let mut res = String::new();
    let chars: Vec<char> = raw.chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        while i < n && (chars[i] == ' ' || chars[i] == '\t') {
            i += 1;
        }
        if i >= n {
            break;
        }
        let mut tok = String::new();
        let mut inq = false;
        while i < n {
            let c = chars[i];
            if inq {
                if c == '\\' && i + 1 < n {
                    i += 1;
                    tok.push(match chars[i] {
                        't' => '\t',
                        'n' => '\n',
                        'r' => '\r',
                        other => other,
                    });
                } else if c == '"' {
                    inq = false;
                } else {
                    tok.push(c);
                }
            } else if c == ' ' || c == '\t' {
                break;
            } else if c == '"' {
                inq = true;
            } else {
                tok.push(c);
            }
            i += 1;
        }
        if let Some(val) = tok.strip_prefix("LD_PRELOAD=") {
            res = val.to_string();
        }
    }
    res
}

fn escape_systemd_env_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '%' => out.push_str("%%"),
            other => out.push(other),
        }
    }
    out
}

fn rechargeables_is_enabled() -> bool {
    if let Ok(text) = fs::read_to_string(steamvr_dropin_path()) {
        if text.contains("libframe_rechargeables.so") {
            return true;
        }
    }
    rechargeables_dropin_path().is_file()
}

fn fresh_paint_is_enabled() -> bool {
    if let Ok(text) = fs::read_to_string(steamvr_dropin_path()) {
        if text.contains("libcornice_fresh_paint.so") {
            return true;
        }
    }
    false
}

fn compose_steamvr_ld_preload(
    existing: &str,
    rech_so: Option<&str>,
    fresh_paint_so: Option<&str>,
) -> String {
    let mut parts: Vec<String> = existing
        .split([':', ' ', '\t'])
        .filter(|item| {
            !item.is_empty()
                && !item.ends_with("/libframe_rechargeables.so")
                && !item.ends_with("/libcornice_fresh_paint.so")
                && !item.ends_with("/libcornice_arcturus_xr.so")
                && Some(*item) != rech_so
                && Some(*item) != fresh_paint_so
        })
        .map(str::to_owned)
        .collect();
    if let Some(p) = rech_so {
        parts.push(p.to_string());
    }
    if let Some(p) = fresh_paint_so {
        parts.push(p.to_string());
    }
    parts.join(":")
}

fn restore_steamvr_dropins(
    unified: &Path,
    legacy_rech: &Path,
    prev_unified: Option<&str>,
    prev_legacy: Option<&str>,
) {
    let _ = fs::remove_file(unified);
    let _ = fs::remove_file(legacy_rech);
    if let Some(old) = prev_unified {
        let _ = write_atomic_file(unified, ".zz-cornice-steamvr.tmp", old);
    }
    if let Some(old) = prev_legacy {
        let _ = write_atomic_file(legacy_rech, ".zz-cornice-rechargeables.tmp", old);
    }
    let _ = systemctl_user(&["daemon-reload"]);
}

fn remove_file_if_exists(path: &Path) -> Result<bool, String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Failed to remove {}: {e}", path.display())),
    }
}

fn sync_steamvr_ld_preload(
    want_rech: bool,
    want_fresh_paint: bool,
    require_rech: bool,
    require_fresh_paint: bool,
) -> Result<(), String> {
    let unified = steamvr_dropin_path();
    let legacy_rech = rechargeables_dropin_path();
    let rech_so = rechargeables_so_path();
    let fp_so = fresh_paint_so_path();

    let rech_present = rech_so.is_file();
    let fp_present = fp_so.is_file();

    if want_rech && require_rech && !rech_present {
        return Err(format!(
            "Rechargeables driver is not installed at {}",
            rech_so.display()
        ));
    }
    if want_fresh_paint && require_fresh_paint && !fp_present {
        return Err(format!(
            "Fresh Paint library is not installed at {}",
            fp_so.display()
        ));
    }

    let keep_rech = want_rech && rech_present;
    let keep_fp = want_fresh_paint && fp_present;

    let prev_unified = fs::read_to_string(&unified).ok();
    let prev_legacy = fs::read_to_string(&legacy_rech).ok();

    let removed_u = remove_file_if_exists(&unified)?;
    let removed_l = match remove_file_if_exists(&legacy_rech) {
        Ok(v) => v,
        Err(e) => {
            if removed_u {
                restore_steamvr_dropins(
                    &unified,
                    &legacy_rech,
                    prev_unified.as_deref(),
                    prev_legacy.as_deref(),
                );
            }
            return Err(e);
        }
    };
    let had_any = removed_u || removed_l;
    if had_any {
        match systemctl_user(&["daemon-reload"]) {
            Ok(out) if out.status.success() => {}
            Ok(_) => {
                restore_steamvr_dropins(
                    &unified,
                    &legacy_rech,
                    prev_unified.as_deref(),
                    prev_legacy.as_deref(),
                );
                return Err("systemctl --user daemon-reload returned an error".into());
            }
            Err(e) => {
                restore_steamvr_dropins(
                    &unified,
                    &legacy_rech,
                    prev_unified.as_deref(),
                    prev_legacy.as_deref(),
                );
                return Err(format!("systemctl --user daemon-reload failed: {e}"));
            }
        }
    }

    if !keep_rech && !keep_fp {
        return Ok(());
    }

    let env_out = match systemctl_user(&["show", "-p", "Environment", "--value", "steamvr.service"])
    {
        Ok(out) if out.status.success() => out,
        Ok(_) => {
            restore_steamvr_dropins(
                &unified,
                &legacy_rech,
                prev_unified.as_deref(),
                prev_legacy.as_deref(),
            );
            return Err("systemctl --user show steamvr.service returned an error".into());
        }
        Err(e) => {
            restore_steamvr_dropins(
                &unified,
                &legacy_rech,
                prev_unified.as_deref(),
                prev_legacy.as_deref(),
            );
            return Err(format!("Could not query steamvr.service environment: {e}"));
        }
    };
    let raw_env = String::from_utf8_lossy(&env_out.stdout);
    let existing = parse_ld_preload_from_systemd_env(raw_env.trim());
    let rech_str = rech_so.to_string_lossy();
    let fp_str = fp_so.to_string_lossy();

    let joined = compose_steamvr_ld_preload(
        &existing,
        keep_rech.then_some(rech_str.as_ref()),
        keep_fp.then_some(fp_str.as_ref()),
    );
    let escaped = escape_systemd_env_value(&joined);
    let content = format!("[Service]\nEnvironment=\"LD_PRELOAD={escaped}\"\n");

    if let Err(e) = write_atomic_file(&unified, ".zz-cornice-steamvr.tmp", &content) {
        restore_steamvr_dropins(
            &unified,
            &legacy_rech,
            prev_unified.as_deref(),
            prev_legacy.as_deref(),
        );
        return Err(format!("Failed to install SteamVR LD_PRELOAD drop-in: {e}"));
    }

    match systemctl_user(&["daemon-reload"]) {
        Ok(out) if out.status.success() => Ok(()),
        Ok(_) => {
            restore_steamvr_dropins(
                &unified,
                &legacy_rech,
                prev_unified.as_deref(),
                prev_legacy.as_deref(),
            );
            Err("systemctl --user daemon-reload returned an error".into())
        }
        Err(e) => {
            restore_steamvr_dropins(
                &unified,
                &legacy_rech,
                prev_unified.as_deref(),
                prev_legacy.as_deref(),
            );
            Err(format!("systemctl --user daemon-reload failed: {e}"))
        }
    }
}

pub fn set_rechargeables_enabled(enable: bool) -> Result<(), String> {
    if enable && !rechargeables_chemistry_path().exists() {
        let _ = write_chemistry("nimh");
    }
    sync_steamvr_ld_preload(enable, fresh_paint_is_enabled(), enable, false)
}

pub fn set_fresh_paint_enabled(enable: bool) -> Result<(), String> {
    sync_steamvr_ld_preload(rechargeables_is_enabled(), enable, false, enable)
}

pub fn read_fresh_paint_status() -> FreshPaintStatus {
    let installed = fresh_paint_so_path().is_file();
    let enabled = fresh_paint_is_enabled();
    let vr_pid = find_process_pid_by_comm("vrserver");
    let loaded_in_vrserver = vr_pid
        .map(|pid| process_maps_contains(pid, "libcornice_fresh_paint.so"))
        .unwrap_or(false);

    let mut css_served = 0u64;
    let mut js_served = 0u64;
    if let Some(pid) = vr_pid {
        if loaded_in_vrserver {
            let rt_dir = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| {
                #[cfg(unix)]
                {
                    let uid = Command::new("id")
                        .arg("-u")
                        .output()
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .unwrap_or_else(|| "1000".to_string());
                    format!("/run/user/{uid}")
                }
                #[cfg(not(unix))]
                {
                    "/tmp".to_string()
                }
            });
            let state_path = PathBuf::from(rt_dir).join("cornice-fresh-paint/state");
            if let Ok(text) = fs::read_to_string(&state_path) {
                let mut file_pid: Option<u32> = None;
                for line in text.lines() {
                    if let Some((k, v)) = line.split_once('=') {
                        match k.trim() {
                            "pid" => file_pid = v.trim().parse().ok(),
                            "css_served" => css_served = v.trim().parse().unwrap_or(0),
                            "js_served" => js_served = v.trim().parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                }
                if file_pid != Some(pid) {
                    css_served = 0;
                    js_served = 0;
                }
            }
        }
    }

    let versions = merged_installed_versions();
    let version = versions
        .get("fresh-paint")
        .map(|e| e.version.clone())
        .unwrap_or_default();

    FreshPaintStatus {
        installed,
        enabled,
        loaded_in_vrserver,
        css_served,
        js_served,
        version,
    }
}

pub fn read_rechargeables_status() -> RechargeablesStatus {
    let installed = rechargeables_so_path().is_file();
    let enabled = rechargeables_is_enabled();
    let loaded_in_vrserver = find_process_pid_by_comm("vrserver")
        .map(|pid| process_maps_contains(pid, "libframe_rechargeables.so"))
        .unwrap_or(false);
    let versions = merged_installed_versions();
    let version = versions
        .get("rechargeables")
        .map(|e| e.version.clone())
        .unwrap_or_default();

    RechargeablesStatus {
        installed,
        enabled,
        loaded_in_vrserver,
        chemistry: read_chemistry().to_string(),
        version,
    }
}

/* ---- Laser First (dashboard.preferGamepadMode = false) ---- */

const LASER_FIRST_MAX_SYNC_ATTEMPTS: u8 = 6;
const LASER_FIRST_SYNC_RETRY_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
struct LaserFirstSyncTracker {
    pid: u32,
    synced: bool,
    attempts: u8,
    last_attempt: Option<Instant>,
}

static LASER_FIRST_SYNC: Mutex<LaserFirstSyncTracker> = Mutex::new(LaserFirstSyncTracker {
    pid: 0,
    synced: false,
    attempts: 0,
    last_attempt: None,
});

fn mark_laser_first_synced(pid: u32) {
    if let Ok(mut g) = LASER_FIRST_SYNC.lock() {
        g.pid = pid;
        g.synced = true;
        g.attempts = 0;
        g.last_attempt = None;
    }
}

fn reset_laser_first_sync_tracker() {
    if let Ok(mut g) = LASER_FIRST_SYNC.lock() {
        g.pid = 0;
        g.synced = false;
        g.attempts = 0;
        g.last_attempt = None;
    }
}

fn runtime_dir_path() -> PathBuf {
    if let Ok(rt) = env::var("XDG_RUNTIME_DIR") {
        if !rt.is_empty() {
            return PathBuf::from(rt);
        }
    }
    #[cfg(unix)]
    {
        let uid = Command::new("id")
            .arg("-u")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "1000".to_string());
        PathBuf::from(format!("/run/user/{uid}"))
    }
    #[cfg(not(unix))]
    {
        env::temp_dir()
    }
}

fn laser_first_runtime_state_path() -> PathBuf {
    runtime_dir_path().join("cornice-laser-first/state")
}

pub fn steamvr_vrsettings_path() -> PathBuf {
    if let Ok(override_path) = env::var("CORNICE_STEAMVR_SETTINGS") {
        if !override_path.is_empty() {
            return PathBuf::from(override_path);
        }
    }
    let config_root = env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var("HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .unwrap_or_else(|| PathBuf::from("/tmp"));

    let vrpath = config_root.join("openvr/openvrpaths.vrpath");
    if let Ok(text) = fs::read_to_string(&vrpath) {
        if let Some(parsed) = JsonParser::parse(&text) {
            if let Some(dir) = parsed
                .get("config")
                .and_then(Json::as_arr)
                .and_then(|arr| arr.first())
                .and_then(Json::as_str)
                .filter(|s| !s.is_empty())
            {
                return PathBuf::from(dir).join("steamvr.vrsettings");
            }
        }
    }
    config_root.join("openvr/config/steamvr.vrsettings")
}

pub fn laser_first_is_enabled() -> bool {
    fs::read_to_string(laser_first_enabled_path())
        .map(|s| s.trim() == "1")
        .unwrap_or(false)
}

#[derive(Debug, Clone)]
struct JsonObjEntry {
    key: String,
    entry_start: usize,
    entry_end: usize,
    val_start: usize,
    val_end: usize,
}

fn json_skip_ws(b: &[u8], pos: &mut usize) {
    while *pos < b.len() && matches!(b[*pos], b' ' | b'\t' | b'\r' | b'\n') {
        *pos += 1;
    }
}

fn json_scan_string(b: &[u8], pos: &mut usize) -> Option<(usize, usize, String)> {
    let start = *pos;
    if b.get(*pos) != Some(&b'"') {
        return None;
    }
    *pos += 1;
    while *pos < b.len() {
        let ch = b[*pos];
        if ch == b'"' {
            *pos += 1;
            let raw = std::str::from_utf8(&b[start..*pos]).ok()?;
            let decoded = JsonParser::parse(raw)?.as_str()?.to_owned();
            return Some((start, *pos, decoded));
        }
        if ch == b'\\' {
            *pos += 2;
        } else {
            *pos += 1;
        }
    }
    None
}

fn json_scan_value(b: &[u8], pos: &mut usize, depth: usize) -> Option<(usize, usize)> {
    if depth >= 128 {
        return None;
    }
    json_skip_ws(b, pos);
    let start = *pos;
    let first = *b.get(*pos)?;
    match first {
        b'"' => {
            let (_, end, _) = json_scan_string(b, pos)?;
            Some((start, end))
        }
        b'{' => {
            *pos += 1;
            json_skip_ws(b, pos);
            if b.get(*pos) == Some(&b'}') {
                *pos += 1;
                return Some((start, *pos));
            }
            loop {
                json_skip_ws(b, pos);
                json_scan_string(b, pos)?;
                json_skip_ws(b, pos);
                if b.get(*pos) != Some(&b':') {
                    return None;
                }
                *pos += 1;
                json_scan_value(b, pos, depth + 1)?;
                json_skip_ws(b, pos);
                match b.get(*pos)? {
                    b',' => *pos += 1,
                    b'}' => {
                        *pos += 1;
                        return Some((start, *pos));
                    }
                    _ => return None,
                }
            }
        }
        b'[' => {
            *pos += 1;
            json_skip_ws(b, pos);
            if b.get(*pos) == Some(&b']') {
                *pos += 1;
                return Some((start, *pos));
            }
            loop {
                json_scan_value(b, pos, depth + 1)?;
                json_skip_ws(b, pos);
                match b.get(*pos)? {
                    b',' => *pos += 1,
                    b']' => {
                        *pos += 1;
                        return Some((start, *pos));
                    }
                    _ => return None,
                }
            }
        }
        b't' => {
            if b.get(*pos..*pos + 4) == Some(b"true") {
                *pos += 4;
                Some((start, *pos))
            } else {
                None
            }
        }
        b'f' => {
            if b.get(*pos..*pos + 5) == Some(b"false") {
                *pos += 5;
                Some((start, *pos))
            } else {
                None
            }
        }
        b'n' => {
            if b.get(*pos..*pos + 4) == Some(b"null") {
                *pos += 4;
                Some((start, *pos))
            } else {
                None
            }
        }
        b'-' | b'0'..=b'9' => {
            if b[*pos] == b'-' {
                *pos += 1;
            }
            while *pos < b.len()
                && matches!(b[*pos], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
            {
                *pos += 1;
            }
            Some((start, *pos))
        }
        _ => None,
    }
}

fn json_scan_object_entries(b: &[u8], open_brace: usize) -> Option<(Vec<JsonObjEntry>, usize)> {
    if b.get(open_brace) != Some(&b'{') {
        return None;
    }
    let mut pos = open_brace + 1;
    let mut entries = Vec::new();
    json_skip_ws(b, &mut pos);
    if b.get(pos) == Some(&b'}') {
        return Some((entries, pos));
    }
    loop {
        json_skip_ws(b, &mut pos);
        let (key_start, _, key) = json_scan_string(b, &mut pos)?;
        json_skip_ws(b, &mut pos);
        if b.get(pos) != Some(&b':') {
            return None;
        }
        pos += 1;
        let (val_start, val_end) = json_scan_value(b, &mut pos, 1)?;
        entries.push(JsonObjEntry {
            key,
            entry_start: key_start,
            entry_end: val_end,
            val_start,
            val_end,
        });
        json_skip_ws(b, &mut pos);
        match b.get(pos)? {
            b',' => pos += 1,
            b'}' => return Some((entries, pos)),
            _ => return None,
        }
    }
}

pub fn parse_vrsettings_prefer_gamepad_mode(input: &str) -> Option<bool> {
    let trimmed = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let parsed = JsonParser::parse(trimmed)?;
    let root = parsed.as_obj()?;
    // Match SteamVR JsonCpp semantics: last duplicate key wins.
    let dash = root
        .iter()
        .rev()
        .find(|(k, _)| k == "dashboard")?
        .1
        .as_obj()?;
    dash.iter()
        .rev()
        .find(|(k, _)| k == "preferGamepadMode")?
        .1
        .as_bool()
}

fn remove_object_entry(
    input: &str,
    open_brace: usize,
    close_brace: usize,
    entries: &[JsonObjEntry],
    idx: usize,
) -> String {
    let mut s = String::with_capacity(input.len());
    if entries.len() == 1 {
        s.push_str(&input[..open_brace + 1]);
        s.push_str(&input[close_brace..]);
    } else if idx == 0 {
        s.push_str(&input[..entries[0].entry_start]);
        s.push_str(&input[entries[1].entry_start..]);
    } else {
        s.push_str(&input[..entries[idx - 1].entry_end]);
        s.push_str(&input[entries[idx].entry_end..]);
    }
    s
}

/// Surgically updates or removes `"dashboard"."preferGamepadMode"` inside
/// `steamvr.vrsettings` without re-serializing unrelated sections or floats.
pub fn edit_vrsettings_prefer_gamepad_mode(
    input: &str,
    desired: Option<bool>,
) -> Result<Option<String>, String> {
    let (bom, body) = match input.strip_prefix('\u{FEFF}') {
        Some(rest) => ("\u{FEFF}", rest),
        None => ("", input),
    };
    if body.trim().is_empty() {
        return match desired {
            Some(v) => Ok(Some(format!(
                "{bom}{{\n   \"dashboard\" : {{\n      \"preferGamepadMode\" : {}\n   }}\n}}\n",
                if v { "true" } else { "false" }
            ))),
            None => Ok(None),
        };
    }

    let bytes = body.as_bytes();
    let mut pos = 0usize;
    json_skip_ws(bytes, &mut pos);
    let root_open = pos;
    let (root_entries, root_close) = json_scan_object_entries(bytes, root_open)
        .ok_or_else(|| "steamvr.vrsettings is not a valid JSON object".to_string())?;
    let mut tail = root_close + 1;
    json_skip_ws(bytes, &mut tail);
    if tail != bytes.len() {
        return Err("steamvr.vrsettings has trailing data after root object".into());
    }

    let out = if let Some(dash) = root_entries.iter().rev().find(|e| e.key == "dashboard") {
        let Some((dash_entries, dash_close)) = json_scan_object_entries(bytes, dash.val_start)
        else {
            if desired.is_none() {
                return Ok(None);
            }
            return Err("steamvr.vrsettings dashboard section is not a JSON object".into());
        };
        let matching: Vec<usize> = dash_entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| (e.key == "preferGamepadMode").then_some(i))
            .collect();

        match (desired, matching.last().copied()) {
            (Some(val), Some(last_idx)) => {
                let lit = if val { "true" } else { "false" };
                if matching.len() == 1
                    && &body[dash_entries[last_idx].val_start..dash_entries[last_idx].val_end]
                        == lit
                {
                    return Ok(None);
                }
                let target = &dash_entries[last_idx];
                let mut cur = String::with_capacity(body.len() + 8);
                cur.push_str(&body[..target.val_start]);
                cur.push_str(lit);
                cur.push_str(&body[target.val_end..]);
                // Remove any earlier duplicate preferGamepadMode keys cleanly from back to front.
                for &dup_idx in matching[..matching.len() - 1].iter().rev() {
                    let b = cur.as_bytes();
                    let (re, _) = json_scan_object_entries(b, root_open)
                        .ok_or("steamvr.vrsettings re-scan failed")?;
                    let d = re
                        .iter()
                        .rev()
                        .find(|e| e.key == "dashboard")
                        .ok_or("missing dashboard")?;
                    let (de, dc) = json_scan_object_entries(b, d.val_start)
                        .ok_or("steamvr.vrsettings dashboard re-scan failed")?;
                    cur = remove_object_entry(&cur, d.val_start, dc, &de, dup_idx);
                }
                cur
            }
            (Some(val), None) => {
                let lit = if val { "true" } else { "false" };
                let mut s = String::with_capacity(body.len() + 48);
                if let Some(last) = dash_entries.last() {
                    s.push_str(&body[..last.entry_end]);
                    s.push_str(",\n      \"preferGamepadMode\" : ");
                    s.push_str(lit);
                    s.push_str(&body[last.entry_end..]);
                } else {
                    s.push_str(&body[..dash.val_start + 1]);
                    s.push_str("\n      \"preferGamepadMode\" : ");
                    s.push_str(lit);
                    s.push_str("\n   ");
                    s.push_str(&body[dash_close..]);
                }
                s
            }
            (None, None) => return Ok(None),
            (None, Some(_)) => {
                let mut cur = body.to_string();
                for &idx in matching.iter().rev() {
                    let b = cur.as_bytes();
                    let (re, _) = json_scan_object_entries(b, root_open)
                        .ok_or("steamvr.vrsettings re-scan failed")?;
                    let d = re
                        .iter()
                        .rev()
                        .find(|e| e.key == "dashboard")
                        .ok_or("missing dashboard")?;
                    let (de, dc) = json_scan_object_entries(b, d.val_start)
                        .ok_or("steamvr.vrsettings dashboard re-scan failed")?;
                    cur = remove_object_entry(&cur, d.val_start, dc, &de, idx);
                }
                cur
            }
        }
    } else {
        match desired {
            None => return Ok(None),
            Some(val) => {
                let lit = if val { "true" } else { "false" };
                let mut s = String::with_capacity(body.len() + 80);
                if let Some(last) = root_entries.last() {
                    s.push_str(&body[..last.entry_end]);
                    s.push_str(",\n   \"dashboard\" : {\n      \"preferGamepadMode\" : ");
                    s.push_str(lit);
                    s.push_str("\n   }");
                    s.push_str(&body[last.entry_end..]);
                } else {
                    s.push_str(&body[..root_open + 1]);
                    s.push_str("\n   \"dashboard\" : {\n      \"preferGamepadMode\" : ");
                    s.push_str(lit);
                    s.push_str("\n   }\n");
                    s.push_str(&body[root_close..]);
                }
                s
            }
        }
    };

    if JsonParser::parse(&out).is_none() {
        return Err("Refusing to write malformed steamvr.vrsettings update".into());
    }
    Ok(Some(if bom.is_empty() {
        out
    } else {
        format!("{bom}{out}")
    }))
}

fn update_vrsettings_file_offline(desired: Option<bool>) -> Result<(), String> {
    let path = steamvr_vrsettings_path();
    let existing = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("Failed to read {}: {e}", path.display())),
    };
    if let Some(updated) = edit_vrsettings_prefer_gamepad_mode(&existing, desired)? {
        write_atomic_file(&path, ".steamvr.vrsettings.tmp", &updated)
            .map_err(|e| format!("Failed to update {}: {e}", path.display()))?;
    }
    Ok(())
}

struct LaserFirstRuntimeState {
    pid: u32,
    prefer_gamepad_mode: bool,
    applied_live: bool,
}

fn read_laser_first_runtime_state(expected_pid: u32) -> Option<LaserFirstRuntimeState> {
    let text = fs::read_to_string(laser_first_runtime_state_path()).ok()?;
    let mut pid: Option<u32> = None;
    let mut prefer_gamepad: Option<bool> = None;
    let mut applied_live = false;
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "pid" => pid = v.trim().parse().ok(),
                "prefer_gamepad_mode" => match v.trim() {
                    "true" => prefer_gamepad = Some(true),
                    "false" => prefer_gamepad = Some(false),
                    _ => {}
                },
                "applied_live" => applied_live = v.trim() == "1",
                _ => {}
            }
        }
    }
    if pid == Some(expected_pid) {
        Some(LaserFirstRuntimeState {
            pid: expected_pid,
            prefer_gamepad_mode: prefer_gamepad?,
            applied_live,
        })
    } else {
        None
    }
}

fn write_laser_first_runtime_state(pid: u32, prefer_gamepad_mode: bool, applied_live: bool) {
    let body = format!(
        "pid={pid}\nprefer_gamepad_mode={}\napplied_live={}\n",
        if prefer_gamepad_mode { "true" } else { "false" },
        if applied_live { 1 } else { 0 }
    );
    let _ = write_atomic_file(&laser_first_runtime_state_path(), ".state.tmp", &body);
}

enum HelperOutcome {
    Live(bool),
    Offline,
}

fn run_laser_first_helper(op: &str) -> Result<HelperOutcome, String> {
    let bin = laser_first_bin_path();
    if !bin.is_file() {
        return Ok(HelperOutcome::Offline);
    }
    let out = Command::new(&bin)
        .args(["set", op])
        .output()
        .map_err(|e| format!("Failed to execute {}: {e}", bin.display()))?;
    match out.status.code() {
        Some(0) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                if let Some(val) = line.strip_prefix("preferGamepadMode=") {
                    if val.trim() == "false" {
                        return Ok(HelperOutcome::Live(false));
                    }
                    if val.trim() == "true" {
                        return Ok(HelperOutcome::Live(true));
                    }
                }
            }
            Ok(HelperOutcome::Live(op != "false"))
        }
        Some(2) => Ok(HelperOutcome::Offline),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                "Failed to update SteamVR preferGamepadMode setting.".into()
            } else {
                err
            })
        }
    }
}

pub fn set_laser_first_enabled(enable: bool) -> Result<(), String> {
    if enable && !laser_first_bin_path().is_file() {
        return Err(format!(
            "Laser First helper is not installed at {}",
            laser_first_bin_path().display()
        ));
    }

    let vr_pid = find_process_pid_by_comm("vrserver");
    let helper_op = if enable { "false" } else { "remove" };
    let live_res = if vr_pid.is_some() {
        run_laser_first_helper(helper_op)?
    } else {
        HelperOutcome::Offline
    };

    match live_res {
        HelperOutcome::Live(actual_prefer_gamepad) => {
            if let Some(pid) = vr_pid {
                write_laser_first_runtime_state(pid, actual_prefer_gamepad, true);
                mark_laser_first_synced(pid);
            }
        }
        HelperOutcome::Offline => {
            // Never silently edit steamvr.vrsettings behind a running vrserver:
            // vrserver does not reload the file and may overwrite it on shutdown.
            if vr_pid.is_some() && find_process_pid_by_comm("vrserver").is_some() {
                return Err(
                    "SteamVR is still starting or did not respond to OpenVR settings. Try again in a moment."
                        .into(),
                );
            }
            update_vrsettings_file_offline(if enable { Some(false) } else { None })?;
            let _ = fs::remove_file(laser_first_runtime_state_path());
            reset_laser_first_sync_tracker();
        }
    }

    if enable {
        write_atomic_file(&laser_first_enabled_path(), ".enabled.tmp", "1\n")
            .map_err(|e| format!("Failed to save Laser First state: {e}"))?;
    } else {
        let _ = remove_file_if_exists(&laser_first_enabled_path())?;
    }
    Ok(())
}

/// Ensures an enabled Laser First setting is applied to a newly started vrserver
/// even if SteamVR previously crashed before flushing steamvr.vrsettings to disk.
pub fn sync_laser_first_if_needed() {
    if !laser_first_is_enabled() || !laser_first_bin_path().is_file() {
        return;
    }
    let Some(pid) = find_process_pid_by_comm("vrserver") else {
        reset_laser_first_sync_tracker();
        return;
    };

    let should_try = {
        let Ok(mut g) = LASER_FIRST_SYNC.lock() else {
            return;
        };
        if g.pid != pid {
            g.pid = pid;
            g.synced = false;
            g.attempts = 0;
            g.last_attempt = None;
        }
        if g.synced || g.attempts >= LASER_FIRST_MAX_SYNC_ATTEMPTS {
            return;
        }
        if g.last_attempt
            .is_some_and(|t| t.elapsed() < LASER_FIRST_SYNC_RETRY_INTERVAL)
        {
            return;
        }
        true
    };
    if !should_try {
        return;
    }

    let file_val = fs::read_to_string(steamvr_vrsettings_path())
        .ok()
        .and_then(|s| parse_vrsettings_prefer_gamepad_mode(&s));
    let rt_ok = read_laser_first_runtime_state(pid)
        .is_some_and(|st| st.pid == pid && !st.prefer_gamepad_mode);
    if rt_ok || file_val == Some(false) {
        mark_laser_first_synced(pid);
        return;
    }

    if let Ok(mut g) = LASER_FIRST_SYNC.lock() {
        g.attempts = g.attempts.saturating_add(1);
        g.last_attempt = Some(Instant::now());
    }
    if let Ok(HelperOutcome::Live(actual)) = run_laser_first_helper("false") {
        write_laser_first_runtime_state(pid, actual, true);
        if !actual {
            mark_laser_first_synced(pid);
        }
    }
}

pub fn read_laser_first_status() -> LaserFirstStatus {
    let installed = laser_first_bin_path().is_file();
    let enabled = laser_first_is_enabled();
    let vr_pid = find_process_pid_by_comm("vrserver");
    let vrserver_running = vr_pid.is_some();

    let file_prefer_gamepad = fs::read_to_string(steamvr_vrsettings_path())
        .ok()
        .and_then(|s| parse_vrsettings_prefer_gamepad_mode(&s));

    let rt = vr_pid.and_then(read_laser_first_runtime_state);
    let (prefer_gamepad_mode, applied_live) = if let Some(st) = rt {
        (st.prefer_gamepad_mode, st.applied_live)
    } else {
        let pref = file_prefer_gamepad.unwrap_or(true);
        (pref, false)
    };

    let active = enabled && !prefer_gamepad_mode;
    let versions = merged_installed_versions();
    let version = versions
        .get("laser-first")
        .map(|e| e.version.clone())
        .unwrap_or_default();

    LaserFirstStatus {
        installed,
        enabled,
        active,
        prefer_gamepad_mode,
        applied_live,
        vrserver_running,
        version,
    }
}

/* ---- Arcturus Tweaks ---- */

pub fn arcturus_app_installed() -> bool {
    if systemd_user_dir()
        .join("arcturus-camera-control.service")
        .is_file()
    {
        return true;
    }
    if let Ok(out) = systemctl_user(&[
        "show",
        "-p",
        "LoadState",
        "--value",
        "arcturus-camera-control.service",
    ]) {
        if String::from_utf8_lossy(&out.stdout).trim() == "loaded" {
            return true;
        }
    }
    if let Ok(home) = env::var("HOME") {
        if !home.is_empty()
            && PathBuf::from(home)
                .join(".local/share/Steam/steamapps/common/ArcturusVisionCamera/camera-control/CameraControl")
                .is_file()
        {
            return true;
        }
    }
    false
}

pub fn round_arcturus_kelvin(k: i32) -> i32 {
    let clamped = k.clamp(2800, 7000);
    let rem = clamped % 50;
    let rounded = if rem >= 25 {
        clamped + (50 - rem)
    } else {
        clamped - rem
    };
    rounded.clamp(2800, 7000)
}

pub fn round_arcturus_notif_pct(pct: i32) -> i32 {
    let clamped = pct.clamp(20, 120);
    let rem = clamped % 5;
    let rounded = if rem >= 3 {
        clamped + (5 - rem)
    } else {
        clamped - rem
    };
    rounded.clamp(20, 120)
}

pub fn normalize_arcturus_wb_mode(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "tamed" => "tamed",
        "manual" => "manual",
        _ => "auto",
    }
}

pub fn read_arcturus_tweaks_config() -> ArcturusTweaksConfig {
    let mut cfg = ArcturusTweaksConfig::default();
    let Ok(text) = fs::read_to_string(arcturus_config_path()) else {
        return cfg;
    };
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("wb_enabled=") {
            cfg.wb_enabled = v.trim() != "0";
        } else if let Some(v) = line.strip_prefix("led_preview_enabled=") {
            cfg.led_preview_enabled = v.trim() != "0";
        } else if let Some(v) = line.strip_prefix("wb_mode=") {
            cfg.wb_mode = normalize_arcturus_wb_mode(v).to_string();
        } else if let Some(v) = line.strip_prefix("wb_kelvin=") {
            if let Ok(parsed) = v.trim().parse::<i32>() {
                cfg.wb_kelvin = round_arcturus_kelvin(parsed);
            }
        } else if let Some(v) = line.strip_prefix("wb_tamed_min=") {
            if let Ok(parsed) = v.trim().parse::<i32>() {
                cfg.wb_tamed_min = parsed.clamp(2800, 6800);
            }
        } else if let Some(v) = line.strip_prefix("wb_tamed_max=") {
            if let Ok(parsed) = v.trim().parse::<i32>() {
                cfg.wb_tamed_max = parsed.clamp(3000, 7000);
            }
        } else if let Some(v) = line.strip_prefix("notif_size_enabled=") {
            cfg.notif_size_enabled = v.trim() != "0";
        } else if let Some(v) = line.strip_prefix("notif_size_pct=") {
            if let Ok(parsed) = v.trim().parse::<i32>() {
                cfg.notif_size_pct = round_arcturus_notif_pct(parsed);
            }
        }
    }
    if cfg.wb_tamed_max < cfg.wb_tamed_min + 200 {
        cfg.wb_tamed_min = 3500;
        cfg.wb_tamed_max = 5500;
    }
    cfg
}

pub fn write_arcturus_tweaks_config(cfg: &ArcturusTweaksConfig) -> Result<(), String> {
    let mode = normalize_arcturus_wb_mode(&cfg.wb_mode);
    let kelvin = round_arcturus_kelvin(cfg.wb_kelvin);
    let notif_pct = round_arcturus_notif_pct(cfg.notif_size_pct);
    let (tmin, tmax) = if cfg.wb_tamed_max >= cfg.wb_tamed_min + 200 {
        (
            cfg.wb_tamed_min.clamp(2800, 6800),
            cfg.wb_tamed_max.clamp(3000, 7000),
        )
    } else {
        (3500, 5500)
    };
    let body = format!(
        "wb_enabled={}\nled_preview_enabled={}\nwb_mode={}\nwb_kelvin={}\nwb_tamed_min={}\nwb_tamed_max={}\nnotif_size_enabled={}\nnotif_size_pct={}\n",
        if cfg.wb_enabled { 1 } else { 0 },
        if cfg.led_preview_enabled { 1 } else { 0 },
        mode,
        kelvin,
        tmin,
        tmax,
        if cfg.notif_size_enabled { 1 } else { 0 },
        notif_pct
    );
    write_atomic_file(&arcturus_config_path(), ".arcturus-tweaks.conf.tmp", &body)
        .map_err(|e| format!("Failed to save Arcturus Tweaks config: {e}"))?;
    Ok(())
}

fn read_arcturus_live_cct_k() -> Option<i32> {
    let runtime = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".to_string());
    let path = PathBuf::from(runtime).join("cornice-arcturus-wb");
    let text = fs::read_to_string(&path).ok()?;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("live_k=") {
            if let Ok(parsed) = v.trim().parse::<i32>() {
                if (1500..=12000).contains(&parsed) {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

pub fn set_arcturus_tweaks_enabled(enable: bool, restart_service: bool) -> Result<(), String> {
    let cc_dropin = arcturus_cc_dropin_path();
    let ui_so = arcturus_ui_so_path();

    if enable {
        if !ui_so.is_file() {
            return Err(format!(
                "Arcturus Tweaks library is not installed at {}",
                ui_so.display()
            ));
        }
        if !arcturus_config_path().is_file() {
            let _ = write_arcturus_tweaks_config(&ArcturusTweaksConfig::default());
        }
    }

    // Strip any stale legacy XRService preload entry left over from earlier dev builds.
    if fs::read_to_string(steamvr_dropin_path())
        .map(|s| s.contains("libcornice_arcturus_xr.so"))
        .unwrap_or(false)
    {
        let _ = sync_steamvr_ld_preload(
            rechargeables_is_enabled(),
            fresh_paint_is_enabled(),
            false,
            false,
        );
    }

    if !enable {
        if cc_dropin.exists() {
            fs::remove_file(&cc_dropin)
                .map_err(|e| format!("Failed to remove Arcturus Camera Control drop-in: {e}"))?;
        }
        let _ = systemctl_user(&["daemon-reload"]);
        if restart_service {
            let _ = systemctl_user(&["try-restart", "arcturus-camera-control.service"]);
        }
        return Ok(());
    }

    let prev = fs::read_to_string(&cc_dropin).ok();
    if cc_dropin.exists() {
        let _ = fs::remove_file(&cc_dropin);
        let _ = systemctl_user(&["daemon-reload"]);
    }

    let existing = systemctl_user(&[
        "show",
        "-p",
        "Environment",
        "--value",
        "arcturus-camera-control.service",
    ])
    .ok()
    .map(|o| parse_ld_preload_from_systemd_env(String::from_utf8_lossy(&o.stdout).trim()))
    .unwrap_or_default();

    let ui_str = ui_so.to_string_lossy();
    let mut parts: Vec<String> = existing
        .split([':', ' ', '\t'])
        .filter(|item| {
            !item.is_empty()
                && *item != ui_str.as_ref()
                && !item.ends_with("/libcornice_arcturus_ui.so")
        })
        .map(str::to_owned)
        .collect();
    parts.push(ui_str.into_owned());
    let escaped = escape_systemd_env_value(&parts.join(":"));
    let content = format!("[Service]\nEnvironment=\"LD_PRELOAD={escaped}\"\n");

    if let Err(e) = write_atomic_file(&cc_dropin, ".zz-cornice-arcturus.tmp", &content) {
        if let Some(old) = prev {
            let _ = write_atomic_file(&cc_dropin, ".zz-cornice-arcturus.tmp", &old);
        }
        let _ = systemctl_user(&["daemon-reload"]);
        return Err(format!(
            "Failed to install Arcturus Camera Control drop-in: {e}"
        ));
    }

    let reload = systemctl_user(&["daemon-reload"])
        .map_err(|e| format!("systemctl --user daemon-reload failed: {e}"))?;
    if !reload.status.success() {
        return Err("systemctl --user daemon-reload returned an error".into());
    }
    if restart_service {
        let _ = systemctl_user(&["try-restart", "arcturus-camera-control.service"]);
    }
    Ok(())
}

pub fn read_arcturus_tweaks_status() -> ArcturusTweaksStatus {
    let installed = arcturus_ui_so_path().is_file();
    let app_installed = arcturus_app_installed();
    let enabled = arcturus_cc_dropin_path().is_file();
    let loaded_in_cc = find_process_pid_by_exe_basename("CameraControl")
        .or_else(|| find_process_pid_by_exe_basename("CameraSwitch"))
        .map(|pid| process_maps_contains(pid, "libcornice_arcturus_ui.so"))
        .unwrap_or(false);
    let cfg = read_arcturus_tweaks_config();
    let live_cct_k = if enabled && loaded_in_cc {
        read_arcturus_live_cct_k()
    } else {
        None
    };
    let versions = merged_installed_versions();
    let version = versions
        .get("arcturus-tweaks")
        .map(|e| e.version.clone())
        .unwrap_or_default();

    ArcturusTweaksStatus {
        installed,
        app_installed,
        enabled,
        loaded_in_cc,
        wb_enabled: cfg.wb_enabled,
        led_preview_enabled: cfg.led_preview_enabled,
        wb_mode: cfg.wb_mode,
        wb_kelvin: cfg.wb_kelvin,
        wb_tamed_min: cfg.wb_tamed_min,
        wb_tamed_max: cfg.wb_tamed_max,
        notif_size_enabled: cfg.notif_size_enabled,
        notif_size_pct: cfg.notif_size_pct,
        live_cct_k,
        version,
    }
}

/* ---- PassTrue (Frame Vulkan implicit layer) ---- */

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn render_passtrue_manifest(so_path: &Path) -> String {
    let escaped = so_path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(
        "{{\n\
         \x20   \"file_format_version\": \"1.0.0\",\n\
         \x20   \"layer\": {{\n\
         \x20       \"name\": \"VK_LAYER_FRAME_passtrue\",\n\
         \x20       \"type\": \"GLOBAL\",\n\
         \x20       \"library_path\": \"{escaped}\",\n\
         \x20       \"api_version\": \"1.3.207\",\n\
         \x20       \"implementation_version\": \"1\",\n\
         \x20       \"description\": \"Cornice PassTrue: True-color out-of-gamut YUV passthrough decoder for Steam Frame vrcompositor\",\n\
         \x20       \"functions\": {{\n\
         \x20           \"vkGetInstanceProcAddr\": \"passtrue_GetInstanceProcAddr\",\n\
         \x20           \"vkGetDeviceProcAddr\": \"passtrue_GetDeviceProcAddr\"\n\
         \x20       }},\n\
         \x20       \"disable_environment\": {{\n\
         \x20           \"DISABLE_VK_LAYER_FRAME_PASSTRUE\": \"1\"\n\
         \x20       }}\n\
         \x20   }}\n\
         }}\n"
    )
}

pub fn set_passtrue_enabled(enable: bool) -> Result<(), String> {
    let manifest = passtrue_manifest_path();
    let so = passtrue_so_path();

    if manifest.exists() {
        let existing = fs::read_to_string(&manifest).unwrap_or_default();
        if !existing.contains("VK_LAYER_FRAME_passtrue") {
            return Err(format!(
                "Refusing to modify unrelated Vulkan layer manifest at {}",
                manifest.display()
            ));
        }
    }

    if !enable {
        if manifest.exists() {
            fs::remove_file(&manifest)
                .map_err(|e| format!("Failed to remove PassTrue manifest: {e}"))?;
        }
        return Ok(());
    }

    let so_bytes = fs::read(&so).map_err(|_| {
        format!(
            "PassTrue Vulkan layer binary is not installed at {}",
            so.display()
        )
    })?;
    if !contains_bytes(&so_bytes, b"frame-passtrue-vk-layer:") {
        return Err("PassTrue binary failed ownership marker verification.".into());
    }

    let rendered = render_passtrue_manifest(&so);
    write_atomic_file(&manifest, ".VkLayer_frame_passtrue.tmp", &rendered)
        .map_err(|e| format!("Failed to write PassTrue manifest: {e}"))?;
    Ok(())
}

pub fn read_passtrue_status() -> PasstrueStatus {
    let installed = passtrue_so_path().is_file();
    let enabled = passtrue_manifest_path().is_file();
    let vrc_pid = find_process_pid_by_comm("vrcompositor");
    let loaded_in_vrcompositor = vrc_pid
        .map(|pid| process_maps_contains(pid, "libVkLayer_frame_passtrue.so"))
        .unwrap_or(false);

    let mut distort_patched = 0u64;
    let mut fsharp_patched = 0u64;
    let mut fallback_count = 0u64;
    let mut pc_status = "idle".to_string();
    let mut last_note = String::new();

    if let Some(pid) = vrc_pid {
        let rt_dir = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| {
            #[cfg(unix)]
            {
                let uid = Command::new("id")
                    .arg("-u")
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_else(|| "1000".to_string());
                format!("/run/user/{uid}")
            }
            #[cfg(not(unix))]
            {
                "/tmp".to_string()
            }
        });
        let state_path = PathBuf::from(rt_dir).join("frame-passtrue/state");
        if let Ok(text) = fs::read_to_string(&state_path) {
            let mut file_pid: Option<u32> = None;
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    match k.trim() {
                        "pid" => file_pid = v.trim().parse().ok(),
                        "distort_ck_patched" => distort_patched = v.trim().parse().unwrap_or(0),
                        "fsharp_ck_patched" => fsharp_patched = v.trim().parse().unwrap_or(0),
                        "fallback_count" => fallback_count = v.trim().parse().unwrap_or(0),
                        "pc_status" => {
                            let s = v.trim();
                            if matches!(s, "idle" | "active" | "missing") {
                                pc_status = s.to_string();
                            }
                        }
                        "last_note" => last_note = v.trim().to_string(),
                        _ => {}
                    }
                }
            }
            if file_pid != Some(pid) {
                distort_patched = 0;
                fsharp_patched = 0;
                fallback_count = 0;
                pc_status = "idle".to_string();
                last_note.clear();
            }
        }
    }
    if !enabled || !loaded_in_vrcompositor {
        pc_status = "idle".to_string();
    }

    let versions = merged_installed_versions();
    let version = versions
        .get("passtrue")
        .map(|e| e.version.clone())
        .unwrap_or_default();

    PasstrueStatus {
        installed,
        enabled,
        loaded_in_vrcompositor,
        distort_patched,
        fsharp_patched,
        fallback_count,
        pc_status,
        dismissed_pc_hosts: read_passtrue_dismissed_hosts(),
        last_note,
        version,
        pc_companion_version: installed_passtrue_pc_version(),
    }
}

/* ---- I Have a Cheap DAC (ultrasonic 21 kHz -48 dBFS PipeWire keep-alive) ---- */

pub fn generate_ultrasonic_tone(dst: &Path) -> Result<(), String> {
    let rate = 48_000usize;
    let freq = 21_000.0f64;
    let amp = (32_767.0f64 * 10.0f64.powf(-48.0 / 20.0)).round(); // 130
    let frames = rate * 10; // 10 seconds, 210,000 exact integer cycles
    let mut buf = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let phase = 2.0 * std::f64::consts::PI * freq * (i as f64) / (rate as f64);
        let sample = (amp * phase.sin()).round().clamp(-32768.0, 32767.0) as i16;
        let le = sample.to_le_bytes();
        buf.extend_from_slice(&le);
        buf.extend_from_slice(&le);
    }
    write_atomic_bytes(dst, ".tone_21khz.tmp", &buf)
        .map_err(|e| format!("Failed to write ultrasonic tone PCM: {e}"))?;
    Ok(())
}

fn ensure_cheapdac_unit() -> Result<(), String> {
    let script = cheapdac_script_path();
    let escaped_exec = script
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    let unit = format!(
        "[Unit]\n\
         Description=Cornice I Have a Cheap DAC ultrasonic USB audio keep-alive\n\
         After=pipewire.service wireplumber.service\n\
         Wants=wireplumber.service\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart=\"{escaped_exec}\"\n\
         Restart=on-failure\n\
         RestartSec=3\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    );
    write_atomic_file(&cheapdac_unit_path(), ".cornice-cheapdac.tmp", &unit)
        .map_err(|e| format!("Failed to write Cheap DAC unit: {e}"))?;
    Ok(())
}

pub fn set_cheapdac_enabled(enable: bool) -> Result<(), String> {
    if !enable {
        let _ = systemctl_user(&["disable", "--now", "cornice-cheapdac.service"]);
        return Ok(());
    }

    if !cheapdac_script_path().is_file() {
        return Err(format!(
            "I Have a Cheap DAC script is not installed at {}",
            cheapdac_script_path().display()
        ));
    }

    let tone = cheapdac_tone_path();
    let tone_ok = fs::metadata(&tone)
        .map(|m| m.is_file() && m.len() == CHEAPDAC_TONE_SIZE)
        .unwrap_or(false);
    if !tone_ok {
        generate_ultrasonic_tone(&tone)?;
    }

    ensure_cheapdac_unit()?;
    let _ = systemctl_user(&["daemon-reload"]);
    let out = systemctl_user(&["enable", "--now", "cornice-cheapdac.service"])
        .map_err(|e| format!("Failed to enable cornice-cheapdac.service: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "Failed to start cornice-cheapdac.service".into()
        } else {
            err
        });
    }
    Ok(())
}

fn detect_usb_pipewire_sink() -> Option<String> {
    let out = Command::new("pactl")
        .args(["list", "sinks", "short"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let mut cols = line.split_whitespace();
        let _idx = cols.next();
        if let Some(name) = cols.next() {
            if name.starts_with("alsa_loopback_device.alsa_output.usb-")
                || name.to_ascii_lowercase().contains("usb")
            {
                return Some(name.to_string());
            }
        }
    }
    None
}

pub fn read_cheapdac_status() -> CheapDacStatus {
    let installed = cheapdac_script_path().is_file();
    let enabled = systemctl_user(&["is-enabled", "cornice-cheapdac.service"])
        .map(|o| o.status.success())
        .unwrap_or(false);
    let active = systemctl_user(&["is-active", "cornice-cheapdac.service"])
        .map(|o| o.status.success())
        .unwrap_or(false);
    let tone_ready = fs::metadata(cheapdac_tone_path())
        .map(|m| m.is_file() && m.len() == CHEAPDAC_TONE_SIZE)
        .unwrap_or(false);
    let usb_sink = if active || enabled {
        detect_usb_pipewire_sink()
    } else {
        None
    };
    let versions = merged_installed_versions();
    let version = versions
        .get("cheapdac")
        .map(|e| e.version.clone())
        .unwrap_or_default();

    CheapDacStatus {
        installed,
        enabled,
        active,
        tone_ready,
        usb_sink,
        version,
    }
}

/* ---- Health-check-guarded SteamVR restart ---- */

pub fn wait_for_steamvr_health_window() {
    let runtime = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".to_string());
    let tracker = PathBuf::from(runtime).join("steamvr-short-session-tracker");
    if let Ok(meta) = fs::metadata(&tracker) {
        if let Ok(modified) = meta.modified() {
            let now = SystemTime::now();
            if let (Ok(now_s), Ok(mod_s)) = (
                now.duration_since(UNIX_EPOCH),
                modified.duration_since(UNIX_EPOCH),
            ) {
                if now_s >= mod_s {
                    let age = now_s.as_secs() - mod_s.as_secs();
                    if age < 11 {
                        thread::sleep(Duration::from_secs(11 - age));
                    }
                }
            }
        }
    }
}

pub fn steamvr_is_active() -> bool {
    systemctl_user(&["is-active", "steamvr.service"])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn restart_steamvr() -> Result<(), String> {
    if !steamvr_is_active() {
        return Ok(());
    }
    wait_for_steamvr_health_window();
    let out = systemctl_user(&["restart", "steamvr.service"])
        .map_err(|e| format!("Could not restart steamvr.service: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "steamvr.service restart failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ld_preload_from_systemd_env() {
        let raw = r#"FOO=bar "LD_PRELOAD=/usr/lib/foo.so:/home/steamos/.local/share/cornice/modules/rechargeables/libframe_rechargeables.so" BAZ=1"#;
        assert_eq!(
            parse_ld_preload_from_systemd_env(raw),
            "/usr/lib/foo.so:/home/steamos/.local/share/cornice/modules/rechargeables/libframe_rechargeables.so"
        );
    }

    #[test]
    fn test_compose_steamvr_ld_preload_coexistence() {
        let rech =
            "/home/steamos/.local/share/cornice/modules/rechargeables/libframe_rechargeables.so";
        let fp = "/home/steamos/.local/share/cornice/modules/fresh-paint/libcornice_fresh_paint.so";
        let ext = "/usr/lib/libexternal.so";
        assert_eq!(
            compose_steamvr_ld_preload(ext, Some(rech), Some(fp)),
            format!("{ext}:{rech}:{fp}")
        );
        assert_eq!(
            compose_steamvr_ld_preload(&format!("{ext}:{rech}:{fp}"), Some(rech), None),
            format!("{ext}:{rech}")
        );
        assert_eq!(
            compose_steamvr_ld_preload(&format!("{ext}:{rech}:{fp}"), None, Some(fp)),
            format!("{ext}:{fp}")
        );
        assert_eq!(
            compose_steamvr_ld_preload(&format!("{ext}:{rech}:{fp}"), None, None),
            ext
        );
    }

    #[test]
    fn test_generate_ultrasonic_tone_exact_size() {
        let dir = env::temp_dir().join(format!("cornice-tone-test-{}", std::process::id()));
        let path = dir.join("tone.raw");
        generate_ultrasonic_tone(&path).expect("gen tone");
        let meta = fs::metadata(&path).expect("meta");
        assert_eq!(meta.len(), CHEAPDAC_TONE_SIZE);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_arcturus_wb_helpers() {
        assert_eq!(round_arcturus_kelvin(1000), 2800);
        assert_eq!(round_arcturus_kelvin(9999), 7000);
        assert_eq!(round_arcturus_kelvin(4487), 4500);
        assert_eq!(round_arcturus_kelvin(4524), 4500);
        assert_eq!(round_arcturus_kelvin(4525), 4550);
        assert_eq!(round_arcturus_notif_pct(5), 20);
        assert_eq!(round_arcturus_notif_pct(200), 120);
        assert_eq!(round_arcturus_notif_pct(52), 50);
        assert_eq!(round_arcturus_notif_pct(53), 55);
        assert_eq!(normalize_arcturus_wb_mode("TAMED"), "tamed");
        assert_eq!(normalize_arcturus_wb_mode("manual"), "manual");
        assert_eq!(normalize_arcturus_wb_mode("invalid"), "auto");
    }

    #[test]
    fn test_vrsettings_prefer_gamepad_mode_surgical_edit() {
        let sample = "{\n   \"GpuSpeed\" : {\n      \"gpuSpeedRenderTargetScale\" : 0.63999998569488525\n   },\n   \"XRStationaryReferenceCache\" : {\n      \"driverCVStationarySpace\" : \"{\\n   \\\"dashboard\\\" : { \\\"preferGamepadMode\\\" : true }\\n}\"\n   },\n   \"dashboard\" : {\n      \"lastAccessedExternalOverlayKey\" : \"gamescope.gamescope-0.window.55\"\n   },\n   \"steamvr\" : {\n      \"preferredRefreshRate\" : 90.000007629394531\n   }\n}\n";

        // Stock file has no dashboard.preferGamepadMode override
        assert_eq!(parse_vrsettings_prefer_gamepad_mode(sample), None);

        // Enable Laser First -> adds preferGamepadMode: false without altering floats or escaped strings
        let enabled = edit_vrsettings_prefer_gamepad_mode(sample, Some(false))
            .expect("edit ok")
            .expect("changed");
        assert_eq!(parse_vrsettings_prefer_gamepad_mode(&enabled), Some(false));
        assert!(enabled.contains("0.63999998569488525"));
        assert!(enabled.contains("90.000007629394531"));
        assert!(enabled.contains(r#"\"dashboard\" : { \"preferGamepadMode\" : true }"#));

        // Re-applying same value is a no-op
        assert_eq!(
            edit_vrsettings_prefer_gamepad_mode(&enabled, Some(false)).expect("noop ok"),
            None
        );

        // Removing reverts byte-for-byte back to original sample
        let reverted = edit_vrsettings_prefer_gamepad_mode(&enabled, None)
            .expect("revert ok")
            .expect("changed");
        assert_eq!(reverted, sample);

        // Empty file creates a minimal valid JSON object
        let created = edit_vrsettings_prefer_gamepad_mode("", Some(false))
            .expect("create ok")
            .expect("changed");
        assert_eq!(parse_vrsettings_prefer_gamepad_mode(&created), Some(false));

        // Removing sole key in dashboard leaves valid empty object
        let emptied = edit_vrsettings_prefer_gamepad_mode(&created, None)
            .expect("empty ok")
            .expect("changed");
        assert_eq!(parse_vrsettings_prefer_gamepad_mode(&emptied), None);
        assert!(JsonParser::parse(&emptied).is_some());

        // Missing dashboard section inserts one cleanly
        let no_dash = "{\n   \"steamvr\" : {\n      \"sharpening\" : true\n   }\n}\n";
        let added_dash = edit_vrsettings_prefer_gamepad_mode(no_dash, Some(false))
            .expect("add dash ok")
            .expect("changed");
        assert_eq!(
            parse_vrsettings_prefer_gamepad_mode(&added_dash),
            Some(false)
        );
        assert_eq!(
            JsonParser::parse(&added_dash)
                .unwrap()
                .get("steamvr")
                .unwrap()
                .get("sharpening")
                .unwrap()
                .as_bool(),
            Some(true)
        );

        // Removing first key when dashboard has two keys keeps the second cleanly
        let first_key = "{\n   \"dashboard\" : {\n      \"preferGamepadMode\" : false,\n      \"lastAccessedExternalOverlayKey\" : \"foo\"\n   }\n}\n";
        let kept_second = edit_vrsettings_prefer_gamepad_mode(first_key, None)
            .expect("remove first ok")
            .expect("changed");
        assert_eq!(parse_vrsettings_prefer_gamepad_mode(&kept_second), None);
        assert_eq!(
            JsonParser::parse(&kept_second)
                .unwrap()
                .get("dashboard")
                .unwrap()
                .get("lastAccessedExternalOverlayKey")
                .unwrap()
                .as_str(),
            Some("foo")
        );

        // UTF-8 BOM is preserved and handled cleanly
        let bom_input =
            "\u{FEFF}{\n   \"dashboard\" : {\n      \"preferGamepadMode\" : true\n   }\n}\n";
        assert_eq!(parse_vrsettings_prefer_gamepad_mode(bom_input), Some(true));
        let bom_edited = edit_vrsettings_prefer_gamepad_mode(bom_input, Some(false))
            .expect("bom edit ok")
            .expect("changed");
        assert!(bom_edited.starts_with('\u{FEFF}'));
        assert_eq!(
            parse_vrsettings_prefer_gamepad_mode(&bom_edited),
            Some(false)
        );

        // Duplicate preferGamepadMode keys use last-key-wins on read and deduplicate on write/remove
        let dup = "{\n   \"dashboard\" : {\n      \"preferGamepadMode\" : false,\n      \"preferGamepadMode\" : true\n   }\n}\n";
        assert_eq!(parse_vrsettings_prefer_gamepad_mode(dup), Some(true));
        let dup_fixed = edit_vrsettings_prefer_gamepad_mode(dup, Some(false))
            .expect("dup edit ok")
            .expect("changed");
        assert_eq!(
            parse_vrsettings_prefer_gamepad_mode(&dup_fixed),
            Some(false)
        );
        assert_eq!(dup_fixed.matches("preferGamepadMode").count(), 1);
        let dup_removed = edit_vrsettings_prefer_gamepad_mode(dup, None)
            .expect("dup remove ok")
            .expect("changed");
        assert_eq!(parse_vrsettings_prefer_gamepad_mode(&dup_removed), None);
        assert_eq!(dup_removed.matches("preferGamepadMode").count(), 0);

        // Non-object dashboard does not block disable (None), but still rejects enable (Some)
        let null_dash = "{\n   \"dashboard\" : null\n}\n";
        assert_eq!(
            edit_vrsettings_prefer_gamepad_mode(null_dash, None).expect("disable ok"),
            None
        );
        assert!(edit_vrsettings_prefer_gamepad_mode(null_dash, Some(false)).is_err());
    }
}
