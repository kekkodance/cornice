//! User-space module management: Rechargeables, PassTrue (Frame), I Have a Cheap DAC,
//! and health-check-guarded SteamVR restart.

use crate::state::{
    installed_passtrue_pc_version, merged_installed_versions, systemd_user_dir, user_config_dir,
    user_share_dir, write_atomic_bytes, write_atomic_file, ArcturusTweaksConfig,
    ArcturusTweaksStatus, CheapDacStatus, FreshPaintStatus, PasstrueStatus, RechargeablesStatus,
};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CHEAPDAC_TONE_SIZE: u64 = 48_000 * 10 * 4; // 10s, 48kHz stereo s16le

pub fn rechargeables_so_path() -> PathBuf {
    user_share_dir().join("modules/rechargeables/libframe_rechargeables.so")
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
}
