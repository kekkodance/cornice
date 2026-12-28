//! User-space module management: Rechargeables, PassTrue (Frame), I Have a Cheap DAC,
//! and health-check-guarded SteamVR restart.

use crate::state::{
    installed_passtrue_pc_version, merged_installed_versions, systemd_user_dir, user_config_dir,
    user_share_dir, write_atomic_bytes, write_atomic_file, CheapDacStatus, PasstrueStatus,
    RechargeablesStatus,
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

pub fn rechargeables_dropin_path() -> PathBuf {
    systemd_user_dir().join("steamvr.service.d/zz-cornice-rechargeables.conf")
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

pub fn set_rechargeables_enabled(enable: bool) -> Result<(), String> {
    let dropin = rechargeables_dropin_path();
    let so = rechargeables_so_path();

    if !enable {
        if dropin.exists() {
            fs::remove_file(&dropin)
                .map_err(|e| format!("Failed to remove Rechargeables drop-in: {e}"))?;
        }
        let _ = systemctl_user(&["daemon-reload"]);
        return Ok(());
    }

    if !so.is_file() {
        return Err(format!(
            "Rechargeables driver is not installed at {}",
            so.display()
        ));
    }

    // Ensure chemistry config exists before enabling.
    if !rechargeables_chemistry_path().exists() {
        let _ = write_chemistry("nimh");
    }

    // Temporarily remove our drop-in so systemd reports other owners' LD_PRELOAD entries.
    let prev = fs::read_to_string(&dropin).ok();
    if dropin.exists() {
        let _ = fs::remove_file(&dropin);
        let _ = systemctl_user(&["daemon-reload"]);
    }

    let env_out = systemctl_user(&["show", "-p", "Environment", "--value", "steamvr.service"])
        .map_err(|e| format!("Could not query steamvr.service environment: {e}"))?;
    let raw_env = String::from_utf8_lossy(&env_out.stdout);
    let existing = parse_ld_preload_from_systemd_env(raw_env.trim());
    let our_so_str = so.to_string_lossy();
    let mut parts: Vec<String> = existing
        .split([':', ' ', '\t'])
        .filter(|item| {
            !item.is_empty()
                && *item != our_so_str.as_ref()
                && !item.ends_with("/libframe_rechargeables.so")
        })
        .map(str::to_owned)
        .collect();
    parts.push(our_so_str.into_owned());
    let joined = parts.join(":");
    let escaped = escape_systemd_env_value(&joined);
    let content = format!("[Service]\nEnvironment=\"LD_PRELOAD={escaped}\"\n");

    if let Err(e) = write_atomic_file(&dropin, ".zz-cornice-rechargeables.tmp", &content) {
        if let Some(old) = prev {
            let _ = write_atomic_file(&dropin, ".zz-cornice-rechargeables.tmp", &old);
        }
        let _ = systemctl_user(&["daemon-reload"]);
        return Err(format!("Failed to install Rechargeables drop-in: {e}"));
    }

    let reload = systemctl_user(&["daemon-reload"])
        .map_err(|e| format!("systemctl --user daemon-reload failed: {e}"))?;
    if !reload.status.success() {
        return Err("systemctl --user daemon-reload returned an error".into());
    }
    Ok(())
}

pub fn read_rechargeables_status() -> RechargeablesStatus {
    let installed = rechargeables_so_path().is_file();
    let enabled = rechargeables_dropin_path().is_file();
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
    fn test_generate_ultrasonic_tone_exact_size() {
        let dir = env::temp_dir().join(format!("cornice-tone-test-{}", std::process::id()));
        let path = dir.join("tone.raw");
        generate_ultrasonic_tone(&path).expect("gen tone");
        let meta = fs::metadata(&path).expect("meta");
        assert_eq!(meta.len(), CHEAPDAC_TONE_SIZE);
        let _ = fs::remove_dir_all(&dir);
    }
}
