//! Root-privileged system helper (`cornice daemon`) managing Single-Link Operation,
//! Fix DAC Sleep, and Ed25519-verified root component updates over `/run/cornice/control.sock`.

#[cfg(any(unix, test))]
fn has_zero_reorder_timeout(config: &str) -> bool {
    config.lines().any(|line| {
        let mut words = line.split('#').next().unwrap_or("").split_whitespace();
        words.next() == Some("options")
            && words.next() == Some("ath12k")
            && words.any(|w| w == "rx_reorder_timeout=0,0,0,0")
    })
}

#[test]
fn detects_existing_ath12k_override() {
    assert!(has_zero_reorder_timeout(
        "options ath12k foo=1 rx_reorder_timeout=0,0,0,0 # custom"
    ));
    assert!(!has_zero_reorder_timeout(
        "# options ath12k rx_reorder_timeout=0,0,0,0"
    ));
    assert!(!has_zero_reorder_timeout(
        "options ath12k rx_reorder_timeout=0,0,0,0,1"
    ));
}

#[cfg(unix)]
mod unix_daemon {
    use crate::json::{jstr, obj, Json};
    use crate::state::{
        configured_repo, create_secure_temp_dir, module_artifact_path, read_installed_map,
        sync_embedded_scripts_in, write_atomic_file, write_installed_map, FixDacSleepStatus,
        SloConfig, SloStatus, SYSTEM_INSTALLED_FILE, SYSTEM_LIB_DIR, SYSTEM_OWNER_UID_FILE,
        SYSTEM_PUBKEY_FILE, SYSTEM_SLO_ENV,
    };
    use crate::updater::{
        download_and_verify_artifact, find_sha256sum_line, is_valid_release_tag,
        verify_release_manifest, SemVer,
    };
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::thread;
    use std::time::Duration;

    const SLO_DIR: &str = "/var/lib/cornice/modules/slo";
    const SLO_MODPROBE_PATH: &str = "/etc/modprobe.d/ath12k.conf";
    const SLO_MODPROBE_STATE_DIR: &str = "/var/lib/cornice/modules/slo/ath12k-override";
    const SLO_MODPROBE_USER_OFF: &str =
        "/var/lib/cornice/modules/slo/ath12k-override/user-disabled";
    const SLO_STATE_DIR: &str = "/run/cornice-slo";

    const FIXDAC_SO_PATH: &str = "/var/lib/cornice/modules/fixdacsleep/libtypec_unbind_guard.so";
    const FIXDAC_DROPIN_DIR: &str = "/etc/systemd/system/dsp_service.service.d";
    const FIXDAC_DROPIN_PATH: &str =
        "/etc/systemd/system/dsp_service.service.d/10-cornice-fixdacsleep.conf";
    const TYPEC_SYSFS_DIR: &str =
        "/sys/bus/platform/drivers/qcom,pmic-typec/c400000.spmi:pmic@7:typec@2b00/typec";
    const VBUS_REG_SYSFS_DIR: &str =
        "/sys/bus/platform/devices/c400000.spmi:pmic@7:usb-vbus-regulator@2700/regulator";
    const ATH12K_CONF_CONTENT: &str = "# Cornice Single-Link Operation: override stock SteamOS rx_reorder_timeout=2,2,2,2\noptions ath12k rx_reorder_timeout=0,0,0,0\n";

    fn systemctl(args: &[&str]) -> Result<std::process::Output, String> {
        Command::new("systemctl")
            .args(args)
            .output()
            .map_err(|e| format!("Failed to invoke systemctl: {e}"))
    }

    fn systemctl_ok(args: &[&str]) -> bool {
        systemctl(args).map(|o| o.status.success()).unwrap_or(false)
    }

    /* ---- Single-Link Operation (SLO) ---- */

    fn read_slo_config() -> SloConfig {
        fs::read_to_string(SYSTEM_SLO_ENV)
            .map(|s| SloConfig::parse_env(&s))
            .unwrap_or_default()
    }

    fn read_nft_dropped_probes() -> (bool, u64) {
        let Ok(out) = Command::new("nft")
            .args(["list", "table", "inet", "cornice_slo_mtuprobe"])
            .output()
        else {
            return (false, 0);
        };
        if !out.status.success() {
            return (false, 0);
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut packets = 0u64;
        if let Some(pos) = text.find("counter packets ") {
            let rest = &text[pos + "counter packets ".len()..];
            if let Some(num) = rest.split_whitespace().next() {
                packets = num.parse().unwrap_or(0);
            }
        }
        (true, packets)
    }

    pub fn read_slo_status() -> SloStatus {
        let script = Path::new(SLO_DIR).join("frame-slo.sh");
        let installed = script.is_file();
        let enabled = systemctl_ok(&["is-enabled", "cornice-slo.service"]);
        let active = systemctl_ok(&["is-active", "cornice-slo.service"]);
        let mode = if !active {
            "stopped".to_string()
        } else if Path::new(SLO_STATE_DIR).join("wlanap").exists() {
            "router".to_string()
        } else if Path::new(SLO_STATE_DIR).join("wlan0").exists() {
            "dongle".to_string()
        } else {
            "idle".to_string()
        };
        let rx_reorder_runtime =
            fs::read_to_string("/sys/module/ath12k/parameters/rx_reorder_timeout")
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| "unavailable".to_string());
        let ath12k_override_enabled = fs::read_to_string(SLO_MODPROBE_PATH)
            .map(|s| super::has_zero_reorder_timeout(&s))
            .unwrap_or(false);
        let ath12k_reboot_needed = (ath12k_override_enabled
            && rx_reorder_runtime != "0,0,0,0"
            && rx_reorder_runtime != "unavailable")
            || (!ath12k_override_enabled && rx_reorder_runtime == "0,0,0,0");

        let qos_active = Command::new("nft")
            .args(["list", "table", "inet", "cornice_slo_qos"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        let (mtu_probe_active, mtu_probes_dropped) = read_nft_dropped_probes();

        let installed_map = read_installed_map(Path::new(SYSTEM_INSTALLED_FILE));
        let version = installed_map
            .get("slo")
            .map(|e| e.version.clone())
            .unwrap_or_default();

        SloStatus {
            installed,
            enabled,
            active,
            mode,
            rx_reorder_runtime,
            ath12k_override_enabled,
            ath12k_reboot_needed,
            qos_active,
            mtu_probe_active,
            mtu_probes_dropped,
            config: read_slo_config(),
            version,
        }
    }

    pub fn set_slo_enabled(enable: bool) -> Result<(), String> {
        let script = Path::new(SLO_DIR).join("frame-slo.sh");
        if enable && !script.is_file() {
            return Err("Single-Link Operation scripts are not installed.".into());
        }
        if enable {
            if !Path::new(SYSTEM_SLO_ENV).exists() {
                write_atomic_file(
                    Path::new(SYSTEM_SLO_ENV),
                    ".cornice-slo.tmp",
                    &SloConfig::default().render_env(),
                )
                .map_err(|e| format!("Failed to write {SYSTEM_SLO_ENV}: {e}"))?;
            }
            let _ = systemctl(&["daemon-reload"]);
            let out = systemctl(&["enable", "--now", "cornice-slo.service"])?;
            if !out.status.success() {
                return Err(format!(
                    "Could not start cornice-slo.service: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            let _ = systemctl(&["reenable", "cornice-slo-resume.service"]);
            let _ = set_slo_ath12k_override(true, false);
        } else {
            let _ = systemctl(&["disable", "--now", "cornice-slo-resume.service"]);
            let _ = systemctl(&["disable", "--now", "cornice-slo.service"]);
            if Path::new(SLO_STATE_DIR).join("wifi.lock").exists() && script.is_file() {
                let _ = Command::new("/usr/bin/bash")
                    .arg(&script)
                    .arg("--recover")
                    .status();
            }
            for tbl in ["cornice_slo_qos", "cornice_slo_mtuprobe"] {
                let _ = Command::new("nft")
                    .args(["delete", "table", "inet", tbl])
                    .output();
            }
            let _ = set_slo_ath12k_override(false, false);
        }
        Ok(())
    }

    pub fn set_slo_config(cfg: &SloConfig) -> Result<(), String> {
        write_atomic_file(
            Path::new(SYSTEM_SLO_ENV),
            ".cornice-slo.tmp",
            &cfg.render_env(),
        )
        .map_err(|e| format!("Failed to save SLO config: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(SYSTEM_SLO_ENV, fs::Permissions::from_mode(0o644));
        }
        if systemctl_ok(&["is-active", "cornice-slo.service"]) {
            let out = systemctl(&["restart", "cornice-slo.service"])?;
            if !out.status.success() {
                return Err(format!(
                    "Failed to restart cornice-slo.service: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
        }
        Ok(())
    }

    pub fn set_slo_ath12k_override(
        enable: bool,
        explicit_user_toggle: bool,
    ) -> Result<bool, String> {
        let modprobe = Path::new(SLO_MODPROBE_PATH);
        let state_dir = Path::new(SLO_MODPROBE_STATE_DIR);
        let applied = state_dir.join("applied");
        let prior = state_dir.join("prior");
        let user_off = Path::new(SLO_MODPROBE_USER_OFF);

        if modprobe.is_symlink() {
            return Err(format!(
                "{SLO_MODPROBE_PATH} is a symlink; leaving it untouched."
            ));
        }
        // Never take ownership of an existing, already effective override.
        if !applied.is_file() && modprobe.try_exists().map_err(|e| e.to_string())? {
            let text = fs::read_to_string(modprobe).map_err(|e| e.to_string())?;
            if super::has_zero_reorder_timeout(&text) {
                if !enable {
                    return Err(format!(
                        "{SLO_MODPROBE_PATH} is managed outside Cornice; leaving it untouched."
                    ));
                }
                let runtime =
                    fs::read_to_string("/sys/module/ath12k/parameters/rx_reorder_timeout")
                        .unwrap_or_default();
                return Ok(runtime.trim() != "0,0,0,0");
            }
        }

        if enable {
            let target_bytes = ATH12K_CONF_CONTENT.as_bytes();
            if applied.is_file() {
                let applied_bytes = fs::read(&applied).unwrap_or_default();
                let prior_bytes = fs::read(&prior).ok();
                if let Ok(cur_bytes) = fs::read(modprobe) {
                    if cur_bytes != applied_bytes
                        && prior_bytes.as_deref() != Some(cur_bytes.as_slice())
                        && cur_bytes != target_bytes
                    {
                        return Err(format!(
                        "{SLO_MODPROBE_PATH} was modified outside Cornice; leaving it untouched."
                    ));
                    }
                }
            } else {
                fs::create_dir_all(state_dir)
                    .map_err(|e| format!("Could not create ath12k override state dir: {e}"))?;
                if modprobe.try_exists().map_err(|e| e.to_string())? {
                    let existing = fs::read_to_string(modprobe).map_err(|e| e.to_string())?;
                    write_atomic_file(&prior, ".prior.tmp", &existing)
                        .map_err(|e| format!("Could not back up existing ath12k.conf: {e}"))?;
                }
            }
            let _ = fs::remove_file(user_off);
            write_atomic_file(&applied, ".applied.tmp", ATH12K_CONF_CONTENT)
                .map_err(|e| format!("Could not record ath12k override ownership: {e}"))?;
            write_atomic_file(modprobe, ".cornice-ath12k.tmp", ATH12K_CONF_CONTENT)
                .map_err(|e| format!("Could not write {SLO_MODPROBE_PATH}: {e}"))?;
            let runtime = fs::read_to_string("/sys/module/ath12k/parameters/rx_reorder_timeout")
                .unwrap_or_default();
            Ok(runtime.trim() != "0,0,0,0")
        } else {
            if applied.is_file() {
                let applied_bytes = fs::read(&applied).unwrap_or_default();
                let cur_bytes = fs::read(modprobe).unwrap_or_default();
                if cur_bytes == applied_bytes {
                    if prior.is_file() {
                        let prior_text = fs::read_to_string(&prior).map_err(|e| e.to_string())?;
                        write_atomic_file(modprobe, ".cornice-ath12k.tmp", &prior_text)
                            .map_err(|e| format!("Failed to restore prior ath12k.conf: {e}"))?;
                    } else {
                        fs::remove_file(modprobe).map_err(|e| e.to_string())?
                    }
                    let _ = fs::remove_file(&applied);
                    let _ = fs::remove_file(&prior);
                } else if modprobe.exists() {
                    return Err(format!(
                        "{SLO_MODPROBE_PATH} was modified outside Cornice; refusing to overwrite."
                    ));
                }
            }
            if explicit_user_toggle {
                let _ = fs::create_dir_all(state_dir);
                let _ = write_atomic_file(user_off, ".user-off.tmp", "1\n");
            } else {
                let _ = fs::remove_file(user_off);
                let _ = fs::remove_dir(state_dir);
            }
            let runtime = fs::read_to_string("/sys/module/ath12k/parameters/rx_reorder_timeout")
                .unwrap_or_default();
            Ok(runtime.trim() == "0,0,0,0")
        }
    }

    /* ---- Fix DAC Sleep (`dsp_service` LD_PRELOAD guard) ---- */

    fn dsp_main_pid() -> u64 {
        systemctl(&["show", "-p", "MainPID", "--value", "dsp_service.service"])
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
            .unwrap_or(0)
    }

    #[cfg(unix)]
    fn verify_guard_mapped(pid: u64, guard_path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        if pid == 0 {
            return false;
        }
        let Ok(meta) = fs::metadata(guard_path) else {
            return false;
        };
        let expected_inode = meta.ino().to_string();
        let expected_path = guard_path.to_string_lossy();
        let Ok(maps) = fs::read_to_string(format!("/proc/{pid}/maps")) else {
            return false;
        };
        maps.lines().any(|line| {
            let mut cols = line.split_whitespace();
            let (_addr, _perms, _off, _dev, inode, path) = (
                cols.next(),
                cols.next(),
                cols.next(),
                cols.next(),
                cols.next(),
                cols.next(),
            );
            inode == Some(expected_inode.as_str()) && path == Some(expected_path.as_ref())
        })
    }

    #[cfg(not(unix))]
    fn verify_guard_mapped(_pid: u64, _guard_path: &Path) -> bool {
        false
    }

    pub fn read_fixdacsleep_status() -> FixDacSleepStatus {
        let guard = Path::new(FIXDAC_SO_PATH);
        let installed = guard.is_file();
        let enabled = Path::new(FIXDAC_DROPIN_PATH).is_file();
        let dsp_service_active = systemctl_ok(&["is-active", "dsp_service.service"]);
        let dsp_pid = dsp_main_pid();
        let guard_mapped = dsp_service_active && verify_guard_mapped(dsp_pid, guard);
        let partner_present = Path::new("/sys/class/typec/port0/port0-partner").exists();
        let installed_map = read_installed_map(Path::new(SYSTEM_INSTALLED_FILE));
        let version = installed_map
            .get("fixdacsleep")
            .map(|e| e.version.clone())
            .unwrap_or_default();

        FixDacSleepStatus {
            installed,
            enabled,
            dsp_service_active,
            guard_mapped,
            dsp_pid,
            partner_present,
            version,
        }
    }

    pub fn set_fixdacsleep_enabled(enable: bool) -> Result<(), String> {
        let guard = Path::new(FIXDAC_SO_PATH);
        let dropin = Path::new(FIXDAC_DROPIN_PATH);
        let prev = fs::read_to_string(dropin).ok();

        if !enable {
            if !dropin.exists() {
                return Ok(());
            }
            fs::remove_file(dropin)
                .map_err(|e| format!("Failed to remove Fix DAC Sleep drop-in: {e}"))?;
            let _ = systemctl(&["daemon-reload"]);
            if !systemctl_ok(&["restart", "dsp_service.service"])
                || !systemctl_ok(&["is-active", "dsp_service.service"])
            {
                if let Some(old) = prev {
                    let _ = write_atomic_file(dropin, ".10-cornice-fixdacsleep.tmp", &old);
                    let _ = systemctl(&["daemon-reload"]);
                    let _ = systemctl(&["restart", "dsp_service.service"]);
                }
                return Err(
                    "dsp_service failed to restart after disabling Fix DAC Sleep; rolled back."
                        .into(),
                );
            }
            return Ok(());
        }

        if !guard.is_file() {
            return Err("Fix DAC Sleep guard library is not installed.".into());
        }
        let dsp_loaded = systemctl(&["show", "-p", "LoadState", "--value", "dsp_service.service"])
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "loaded")
            .unwrap_or(false);
        if !dsp_loaded
            || !Path::new(TYPEC_SYSFS_DIR).is_dir()
            || !Path::new(VBUS_REG_SYSFS_DIR).is_dir()
        {
            return Err(
                "Expected Steam Frame dsp_service and Qualcomm Type-C hardware were not found."
                    .into(),
            );
        }

        // Refuse clobbering an unrelated LD_PRELOAD on dsp_service
        let env_out = systemctl(&[
            "show",
            "-p",
            "Environment",
            "--value",
            "dsp_service.service",
        ])?;
        let dsp_env = String::from_utf8_lossy(&env_out.stdout);
        if dsp_env.contains("LD_PRELOAD=") && !dsp_env.contains("libtypec_unbind_guard.so") {
            return Err(
                "dsp_service already has a different LD_PRELOAD setting; refusing to overwrite."
                    .into(),
            );
        }

        fs::create_dir_all(FIXDAC_DROPIN_DIR)
            .map_err(|e| format!("Failed to create {FIXDAC_DROPIN_DIR}: {e}"))?;
        let dropin_content = format!("[Service]\nEnvironment=\"LD_PRELOAD={FIXDAC_SO_PATH}\"\n");
        write_atomic_file(dropin, ".10-cornice-fixdacsleep.tmp", &dropin_content)
            .map_err(|e| format!("Failed to install Fix DAC Sleep drop-in: {e}"))?;

        let _ = systemctl(&["daemon-reload"]);
        let _ = systemctl(&["restart", "dsp_service.service"]);

        let mut verified = false;
        for _ in 0..5 {
            let pid = dsp_main_pid();
            if pid > 0
                && systemctl_ok(&["is-active", "dsp_service.service"])
                && verify_guard_mapped(pid, guard)
            {
                verified = true;
                break;
            }
            thread::sleep(Duration::from_secs(1));
        }

        if !verified {
            if let Some(old) = prev {
                let _ = write_atomic_file(dropin, ".10-cornice-fixdacsleep.tmp", &old);
            } else {
                let _ = fs::remove_file(dropin);
            }
            let _ = systemctl(&["daemon-reload"]);
            let _ = systemctl(&["restart", "dsp_service.service"]);
            return Err(
                "dsp_service did not map the Fix DAC Sleep guard; rolled back safely.".into(),
            );
        }
        Ok(())
    }

    /* ---- Root-side Ed25519-verified component updates ---- */

    fn atomic_install_file(src: &Path, dst: &Path, mode: u32) -> Result<(), String> {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
        }
        let bytes = fs::read(src).map_err(|e| format!("Failed to read {}: {e}", src.display()))?;
        let dir = dst.parent().ok_or("missing parent dir")?;
        let suffix = crate::state::random_hex_16()?;
        let tmp = dir.join(format!(".cornice-install.{suffix}"));
        fs::write(&tmp, &bytes).map_err(|e| format!("Failed to stage {}: {e}", dst.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode));
        }
        #[cfg(not(unix))]
        let _ = mode;
        fs::rename(&tmp, dst).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Failed to install {}: {e}", dst.display())
        })?;
        Ok(())
    }

    fn apply_root_update(
        items: &[(String, String, Option<String>)],
    ) -> (Result<Vec<String>, String>, bool) {
        if items.is_empty() {
            return (Ok(Vec::new()), false);
        }
        for (_, tag, _) in items {
            if !is_valid_release_tag(tag) {
                return (Err(format!("Invalid release tag '{tag}'.")), false);
            }
        }
        let pubkey = Path::new(SYSTEM_PUBKEY_FILE);
        if !pubkey.is_file() {
            return (
                Err("No trusted root release public key is installed.".into()),
                false,
            );
        }
        let repo = configured_repo(true);
        let tmp = match create_secure_temp_dir(Path::new("/run/cornice"), "update") {
            Ok(dir) => dir,
            Err(e) => return (Err(e), false),
        };
        let mut core_updated = false;
        let result = (|| -> Result<Vec<String>, String> {
            let mut installed_map = read_installed_map(Path::new(SYSTEM_INSTALLED_FILE));
            let mut updated = Vec::new();

            let mut verified_tags: std::collections::BTreeMap<
                String,
                (crate::updater::ReleaseManifest, String),
            > = std::collections::BTreeMap::new();
            let mut staged = Vec::new();
            for (idx, (comp_id, tag, expected_sha)) in items.iter().enumerate() {
                if !matches!(comp_id.as_str(), "core" | "slo" | "fixdacsleep") {
                    continue;
                }
                if !verified_tags.contains_key(tag) {
                    let tag_dir = tmp.join(format!("tag-{idx}"));
                    fs::create_dir_all(&tag_dir).map_err(|e| e.to_string())?;
                    let verified = verify_release_manifest(&repo, tag, pubkey, &tag_dir)?;
                    verified_tags.insert(tag.clone(), verified);
                }
                let (manifest, sums_text) = &verified_tags[tag];
                let Some(comp) = manifest.components.iter().find(|c| c.id == *comp_id) else {
                    return Err(format!(
                        "Release {tag} does not contain component {comp_id}."
                    ));
                };
                if let Some(exp) = expected_sha {
                    if !exp.is_empty() && !comp.sha256.eq_ignore_ascii_case(exp) {
                        return Err(format!(
                            "SHA-256 mismatch between catalog and release {tag} for {comp_id}."
                        ));
                    }
                }
                let artifact_on_disk = module_artifact_path(comp_id).is_none_or(|p| p.is_file());
                if artifact_on_disk {
                    if let Some(local) = installed_map
                        .get(comp_id)
                        .and_then(|v| SemVer::parse(&v.version))
                    {
                        if Some(local) > SemVer::parse(&comp.version) {
                            return Err(format!("Refusing to downgrade {comp_id}."));
                        }
                    }
                }
                let dl_dir = tmp.join(format!("dl-{idx}"));
                fs::create_dir_all(&dl_dir).map_err(|e| e.to_string())?;
                let artifact_path =
                    download_and_verify_artifact(&repo, tag, &comp.artifact, sums_text, &dl_dir)?;

                let mut extra_scripts = Vec::new();
                if comp_id == "core" {
                    for script_name in ["status.sh", "uninstall.sh"] {
                        if find_sha256sum_line(sums_text, script_name).is_some() {
                            let script_path = download_and_verify_artifact(
                                &repo,
                                tag,
                                script_name,
                                sums_text,
                                &dl_dir,
                            )?;
                            extra_scripts.push((script_name, script_path));
                        }
                    }
                }

                staged.push((comp_id.clone(), comp.clone(), artifact_path, extra_scripts));
            }
            for (comp_id, comp, artifact_path, extra_scripts) in staged {
                match comp_id.as_str() {
                    "core" => {
                        atomic_install_file(
                            &artifact_path,
                            Path::new("/var/lib/cornice/bin/cornice"),
                            0o755,
                        )?;
                        for (script_name, script_path) in &extra_scripts {
                            atomic_install_file(
                                script_path,
                                &PathBuf::from(SYSTEM_LIB_DIR).join(script_name),
                                0o755,
                            )?;
                        }
                        core_updated = true;
                    }
                    "slo" => {
                        let extract = tmp.join("slo-extract");
                        fs::create_dir_all(&extract).map_err(|e| e.to_string())?;
                        let st = Command::new("tar")
                            .args(["-xzf"])
                            .arg(&artifact_path)
                            .arg("-C")
                            .arg(&extract)
                            .status()
                            .map_err(|e| format!("Failed to extract SLO bundle: {e}"))?;
                        if !st.success() {
                            return Err("Failed to extract cornice-slo.tar.gz".into());
                        }
                        atomic_install_file(
                            &extract.join("frame-slo.sh"),
                            &PathBuf::from(SLO_DIR).join("frame-slo.sh"),
                            0o755,
                        )?;
                        atomic_install_file(
                            &extract.join("frame-slo-resume.sh"),
                            &PathBuf::from(SLO_DIR).join("frame-slo-resume.sh"),
                            0o755,
                        )?;
                        if extract.join("cornice-slo.service").is_file() {
                            atomic_install_file(
                                &extract.join("cornice-slo.service"),
                                Path::new("/etc/systemd/system/cornice-slo.service"),
                                0o644,
                            )?;
                        }
                        if extract.join("cornice-slo-resume.service").is_file() {
                            atomic_install_file(
                                &extract.join("cornice-slo-resume.service"),
                                Path::new("/etc/systemd/system/cornice-slo-resume.service"),
                                0o644,
                            )?;
                        }
                        let _ = systemctl(&["daemon-reload"]);
                        if systemctl_ok(&["is-active", "cornice-slo.service"]) {
                            let out = systemctl(&["restart", "cornice-slo.service"])?;
                            if !out.status.success() {
                                return Err("SLO service failed to restart after update.".into());
                            }
                        }
                    }
                    "fixdacsleep" => {
                        let guard = Path::new(FIXDAC_SO_PATH);
                        let backup = tmp.join("prev_guard.so");
                        let had_prev = guard.is_file();
                        if had_prev {
                            let _ = fs::copy(guard, &backup);
                        }
                        atomic_install_file(&artifact_path, guard, 0o755)?;
                        if Path::new(FIXDAC_DROPIN_PATH).is_file() {
                            let _ = systemctl(&["restart", "dsp_service.service"]);
                            let mut ok = false;
                            for _ in 0..5 {
                                let pid = dsp_main_pid();
                                if pid > 0
                                    && systemctl_ok(&["is-active", "dsp_service.service"])
                                    && verify_guard_mapped(pid, guard)
                                {
                                    ok = true;
                                    break;
                                }
                                thread::sleep(Duration::from_secs(1));
                            }
                            if !ok {
                                if had_prev {
                                    let _ = atomic_install_file(&backup, guard, 0o755);
                                    let _ = systemctl(&["restart", "dsp_service.service"]);
                                }
                                return Err(
                                    "Updated Fix DAC Sleep guard failed verification; rolled back."
                                        .into(),
                                );
                            }
                        }
                    }
                    _ => continue,
                }

                installed_map.insert(
                    comp.id.clone(),
                    crate::state::InstalledEntry {
                        version: comp.version.clone(),
                        sha256: comp.sha256.clone(),
                        pc_companion_version: None,
                    },
                );
                fs::create_dir_all(SYSTEM_LIB_DIR).map_err(|e| e.to_string())?;
                write_installed_map(Path::new(SYSTEM_INSTALLED_FILE), &installed_map)
                    .map_err(|e| format!("Failed to update {SYSTEM_INSTALLED_FILE}: {e}"))?;
                updated.push(comp.id.clone());
            }

            Ok(updated)
        })();
        let _ = fs::remove_dir_all(&tmp);
        (result, core_updated)
    }

    /* ---- Daemon request dispatcher & server loop ---- */

    fn handle_request(req: &Json) -> (Json, bool) {
        let op = req.get("op").and_then(Json::as_str).unwrap_or("");
        match op {
            "ping" => (
                obj(vec![
                    ("ok", Json::Bool(true)),
                    ("version", jstr(env!("CARGO_PKG_VERSION"))),
                ]),
                false,
            ),
            "get_status" => (
                obj(vec![
                    ("ok", Json::Bool(true)),
                    ("slo", read_slo_status().to_json()),
                    ("fixdacsleep", read_fixdacsleep_status().to_json()),
                ]),
                false,
            ),
            "set_slo_enabled" => {
                let Some(enabled) = req.get("enabled").and_then(Json::as_bool) else {
                    return (
                        obj(vec![
                            ("ok", Json::Bool(false)),
                            ("error", jstr("missing enabled bool")),
                        ]),
                        false,
                    );
                };
                match set_slo_enabled(enabled) {
                    Ok(()) => (
                        obj(vec![
                            ("ok", Json::Bool(true)),
                            ("slo", read_slo_status().to_json()),
                        ]),
                        false,
                    ),
                    Err(e) => (
                        obj(vec![("ok", Json::Bool(false)), ("error", jstr(e))]),
                        false,
                    ),
                }
            }
            "set_slo_config" => {
                let Some(cfg_json) = req.get("config") else {
                    return (
                        obj(vec![
                            ("ok", Json::Bool(false)),
                            ("error", jstr("missing config object")),
                        ]),
                        false,
                    );
                };
                let cfg = match SloConfig::from_json(cfg_json) {
                    Ok(c) => c,
                    Err(e) => {
                        return (
                            obj(vec![("ok", Json::Bool(false)), ("error", jstr(e))]),
                            false,
                        )
                    }
                };
                match set_slo_config(&cfg) {
                    Ok(()) => (
                        obj(vec![
                            ("ok", Json::Bool(true)),
                            ("slo", read_slo_status().to_json()),
                        ]),
                        false,
                    ),
                    Err(e) => (
                        obj(vec![("ok", Json::Bool(false)), ("error", jstr(e))]),
                        false,
                    ),
                }
            }
            "set_slo_ath12k" => {
                let Some(enabled) = req.get("enabled").and_then(Json::as_bool) else {
                    return (
                        obj(vec![
                            ("ok", Json::Bool(false)),
                            ("error", jstr("missing enabled bool")),
                        ]),
                        false,
                    );
                };
                match set_slo_ath12k_override(enabled, true) {
                    Ok(reboot_needed) => (
                        obj(vec![
                            ("ok", Json::Bool(true)),
                            ("rebootNeeded", Json::Bool(reboot_needed)),
                            ("slo", read_slo_status().to_json()),
                        ]),
                        false,
                    ),
                    Err(e) => (
                        obj(vec![("ok", Json::Bool(false)), ("error", jstr(e))]),
                        false,
                    ),
                }
            }
            "set_fixdacsleep_enabled" => {
                let Some(enabled) = req.get("enabled").and_then(Json::as_bool) else {
                    return (
                        obj(vec![
                            ("ok", Json::Bool(false)),
                            ("error", jstr("missing enabled bool")),
                        ]),
                        false,
                    );
                };
                match set_fixdacsleep_enabled(enabled) {
                    Ok(()) => (
                        obj(vec![
                            ("ok", Json::Bool(true)),
                            ("fixdacsleep", read_fixdacsleep_status().to_json()),
                        ]),
                        false,
                    ),
                    Err(e) => (
                        obj(vec![("ok", Json::Bool(false)), ("error", jstr(e))]),
                        false,
                    ),
                }
            }
            "apply_root_update" => {
                let items: Vec<(String, String, Option<String>)> =
                    if let Some(arr) = req.get("items").and_then(Json::as_arr) {
                        let mut parsed = Vec::with_capacity(arr.len());
                        for entry in arr {
                            let Some(id) = entry.get("id").and_then(Json::as_str) else {
                                continue;
                            };
                            let Some(tag) = entry.get("tag").and_then(Json::as_str) else {
                                continue;
                            };
                            let sha = entry
                                .get("sha256")
                                .and_then(Json::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned);
                            parsed.push((id.to_string(), tag.to_string(), sha));
                        }
                        parsed
                    } else {
                        let Some(tag) = req.get("tag").and_then(Json::as_str) else {
                            return (
                                obj(vec![
                                    ("ok", Json::Bool(false)),
                                    ("error", jstr("missing tag or items")),
                                ]),
                                false,
                            );
                        };
                        req.get("components")
                            .and_then(Json::as_arr)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(Json::as_str)
                                    .map(|id| (id.to_string(), tag.to_string(), None))
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                match apply_root_update(&items) {
                    (Ok(updated), core_updated) => (
                        obj(vec![
                            ("ok", Json::Bool(true)),
                            (
                                "updated",
                                Json::Arr(updated.into_iter().map(jstr).collect()),
                            ),
                            ("coreUpdated", Json::Bool(core_updated)),
                        ]),
                        core_updated,
                    ),
                    (Err(e), core_updated) => (
                        obj(vec![
                            ("ok", Json::Bool(false)),
                            ("error", jstr(e)),
                            ("coreUpdated", Json::Bool(core_updated)),
                        ]),
                        core_updated,
                    ),
                }
            }
            "reboot_system" => {
                let out = systemctl(&["reboot"]);
                match out {
                    Ok(o) if o.status.success() => (obj(vec![("ok", Json::Bool(true))]), false),
                    Ok(o) => (
                        obj(vec![
                            ("ok", Json::Bool(false)),
                            ("error", jstr(String::from_utf8_lossy(&o.stderr).trim())),
                        ]),
                        false,
                    ),
                    Err(e) => (
                        obj(vec![("ok", Json::Bool(false)), ("error", jstr(e))]),
                        false,
                    ),
                }
            }
            _ => (
                obj(vec![
                    ("ok", Json::Bool(false)),
                    ("error", jstr(format!("unknown operation: {op}"))),
                ]),
                false,
            ),
        }
    }

    #[cfg(unix)]
    pub fn run_daemon() -> Result<(), String> {
        use crate::ipc::{
            bind_or_inherit_listener, peer_uid, read_json_line, write_json_line, CONTROL_SOCK_PATH,
        };
        use std::time::Instant;

        let owner_uid: u32 = fs::read_to_string(SYSTEM_OWNER_UID_FILE)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(|| format!("Missing or invalid {SYSTEM_OWNER_UID_FILE}"))?;
        sync_embedded_scripts_in(Path::new(SYSTEM_LIB_DIR));
        if systemctl_ok(&["is-enabled", "cornice-slo.service"])
            && !Path::new(SLO_MODPROBE_PATH).exists()
            && !Path::new(SLO_MODPROBE_USER_OFF).is_file()
        {
            let _ = set_slo_ath12k_override(true, false);
        }

        let sock_path =
            std::env::var("CORNICE_CONTROL_SOCK").unwrap_or_else(|_| CONTROL_SOCK_PATH.to_string());
        let (listener, socket_activated) = bind_or_inherit_listener(Path::new(&sock_path))
            .map_err(|e| format!("Failed to bind {sock_path}: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Failed to set nonblocking on socket: {e}"))?;

        let idle_limit = if socket_activated {
            Duration::from_secs(45)
        } else {
            Duration::from_secs(u64::MAX / 2)
        };
        let mut last_activity = Instant::now();

        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    last_activity = Instant::now();
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

                    let uid = match peer_uid(&stream) {
                        Ok(u) => u,
                        Err(_) => continue,
                    };
                    if uid != 0 && uid != owner_uid {
                        let _ = write_json_line(
                            &mut stream,
                            &obj(vec![
                                ("ok", Json::Bool(false)),
                                ("error", jstr("permission denied (SO_PEERCRED mismatch)")),
                            ]),
                        );
                        continue;
                    }

                    let req = match read_json_line(&stream) {
                        Ok(Some(v)) => v,
                        Ok(None) => continue,
                        Err(e) => {
                            let _ = write_json_line(
                                &mut stream,
                                &obj(vec![
                                    ("ok", Json::Bool(false)),
                                    ("error", jstr(e.to_string())),
                                ]),
                            );
                            continue;
                        }
                    };

                    let (resp, exit_after_reply) = handle_request(&req);
                    let _ = write_json_line(&mut stream, &resp);
                    if exit_after_reply {
                        // Self-update completed: exit cleanly so next socket activation spawns new binary.
                        return Ok(());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if last_activity.elapsed() >= idle_limit {
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(format!("Socket accept error: {e}")),
            }
        }
    }
}

#[cfg(unix)]
pub use unix_daemon::run_daemon;

#[cfg(not(unix))]
pub fn run_daemon() -> Result<(), String> {
    Err("cornice daemon is only supported on Linux.".into())
}
