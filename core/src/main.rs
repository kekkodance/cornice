//! Cornice: Steam Frame mod manager binary.
//!
//! Subcommands:
//!   cornice [ui]                Run the SteamUI Settings and notification injector daemon (user)
//!   cornice daemon              Run the system helper on /run/cornice/control.sock (root)
//!   cornice update [TAG]        Check for and install signed component updates from the terminal
//!   cornice enable MOD [...]    Enable one or more modules from the terminal
//!   cornice disable MOD [...]   Disable one or more modules from the terminal
//!   cornice status              Show status across all 8 modules
//!   cornice update-worker TAG   Apply a signed per-component delta update under flock (user)
//!   cornice gen-tone PATH       Generate the 10-second 21 kHz -48 dBFS stereo PCM tone file
//!   cornice version             Print installed Cornice version

mod cdp;
mod ipc;
mod json;
mod migration_preview;
mod root_mods;
mod state;
mod updater;
mod user_mods;

use crate::cdp::{
    cdp_send, evaluate, find_shared_js_target, main_world_id, sha1, WebSocket, CDP_HOST,
    WS_POLL_INTERVAL,
};
use crate::ipc::{call_daemon, daemon_socket_exists};
use crate::json::{jopt_str, json_escape_str, jstr, obj, Json, JsonParser};
use crate::state::{
    configured_repo, random_hex_16, ArcturusTweaksConfig, FixDacSleepStatus, SloConfig, SloStatus,
};
use crate::updater::{
    check_for_update, current_update_status, is_valid_release_tag, launch_update,
    read_notified_version, run_update_worker, spawn_update_checker, write_notified_version,
    AvailableUpdate, SharedUpdateState,
};
use crate::user_mods::{
    dismiss_passtrue_pc_host, generate_ultrasonic_tone, normalize_arcturus_wb_mode,
    read_arcturus_tweaks_config, read_arcturus_tweaks_status, read_cheapdac_status, read_chemistry,
    read_fresh_paint_status, read_laser_first_status, read_passtrue_status,
    read_rechargeables_status, restart_steamvr, round_arcturus_kelvin, round_arcturus_notif_pct,
    set_arcturus_tweaks_enabled, set_cheapdac_enabled, set_fresh_paint_enabled,
    set_laser_first_enabled, set_passtrue_enabled, set_rechargeables_enabled,
    sync_laser_first_if_needed, write_arcturus_tweaks_config, write_chemistry,
};
use std::env;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const INJECT_JS_TEMPLATE: &str = include_str!("../ui/inject.js");
const BINDING_ACTION: &str = "__corniceAction";
const BINDING_NOTIF_DISPATCHED: &str = "__corniceNotifDispatched";

fn log(msg: &str) {
    println!("[cornice] {msg}");
    let _ = io::stdout().flush();
}

fn cdp_port() -> u16 {
    env::var("CORNICE_CDP_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8080)
}

fn build_inject_script() -> String {
    let template =
        INJECT_JS_TEMPLATE.replace("/*__PREVIEWS__*/", include_str!("../ui/previews.js"));
    let digest = sha1(template.as_bytes());
    let mut hash_hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut hash_hex, "{b:02x}");
    }
    let script_id = format!("{}-{hash_hex}", env!("CARGO_PKG_VERSION"));
    template.replace("__SCRIPT_ID__", &script_id)
}

struct RootSnapshot {
    available: bool,
    slo: SloStatus,
    fixdacsleep: FixDacSleepStatus,
}

fn query_root_snapshot() -> RootSnapshot {
    if !daemon_socket_exists() {
        return RootSnapshot {
            available: false,
            slo: SloStatus::default(),
            fixdacsleep: FixDacSleepStatus::default(),
        };
    }
    match call_daemon(
        &obj(vec![("op", jstr("get_status"))]),
        Duration::from_secs(4),
    ) {
        Ok(resp) if resp.get("ok").and_then(Json::as_bool) == Some(true) => RootSnapshot {
            available: true,
            slo: resp
                .get("slo")
                .map(SloStatus::from_json)
                .unwrap_or_default(),
            fixdacsleep: resp
                .get("fixdacsleep")
                .map(FixDacSleepStatus::from_json)
                .unwrap_or_default(),
        },
        _ => RootSnapshot {
            available: false,
            slo: SloStatus::default(),
            fixdacsleep: FixDacSleepStatus::default(),
        },
    }
}

#[derive(Debug)]
struct UpdateOffer {
    release: AvailableUpdate,
    token: String,
    used: bool,
    notified: bool,
}

// Keep disruptive service changes across Steam UI reconnects. Only the
// existing, confirmed restart action may apply them to the running system.
struct ServiceChange {
    action: &'static str,
    timeout: u64,
}

const SLO: ServiceChange = ServiceChange {
    action: "set_slo_enabled",
    timeout: 30,
};
const FIX_DAC: ServiceChange = ServiceChange {
    action: "set_fixdacsleep_enabled",
    timeout: 20,
};

impl ServiceChange {
    fn path(&self) -> std::path::PathBuf {
        crate::state::user_state_dir().join(format!("pending-{}", self.action))
    }

    fn pending(&self) -> Option<bool> {
        std::fs::read_to_string(self.path()).ok()?.parse().ok()
    }

    fn clear(&self) -> Result<(), String> {
        match std::fs::remove_file(self.path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn stage(&self, desired: bool, current: bool) -> Result<(), String> {
        if desired == current {
            return self.clear();
        }
        crate::state::write_atomic_file(&self.path(), ".pending-service", &desired.to_string())
            .map_err(|e| e.to_string())
    }

    fn apply(&self) -> Result<(), String> {
        if let Some(enabled) = self.pending() {
            call_daemon_checked(self.action, enabled, self.timeout)?;
            self.clear()?;
        }
        Ok(())
    }
}

struct SteamContext {
    migration: migration_preview::MigrationPreview,
    id: u64,
    first_binding_request: u64,
    injection_request: u64,
    ready: bool,
    refresh: bool,
    last_state_json: String,
    offer: Option<UpdateOffer>,
    pending_steamvr_restart: bool,
    last_error: Option<String>,
}

impl SteamContext {
    fn inject(ws: &mut WebSocket, next_id: &mut u64, id: u64) -> io::Result<Self> {
        let first_binding_request = *next_id;
        for binding in [BINDING_ACTION, BINDING_NOTIF_DISPATCHED] {
            let params = format!(
                "{{\"name\":{},\"executionContextId\":{id}}}",
                json_escape_str(binding)
            );
            cdp_send(ws, next_id, "Runtime.addBinding", Some(&params))?;
        }
        let injection_request = evaluate(ws, next_id, id, &build_inject_script())?;
        Ok(Self {
            id,
            migration: Default::default(),
            first_binding_request,
            injection_request,
            ready: false,
            refresh: true,
            last_state_json: String::new(),
            offer: None,
            pending_steamvr_restart: false,
            last_error: None,
        })
    }

    fn build_state_json(&mut self, update_state: &SharedUpdateState) -> io::Result<(String, bool)> {
        sync_laser_first_if_needed();
        let rech = read_rechargeables_status();
        let lf = read_laser_first_status();
        let pt = read_passtrue_status();
        let cheap = read_cheapdac_status();
        let arcturus = read_arcturus_tweaks_status();
        let fp = read_fresh_paint_status();
        let mut root = query_root_snapshot();
        let pending_slo = SLO.pending();
        let pending_fix = FIX_DAC.pending();
        root.slo.enabled = pending_slo.unwrap_or(root.slo.enabled);
        root.fixdacsleep.enabled = pending_fix.unwrap_or(root.fixdacsleep.enabled);

        // Clear pending SteamVR restart flag once live process maps match enabled states.
        if self.pending_steamvr_restart
            && (rech.enabled == rech.loaded_in_vrserver)
            && (pt.enabled == pt.loaded_in_vrcompositor)
            && (fp.enabled == fp.loaded_in_vrserver)
        {
            self.pending_steamvr_restart = false;
        }
        let steamvr_mismatch = (rech.enabled != rech.loaded_in_vrserver)
            || (pt.enabled != pt.loaded_in_vrcompositor)
            || (fp.enabled != fp.loaded_in_vrserver);
        let pending_slo_needs_reboot = pending_slo.is_some_and(|want| {
            if want {
                root.slo.rx_reorder_runtime != "0,0,0,0"
                    && root.slo.rx_reorder_runtime != "unavailable"
            } else {
                root.slo.ath12k_override_enabled && root.slo.rx_reorder_runtime == "0,0,0,0"
            }
        });
        let pending_reboot = root.slo.ath12k_reboot_needed || pending_slo_needs_reboot;
        let pending_steamvr = self.pending_steamvr_restart
            || steamvr_mismatch
            || pending_fix.is_some()
            || (pending_slo.is_some() && !pending_slo_needs_reboot);

        let mut enabled_modules = std::collections::BTreeSet::new();
        enabled_modules.insert("core".to_string());
        if rech.enabled {
            enabled_modules.insert("rechargeables".to_string());
        }
        if lf.enabled {
            enabled_modules.insert("laser-first".to_string());
        }
        if pt.enabled {
            enabled_modules.insert("passtrue".to_string());
        }
        if cheap.enabled {
            enabled_modules.insert("cheapdac".to_string());
        }
        if arcturus.enabled {
            enabled_modules.insert("arcturus-tweaks".to_string());
        }
        if fp.enabled {
            enabled_modules.insert("fresh-paint".to_string());
        }
        if root.slo.enabled {
            enabled_modules.insert("slo".to_string());
        }
        if root.fixdacsleep.enabled {
            enabled_modules.insert("fixdacsleep".to_string());
        }

        let mut installed_modules = std::collections::BTreeSet::new();
        if rech.installed {
            installed_modules.insert("rechargeables".to_string());
        }
        if lf.installed {
            installed_modules.insert("laser-first".to_string());
        }
        if pt.installed {
            installed_modules.insert("passtrue".to_string());
        }
        if cheap.installed {
            installed_modules.insert("cheapdac".to_string());
        }
        if arcturus.installed {
            installed_modules.insert("arcturus-tweaks".to_string());
        }
        if fp.installed {
            installed_modules.insert("fresh-paint".to_string());
        }
        if root.slo.installed {
            installed_modules.insert("slo".to_string());
        }
        if root.fixdacsleep.installed {
            installed_modules.insert("fixdacsleep".to_string());
        }

        let mut known_modules = crate::state::read_known_modules().unwrap_or_default();
        let enabled_unseen: Vec<&str> = enabled_modules
            .iter()
            .filter(|id| *id != "core" && !known_modules.contains(*id))
            .map(String::as_str)
            .collect();
        if !enabled_unseen.is_empty() {
            let _ = crate::state::mark_modules_known(&enabled_unseen);
            for id in enabled_unseen {
                known_modules.insert(id.to_string());
            }
        }
        let new_modules =
            crate::state::compute_new_modules(&known_modules, &installed_modules, &enabled_modules);

        let status = current_update_status();
        let available = update_state
            .refresh_available(&enabled_modules)
            .filter(|rel| {
                !status
                    .as_ref()
                    .is_some_and(|s| s.tag == rel.tag && s.phase == "complete")
            });

        let offer_changed = self.offer.as_ref().map(|o| &o.release) != available.as_ref();
        let offer_retry = self.offer.as_ref().is_some_and(|o| {
            o.used
                && status
                    .as_ref()
                    .is_some_and(|s| s.tag == o.release.tag && s.phase == "error")
        });
        let mut should_show_toast = false;
        if offer_changed || offer_retry {
            self.offer = available
                .map(|release| -> io::Result<_> {
                    let notified = !release.force_notify
                        && read_notified_version().as_deref() == Some(release.tag.as_str());
                    let token = random_hex_16().map_err(io::Error::other)?;
                    Ok(UpdateOffer {
                        release,
                        token,
                        used: false,
                        notified,
                    })
                })
                .transpose()?;
        }
        if let Some(offer) = &self.offer {
            if !offer.notified && (offer.release.affects_enabled || offer.release.force_notify) {
                should_show_toast = true;
            }
        }

        let last_check = update_state.last_check();
        let update_json = obj(vec![
            (
                "offer",
                match &self.offer {
                    Some(o) => o.release.to_json(&o.token),
                    None => Json::Null,
                },
            ),
            (
                "status",
                match &status {
                    Some(s) => s.to_json(),
                    None => Json::Null,
                },
            ),
            ("checking", Json::Bool(update_state.is_checking())),
            ("checked", Json::Bool(matches!(last_check, Some(Ok(()))))),
            (
                "checkError",
                jopt_str(last_check.and_then(Result::err).as_deref()),
            ),
            ("showToast", Json::Bool(should_show_toast)),
        ]);

        let state = obj(vec![
            ("corniceVersion", jstr(env!("CARGO_PKG_VERSION"))),
            ("repo", jstr(configured_repo(false))),
            ("rootHelperAvailable", Json::Bool(root.available)),
            ("pendingSteamvrRestart", Json::Bool(pending_steamvr)),
            ("migrationPreview", self.migration.snapshot()),
            ("pendingSlo", Json::Bool(pending_slo.is_some())),
            ("pendingFixDac", Json::Bool(pending_fix.is_some())),
            ("pendingReboot", Json::Bool(pending_reboot)),
            ("lastError", jopt_str(self.last_error.as_deref())),
            (
                "newModules",
                Json::Arr(new_modules.iter().map(jstr).collect()),
            ),
            (
                "modules",
                obj(vec![
                    ("rechargeables", rech.to_json()),
                    ("laser-first", lf.to_json()),
                    ("passtrue", pt.to_json()),
                    ("slo", root.slo.to_json()),
                    ("fixdacsleep", root.fixdacsleep.to_json()),
                    ("cheapdac", cheap.to_json()),
                    ("arcturus-tweaks", arcturus.to_json()),
                    ("fresh-paint", fp.to_json()),
                ]),
            ),
            ("update", update_json),
        ]);
        Ok((state.to_json_string(), should_show_toast))
    }

    fn sync(
        &mut self,
        ws: &mut WebSocket,
        next_id: &mut u64,
        update_state: &SharedUpdateState,
    ) -> io::Result<()> {
        let (state_json, _) = self.build_state_json(update_state)?;
        if self.refresh || state_json != self.last_state_json {
            let expr = format!(
                "window.__corniceUpdateState && window.__corniceUpdateState({});",
                state_json
            );
            evaluate(ws, next_id, self.id, &expr)?;
            self.last_state_json = state_json;
            self.refresh = false;
        }
        Ok(())
    }

    fn handle_action(&mut self, payload: &str, update_state: &SharedUpdateState) {
        let Some(req) = JsonParser::parse(payload) else {
            return;
        };
        let Some(action) = req.get("action").and_then(Json::as_str) else {
            return;
        };

        if action == "preview_migration" {
            self.migration
                .launch(req.get("scenario").and_then(Json::as_str).unwrap_or(""));
            self.refresh = true;
            return;
        }
        self.last_error = None;
        let result: Result<(), String> = match action {
            "set_rechargeables_enabled" => {
                let enabled = req.get("enabled").and_then(Json::as_bool).unwrap_or(false);
                let r = set_rechargeables_enabled(enabled);
                if r.is_ok() {
                    self.pending_steamvr_restart = true;
                }
                r
            }
            "set_chemistry" => {
                let chem = req.get("value").and_then(Json::as_str).unwrap_or("nimh");
                write_chemistry(chem).map(|_| ())
            }
            "set_laser-first_enabled" => {
                let enabled = req.get("enabled").and_then(Json::as_bool).unwrap_or(false);
                set_laser_first_enabled(enabled)
            }
            "set_passtrue_enabled" => {
                let enabled = req.get("enabled").and_then(Json::as_bool).unwrap_or(false);
                let r = set_passtrue_enabled(enabled);
                if r.is_ok() {
                    self.pending_steamvr_restart = true;
                }
                r
            }
            "dismiss_passtrue_pc_host" => {
                let host = req.get("host").and_then(Json::as_str).unwrap_or("");
                dismiss_passtrue_pc_host(host)
            }
            "set_cheapdac_enabled" => {
                let enabled = req.get("enabled").and_then(Json::as_bool).unwrap_or(false);
                set_cheapdac_enabled(enabled)
            }
            "set_arcturus-tweaks_enabled" => {
                let enabled = req.get("enabled").and_then(Json::as_bool).unwrap_or(false);
                set_arcturus_tweaks_enabled(enabled, true)
            }
            "set_fresh-paint_enabled" => {
                let enabled = req.get("enabled").and_then(Json::as_bool).unwrap_or(false);
                let r = set_fresh_paint_enabled(enabled);
                if r.is_ok() {
                    self.pending_steamvr_restart = true;
                }
                r
            }
            "set_arcturus_tweaks_config" => {
                let mut cfg: ArcturusTweaksConfig = read_arcturus_tweaks_config();
                if let Some(v) = req.get("wbEnabled").and_then(Json::as_bool) {
                    cfg.wb_enabled = v;
                }
                if let Some(v) = req.get("ledPreviewEnabled").and_then(Json::as_bool) {
                    cfg.led_preview_enabled = v;
                }
                if let Some(v) = req.get("wbMode").and_then(Json::as_str) {
                    cfg.wb_mode = normalize_arcturus_wb_mode(v).to_string();
                }
                if let Some(v) = req.get("wbKelvin").and_then(Json::as_u64) {
                    cfg.wb_kelvin = round_arcturus_kelvin(v.min(12000) as i32);
                } else if let Some(v) = req.get("wbKelvin").and_then(Json::as_str) {
                    if let Ok(parsed) = v.trim().parse::<i32>() {
                        cfg.wb_kelvin = round_arcturus_kelvin(parsed);
                    }
                }
                if let Some(v) = req.get("notifSizeEnabled").and_then(Json::as_bool) {
                    cfg.notif_size_enabled = v;
                }
                if let Some(v) = req.get("notifSizePct").and_then(Json::as_u64) {
                    cfg.notif_size_pct = round_arcturus_notif_pct(v.min(500) as i32);
                } else if let Some(v) = req.get("notifSizePct").and_then(Json::as_str) {
                    if let Ok(parsed) = v.trim().parse::<i32>() {
                        cfg.notif_size_pct = round_arcturus_notif_pct(parsed);
                    }
                }
                write_arcturus_tweaks_config(&cfg)
            }
            "set_slo_enabled" | "set_fixdacsleep_enabled" => {
                let root = query_root_snapshot();
                if !root.available {
                    Err("System helper is unavailable.".into())
                } else if let Some(enabled) = req.get("enabled").and_then(Json::as_bool) {
                    if action == SLO.action {
                        SLO.stage(enabled, root.slo.enabled)
                    } else {
                        FIX_DAC.stage(enabled, root.fixdacsleep.enabled)
                    }
                } else {
                    Err("Missing toggle value.".into())
                }
            }
            "set_slo_config" => {
                let cfg = req
                    .get("config")
                    .ok_or_else(|| "Missing SLO config".to_string())
                    .and_then(SloConfig::from_json);
                cfg.and_then(|c| {
                    call_daemon(
                        &obj(vec![
                            ("op", jstr("set_slo_config")),
                            ("config", c.to_json()),
                        ]),
                        Duration::from_secs(30),
                    )
                    .and_then(|resp| {
                        if resp.get("ok").and_then(Json::as_bool) == Some(true) {
                            Ok(())
                        } else {
                            Err(resp
                                .get("error")
                                .and_then(Json::as_str)
                                .unwrap_or("Failed to update Single-Link Operation config.")
                                .to_string())
                        }
                    })
                })
            }
            "set_slo_ath12k" => {
                let enabled = req.get("enabled").and_then(Json::as_bool).unwrap_or(false);
                call_daemon(
                    &obj(vec![
                        ("op", jstr("set_slo_ath12k")),
                        ("enabled", Json::Bool(enabled)),
                    ]),
                    Duration::from_secs(15),
                )
                .and_then(|resp| {
                    if resp.get("ok").and_then(Json::as_bool) == Some(true) {
                        Ok(())
                    } else {
                        Err(resp
                            .get("error")
                            .and_then(Json::as_str)
                            .unwrap_or("Failed to update ath12k override.")
                            .to_string())
                    }
                })
            }
            "restart_steamvr" => {
                let r = FIX_DAC
                    .apply()
                    .and_then(|_| SLO.apply())
                    .and_then(|_| restart_steamvr());
                if r.is_ok() {
                    self.pending_steamvr_restart = false;
                }
                r
            }
            "reboot_system" => FIX_DAC.apply().and_then(|_| SLO.apply()).and_then(|_| {
                call_daemon(
                    &obj(vec![("op", jstr("reboot_system"))]),
                    Duration::from_secs(10),
                )
                .and_then(|resp| {
                    if resp.get("ok").and_then(Json::as_bool) == Some(true) {
                        Ok(())
                    } else {
                        Err(resp
                            .get("error")
                            .and_then(Json::as_str)
                            .unwrap_or("Could not reboot headset.")
                            .to_string())
                    }
                })
            }),
            "check_updates" => {
                update_state.request_check_now();
                Ok(())
            }
            "apply_update" => {
                let tag = req.get("tag").and_then(Json::as_str).unwrap_or("");
                let token = req.get("token").and_then(Json::as_str).unwrap_or("");
                if let Some(offer) = self
                    .offer
                    .as_mut()
                    .filter(|o| !o.used && o.release.tag == tag && o.token == token)
                {
                    if update_state.available().as_ref() == Some(&offer.release) {
                        offer.used = true;
                        match launch_update(tag) {
                            Ok(()) => Ok(()),
                            Err(e) => {
                                offer.used = false;
                                Err(e)
                            }
                        }
                    } else {
                        Err("This update offer is no longer current.".into())
                    }
                } else {
                    Err("This update offer has expired. Check for updates again.".into())
                }
            }
            "clear_error" => Ok(()),
            "refresh" => Ok(()),
            other => Err(format!("Unsupported action: {other}")),
        };

        if let Err(e) = result {
            log(&format!("Action '{action}' failed: {e}"));
            self.last_error = Some(e);
        }
        self.refresh = true;
    }

    fn handle_binding(&mut self, params: &Json, update_state: &SharedUpdateState) {
        if !self.ready || params.get("executionContextId").and_then(Json::as_u64) != Some(self.id) {
            return;
        }
        let Some(payload) = params.get("payload").and_then(Json::as_str) else {
            return;
        };
        match params.get("name").and_then(Json::as_str) {
            Some(BINDING_ACTION) => self.handle_action(payload, update_state),
            Some(BINDING_NOTIF_DISPATCHED) => {
                if let Some(rest) = payload.strip_prefix("new-modules:") {
                    let ids: Vec<&str> = rest
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !ids.is_empty() {
                        if let Err(e) = crate::state::mark_modules_known(&ids) {
                            log(&format!("Could not record known modules: {e}"));
                        }
                        self.refresh = true;
                    }
                } else if let Some(offer) = self
                    .offer
                    .as_mut()
                    .filter(|o| o.release.tag == payload && !o.notified)
                {
                    offer.notified = true;
                    if !offer.release.force_notify {
                        if let Err(e) = write_notified_version(payload) {
                            log(&format!("Could not record notified version: {e}"));
                        }
                    }
                    self.refresh = true;
                }
            }
            _ => {}
        }
    }
}

fn run_session(
    ws_url: &str,
    update_state: &SharedUpdateState,
    legacy_reloaded: &AtomicBool,
) -> io::Result<()> {
    log(&format!("Connecting to SharedJSContext: {ws_url}"));
    let mut ws = WebSocket::connect(ws_url)?;
    ws.set_poll_interval(WS_POLL_INTERVAL)?;
    let mut next_id = 1;
    cdp_send(&mut ws, &mut next_id, "Page.enable", None)?;
    let frame_request = cdp_send(&mut ws, &mut next_id, "Page.getFrameTree", None)?;
    let mut root_frame = String::new();
    let mut context: Option<SteamContext> = None;
    let mut last_poll = Instant::now();
    let mut last_ready = Instant::now();
    let mut reload_requested = None;

    loop {
        if let Some(ctx) = context.as_mut() {
            if ctx.ready && (ctx.refresh || last_poll.elapsed() >= WS_POLL_INTERVAL) {
                ctx.sync(&mut ws, &mut next_id, update_state)?;
                last_poll = Instant::now();
            }
        }
        if context.as_ref().is_some_and(|ctx| ctx.ready) {
            last_ready = Instant::now();
        } else if last_ready.elapsed() >= Duration::from_secs(30) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "SteamUI main context was not ready",
            ));
        }

        let Some(raw) = ws.recv_text_or_tick()? else {
            continue;
        };
        let Some(msg) = JsonParser::parse(&raw) else {
            continue;
        };
        if let Some(request) = msg.get("id").and_then(Json::as_u64) {
            if request == frame_request {
                root_frame = msg
                    .get("result")
                    .and_then(|r| r.get("frameTree"))
                    .and_then(|t| t.get("frame"))
                    .and_then(|f| f.get("id"))
                    .and_then(Json::as_str)
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| io::Error::other("CDP did not identify a main frame"))?
                    .to_owned();
                cdp_send(&mut ws, &mut next_id, "Runtime.enable", None)?;
            } else if Some(request) == reload_requested && msg.get("error").is_some() {
                return Err(io::Error::other(
                    "SteamUI failed to reload legacy injection",
                ));
            } else if let Some(ctx) = context.as_mut() {
                if (ctx.first_binding_request..ctx.injection_request).contains(&request)
                    && msg.get("error").is_some()
                {
                    return Err(io::Error::other("CDP could not bind to SteamUI context"));
                }
                if request == ctx.injection_request {
                    match msg
                        .get("result")
                        .and_then(|r| r.get("result"))
                        .and_then(|r| r.get("value"))
                        .and_then(Json::as_str)
                    {
                        Some("ready") => {
                            ctx.ready = true;
                            log("Injected Cornice Settings UI & notifications into SteamUI");
                        }
                        Some("legacy") if !legacy_reloaded.swap(true, Ordering::AcqRel) => {
                            reload_requested =
                                Some(cdp_send(&mut ws, &mut next_id, "Page.reload", None)?);
                        }
                        Some("legacy") => {
                            return Err(io::Error::other(
                                "Restart Steam to replace legacy Cornice UI injection",
                            ))
                        }
                        _ => return Err(io::Error::other("SteamUI rejected Cornice injection")),
                    }
                }
            }
            continue;
        }

        match msg.get("method").and_then(Json::as_str) {
            Some("Runtime.executionContextCreated") => {
                if let Some(id) = msg
                    .get("params")
                    .and_then(|p| main_world_id(p, &root_frame))
                {
                    if !root_frame.is_empty() && context.as_ref().is_none_or(|c| c.id != id) {
                        context = Some(SteamContext::inject(&mut ws, &mut next_id, id)?);
                    }
                }
            }
            Some("Runtime.executionContextsCleared") => context = None,
            Some("Runtime.executionContextDestroyed") => {
                let destroyed = msg
                    .get("params")
                    .and_then(|p| p.get("executionContextId"))
                    .and_then(Json::as_u64);
                if context.as_ref().is_some_and(|c| Some(c.id) == destroyed) {
                    context = None;
                }
            }
            Some("Page.frameNavigated") => {
                if let Some(frame) = msg
                    .get("params")
                    .and_then(|p| p.get("frame"))
                    .filter(|f| f.get("parentId").is_none())
                {
                    if let Some(id) = frame
                        .get("id")
                        .and_then(Json::as_str)
                        .filter(|id| *id != root_frame)
                    {
                        root_frame = id.to_owned();
                        context = None;
                    }
                }
            }
            Some("Page.loadEventFired") => {
                if let Some(ctx) = context.as_mut() {
                    ctx.refresh = true;
                }
            }
            Some("Runtime.bindingCalled") => {
                if let (Some(ctx), Some(params)) = (context.as_mut(), msg.get("params")) {
                    ctx.handle_binding(params, update_state);
                }
            }
            Some("Runtime.consoleAPICalled") => {
                if let Some(args) = msg
                    .get("params")
                    .and_then(|p| p.get("args"))
                    .and_then(Json::as_arr)
                {
                    if args
                        .first()
                        .and_then(|a| a.get("value"))
                        .and_then(Json::as_str)
                        == Some("[cornice-ui]")
                    {
                        let parts: Vec<_> = args
                            .iter()
                            .skip(1)
                            .filter_map(|a| {
                                a.get("value")
                                    .or_else(|| a.get("description"))
                                    .and_then(Json::as_str)
                            })
                            .collect();
                        if !parts.is_empty() {
                            log(&format!("[js] {}", parts.join(" ")));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn run_ui() {
    let port = cdp_port();
    crate::state::sync_embedded_scripts_in(&crate::state::user_share_dir());
    crate::state::ensure_known_modules_initialized();
    let _ = read_chemistry(); // verify config access cleanly
    log(&format!(
        "Starting Cornice UI daemon v{} (CDP {}:{}, root_helper={})",
        env!("CARGO_PKG_VERSION"),
        CDP_HOST,
        port,
        daemon_socket_exists()
    ));

    let update_state = Arc::new(SharedUpdateState::new());
    spawn_update_checker(Arc::clone(&update_state));
    let legacy_reloaded = AtomicBool::new(false);

    loop {
        if let Some(ws_url) = find_shared_js_target(port) {
            if let Err(e) = run_session(&ws_url, &update_state, &legacy_reloaded) {
                log(&format!("CDP session ended ({e}); reconnecting in 3s..."));
            }
        }
        thread::sleep(Duration::from_secs(3));
    }
}

fn run_cli_update(explicit_tag: Option<&str>) -> Result<(), String> {
    #[cfg(unix)]
    {
        if let Ok(out) = std::process::Command::new("id").arg("-u").output() {
            if String::from_utf8_lossy(&out.stdout).trim() == "0" {
                return Err("Run 'cornice update' as your regular user, not with sudo.".into());
            }
        }
    }
    let target = match explicit_tag {
        Some(t) => {
            if !is_valid_release_tag(t) {
                return Err(format!(
                    "Invalid release tag '{t}' (expected e.g. v0.2.0 or slo-v0.1.2)."
                ));
            }
            println!("[cornice] Updating to release {t}...");
            t.to_string()
        }
        None => {
            println!("[cornice] Checking GitHub Releases for updates...");
            match check_for_update()? {
                Some(upd) => {
                    println!("[cornice] Updates available:");
                    for d in &upd.deltas {
                        let note = if d.summary.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", d.summary)
                        };
                        let state_note = if d.enabled_now { "" } else { " [disabled]" };
                        println!(
                            "  - {}: v{} -> v{} [{}]{state_note}{note}",
                            d.name, d.from_version, d.to_version, d.tag
                        );
                    }
                    if let Some(pc_ver) = &upd.passtrue_pc_bumped {
                        println!(
                            "[cornice] Note: PassTrue PC companion also updated to v{pc_ver}."
                        );
                    }
                    "catalog".to_string()
                }
                None => {
                    println!(
                        "[cornice] Cornice v{} and all mods are already up to date.",
                        env!("CARGO_PKG_VERSION")
                    );
                    return Ok(());
                }
            }
        }
    };

    let lock_path = crate::state::user_state_dir().join("operation.lock");
    if let Some(parent) = lock_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let exe = env::current_exe().map_err(|e| format!("Could not resolve current binary: {e}"))?;
    let status = std::process::Command::new("flock")
        .arg("-n")
        .arg(&lock_path)
        .arg(&exe)
        .arg("update-worker")
        .arg(&target)
        .status()
        .map_err(|e| format!("Failed to invoke flock for update: {e}"))?;
    if !status.success() {
        return Err(format!("Update failed (exit {status})."));
    }
    if target == "catalog" {
        println!("[cornice] Updates installed.");
    } else {
        println!("[cornice] Updated to {target}.");
    }
    Ok(())
}

fn normalize_module_name(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "rechargeables" | "frame-rechargeables" => Some("rechargeables"),
        "laser-first" | "laserfirst" | "laser_first" | "laser" => Some("laser-first"),
        "passtrue" | "frame-passtrue" => Some("passtrue"),
        "slo" | "frame-slo" | "single-link-operation" => Some("slo"),
        "fixdacsleep" | "frame-fixdacsleep" | "fix-dac-sleep" => Some("fixdacsleep"),
        "cheapdac" | "cheap-dac" | "i-have-a-cheap-dac" => Some("cheapdac"),
        "arcturus-tweaks" | "arcturustweaks" | "arcturus" => Some("arcturus-tweaks"),
        "fresh-paint" | "freshpaint" | "fresh_paint" | "vrsettings" | "vr-settings" => {
            Some("fresh-paint")
        }
        _ => None,
    }
}

fn call_daemon_checked(op: &str, enabled: bool, timeout_secs: u64) -> Result<(), String> {
    let resp = call_daemon(
        &obj(vec![("op", jstr(op)), ("enabled", Json::Bool(enabled))]),
        Duration::from_secs(timeout_secs),
    )?;
    if resp.get("ok").and_then(Json::as_bool) == Some(true) {
        Ok(())
    } else {
        Err(resp
            .get("error")
            .and_then(Json::as_str)
            .unwrap_or("System helper rejected the request.")
            .to_string())
    }
}

fn run_cli_toggle(enable: bool, raw_args: &[String]) -> Result<(), String> {
    #[cfg(unix)]
    {
        if let Ok(out) = std::process::Command::new("id").arg("-u").output() {
            if String::from_utf8_lossy(&out.stdout).trim() == "0" {
                return Err(
                    "Run 'cornice enable/disable' as your regular user, not with sudo.".into(),
                );
            }
        }
    }

    let mut no_restart = false;
    let mut mods: Vec<&'static str> = Vec::new();
    for arg in raw_args {
        if arg == "--no-restart" {
            no_restart = true;
            continue;
        }
        for part in arg.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some(canonical) = normalize_module_name(trimmed) else {
                return Err(format!(
                    "Unknown module '{trimmed}'. Valid modules: rechargeables, laser-first, passtrue, slo, fixdacsleep, cheapdac, arcturus-tweaks, fresh-paint."
                ));
            };
            if !mods.contains(&canonical) {
                mods.push(canonical);
            }
        }
    }

    if mods.is_empty() {
        let verb = if enable { "enable" } else { "disable" };
        return Err(format!(
            "Usage: cornice {verb} [--no-restart] <rechargeables|laser-first|passtrue|slo|fixdacsleep|cheapdac|arcturus-tweaks|fresh-paint> [...]"
        ));
    }

    let mut needs_steamvr_restart = false;
    let action_past = if enable { "Enabled" } else { "Disabled" };
    for m in mods {
        match m {
            "rechargeables" => {
                set_rechargeables_enabled(enable)?;
                needs_steamvr_restart = true;
                println!("[cornice] {action_past} Rechargeables.");
            }
            "laser-first" => {
                set_laser_first_enabled(enable)?;
                println!("[cornice] {action_past} Laser First.");
            }
            "passtrue" => {
                set_passtrue_enabled(enable)?;
                needs_steamvr_restart = true;
                println!("[cornice] {action_past} PassTrue.");
            }
            "cheapdac" => {
                set_cheapdac_enabled(enable)?;
                println!("[cornice] {action_past} I Have a Cheap DAC.");
            }
            "arcturus-tweaks" => {
                set_arcturus_tweaks_enabled(enable, !no_restart)?;
                println!("[cornice] {action_past} Arcturus Tweaks.");
            }
            "fresh-paint" => {
                set_fresh_paint_enabled(enable)?;
                needs_steamvr_restart = true;
                println!("[cornice] {action_past} Fresh Paint.");
            }
            "slo" => {
                call_daemon_checked("set_slo_enabled", enable, 30)?;
                println!("[cornice] {action_past} Single-Link Operation.");
            }
            "fixdacsleep" => {
                call_daemon_checked("set_fixdacsleep_enabled", enable, 20)?;
                println!("[cornice] {action_past} Fix DAC Sleep.");
            }
            _ => unreachable!(),
        }
    }

    if needs_steamvr_restart && !no_restart {
        restart_steamvr()?;
    }
    Ok(())
}

fn run_cli_status() -> Result<(), String> {
    let candidates = [
        std::path::PathBuf::from("/var/lib/cornice/status.sh"),
        crate::state::user_share_dir().join("status.sh"),
    ];
    let Some(script) = candidates.into_iter().find(|p| p.is_file()) else {
        return Err("status.sh not found.".into());
    };
    let status = std::process::Command::new("/bin/sh")
        .arg(script)
        .status()
        .map_err(|e| format!("Failed to run status.sh: {e}"))?;
    if !status.success() {
        return Err(format!("status.sh exited with {status}"));
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        None | Some("ui") => run_ui(),
        Some("daemon") => {
            if let Err(e) = root_mods::run_daemon() {
                eprintln!("[corniced] ERROR: {e}");
                std::process::exit(1);
            }
        }
        Some("update") => {
            let explicit = args.get(2).map(String::as_str);
            if let Err(e) = run_cli_update(explicit) {
                eprintln!("[cornice] ERROR: {e}");
                std::process::exit(1);
            }
        }
        Some("enable") => {
            if let Err(e) = run_cli_toggle(true, &args[2..]) {
                eprintln!("[cornice] ERROR: {e}");
                std::process::exit(1);
            }
        }
        Some("disable") => {
            if let Err(e) = run_cli_toggle(false, &args[2..]) {
                eprintln!("[cornice] ERROR: {e}");
                std::process::exit(1);
            }
        }
        Some("status") => {
            if let Err(e) = run_cli_status() {
                eprintln!("[cornice] ERROR: {e}");
                std::process::exit(1);
            }
        }
        Some("update-worker") => {
            let Some(tag) = args.get(2) else {
                eprintln!("[cornice] ERROR: update-worker requires a release tag");
                std::process::exit(1);
            };
            if let Err(e) = run_update_worker(tag) {
                eprintln!("[cornice] ERROR: {e}");
                std::process::exit(1);
            }
        }
        Some("gen-tone") => {
            let Some(path) = args.get(2) else {
                eprintln!("[cornice] ERROR: gen-tone requires an output path");
                std::process::exit(1);
            };
            if let Err(e) = generate_ultrasonic_tone(Path::new(path)) {
                eprintln!("[cornice] ERROR: {e}");
                std::process::exit(1);
            }
        }
        Some("version") | Some("--version") | Some("-V") => {
            println!("cornice {}", env!("CARGO_PKG_VERSION"));
        }
        Some(other) => {
            eprintln!(
                "Unknown subcommand '{other}'. Usage: cornice [ui|daemon|update [tag]|enable <mod>|disable <mod>|status|version]"
            );
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_module_name() {
        assert_eq!(
            normalize_module_name("rechargeables"),
            Some("rechargeables")
        );
        assert_eq!(
            normalize_module_name("frame-rechargeables"),
            Some("rechargeables")
        );
        assert_eq!(normalize_module_name("PassTrue"), Some("passtrue"));
        assert_eq!(normalize_module_name("SLO"), Some("slo"));
        assert_eq!(normalize_module_name("fixdacsleep"), Some("fixdacsleep"));
        assert_eq!(normalize_module_name("cheapdac"), Some("cheapdac"));
        assert_eq!(
            normalize_module_name("arcturus-tweaks"),
            Some("arcturus-tweaks")
        );
        assert_eq!(normalize_module_name("arcturus"), Some("arcturus-tweaks"));
        assert_eq!(normalize_module_name("laser-first"), Some("laser-first"));
        assert_eq!(normalize_module_name("LaserFirst"), Some("laser-first"));
        assert_eq!(normalize_module_name("laser"), Some("laser-first"));
        assert_eq!(normalize_module_name("fresh-paint"), Some("fresh-paint"));
        assert_eq!(normalize_module_name("FreshPaint"), Some("fresh-paint"));
        assert_eq!(normalize_module_name("vr-settings"), Some("fresh-paint"));
        assert_eq!(normalize_module_name("unknown"), None);
    }

    #[test]
    fn test_embedded_inject_js_tokens() {
        let script = build_inject_script();
        assert!(!script.contains("__SCRIPT_ID__"));
        assert!(!script.contains("/*__PREVIEWS__*/"));
        assert!(script.contains("function developerSections("));
        assert!(script.contains("__corniceAction"));
        assert!(script.contains("__corniceUpdateState"));
        assert!(script.contains("__corniceNotifDispatched"));
        assert!(script.contains("#Settings_Controller_Battery"));
        assert!(script.contains("#Notification_SystemUpdateAvailable_Title"));
        assert!(script.contains("/settings/cornice"));
        assert!(script.contains("I Have a Cheap DAC"));
        assert!(script.contains("Single-Link Operation"));
        assert!(script.contains("Fix DAC Sleep"));
        assert!(script.contains("PassTrue"));
        assert!(script.contains("PassTrue on PC is Missing"));
        assert!(script.contains("ClientComm.GetAllClientLogonInfo#1"));
        assert!(script.contains("dismiss_passtrue_pc_host"));
        assert!(script.contains("Rechargeables"));
        assert!(script.contains("Laser First"));
        assert!(script.contains("laser-first"));
        assert!(script.contains("Arcturus Tweaks"));
        assert!(script.contains("set_arcturus_tweaks_config"));
        assert!(script.contains("Fresh Paint"));
        assert!(script.contains("fresh-paint"));
    }
}
