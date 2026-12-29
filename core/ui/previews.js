  // Embedded inside inject.js. Preview models never enter __corniceUpdateState.
  // They have no update token and all page actions go to the local reducer.
  const PREVIEW_COMPONENTS = {
    core: ["Cornice Core", "0.1.0", "ui"],
    rechargeables: ["Rechargeables", "0.2.2", "steamvr"],
    "laser-first": ["Laser First", "0.1.0", "none"],
    passtrue: ["PassTrue", "0.1.2", "steamvr"],
    slo: ["Single-Link Operation", "0.1.0", "slo"],
    fixdacsleep: ["Fix DAC Sleep", "0.1.0", "dsp_service"],
    cheapdac: ["I Have a Cheap DAC", "0.1.0", "cheapdac"],
    "arcturus-tweaks": ["Arcturus Tweaks", "0.1.0", "arcturus"],
    "fresh-paint": ["Fresh Paint", "0.1.0", "steamvr"],
  };

  function previewOffer(target, previewPhase = "confirm") {
    const ids = target === "all" ? Object.keys(PREVIEW_COMPONENTS)
      : target === "beta" ? ["core", "rechargeables"]
      : target === "disabled" ? ["rechargeables"]
      : target === "pc" ? ["passtrue"] : [target];
    const components = ids.map(id => {
      const [name, fromVersion, restart] = PREVIEW_COMPONENTS[id];
      const toVersion = fromVersion.replace(/\d+$/, n => String(Number(n) + 1));
      const tag = id === "core" ? "v" + toVersion : id + "-v" + toVersion;
      return { id, name, tag, fromVersion, toVersion, restart, enabled: target !== "disabled" };
    });
    const tag = target === "beta" ? "v0.1.1-beta.1"
      : components.length === 1 ? components[0].tag
      : "batch:" + components.map(c => c.id + "@" + c.toVersion).join(",");
    return {
      previewPhase, components, tag,
      affectsEnabled: target !== "disabled",
      isPrerelease: target === "beta",
      restarts: [...new Set(components.filter(c => c.enabled).map(c => c.restart))],
      passtruePcBumped: target === "pc" || target === "all" ? "0.1.3" : null,
    };
  }

  function previewUpdateStatus(offer, stage) {
    if (stage === "confirm") return null;
    const ids = offer.components.map(c => c.id).join(", ");
    const { tag } = offer;
    const steps = {
      verifying: ["Verifying signature for " + tag + "...", "downloading"],
      downloading: ["Downloading user components (" + ids + ")...", "installing"],
      installing: ["Installing " + ids + "...", offer.restarts.includes("steamvr") ? "restart" : "complete"],
      restart: ["Restarting SteamVR to apply driver updates...", "complete"],
      complete: ["Installed " + tag + "."],
      error: ["The update signature could not be verified."],
      interrupted: ["The updater stopped before recording a result. Try again."],
    };
    const [message, next] = steps[stage];
    const phase = stage === "restart" ? "installing" : stage === "interrupted" ? "error" : stage;
    return { tag, phase, message, next };
  }

  function previewState(scene, title, offer, chemistry = "nimh") {
    const state = defaultState();
    state.title = title;
    state.rootHelperAvailable = true;
    const mods = state.modules;
    for (const [id, mod] of Object.entries(mods)) {
      mod.installed = scene !== "uninstalled";
      mod.enabled = mod.installed && scene !== "disabled" && (scene !== "migrated" || id === "rechargeables");
      mod.version = mod.installed ? PREVIEW_COMPONENTS[id][1] : "";
    }
    const { rechargeables: rech, passtrue: pt, slo, fixdacsleep: fix, cheapdac: cheap } = mods;
    const laserFirst = mods["laser-first"];
    const arcturus = mods["arcturus-tweaks"];
    const freshPaint = mods["fresh-paint"];
    rech.chemistry = chemistry;
    rech.loadedInVrserver = rech.enabled;
    laserFirst.vrserverRunning = scene !== "stopped";
    laserFirst.preferGamepadMode = !laserFirst.enabled;
    laserFirst.active = laserFirst.enabled;
    laserFirst.appliedLive = laserFirst.enabled && laserFirst.vrserverRunning;
    pt.loadedInVrcompositor = pt.enabled;
    freshPaint.loadedInVrserver = freshPaint.enabled;
    freshPaint.cssServed = freshPaint.enabled ? 2 : 0;
    freshPaint.jsServed = freshPaint.enabled ? 2 : 0;
    arcturus.appInstalled = true;
    arcturus.loadedInCc = arcturus.enabled;
    arcturus.wbEnabled = true;
    arcturus.ledPreviewEnabled = true;
    arcturus.wbMode = "tamed";
    arcturus.wbKelvin = 4500;
    arcturus.notifSizeEnabled = true;
    arcturus.notifSizePct = 60;
    arcturus.liveCctK = 4450;
    pt.pcStatus = scene === "missing" ? "missing" : scene === "idle" ? "idle" : "active";
    pt.distortPatched = 3;
    pt.fsharpPatched = 2;
    pt.fallbackCount = scene === "missing" ? 6 : 0;
    slo.active = slo.enabled;
    slo.mode = scene === "idle" ? "idle" : scene === "dongle" ? "dongle" : "router";
    slo.qosActive = slo.mtuProbeActive = slo.active;
    slo.mtuProbesDropped = 17;
    slo.rxReorderRuntime = "0,0,0,0";
    fix.guardMapped = fix.enabled;
    fix.partnerPresent = scene !== "idle";
    cheap.active = cheap.enabled;
    cheap.usbSink = scene === "idle" ? null : "USB DAC";
    if (scene === "stopped") slo.active = fix.guardMapped = cheap.active = arcturus.loadedInCc = false;
    if (scene === "helper") state.rootHelperAvailable = false;
    if (scene === "error") state.lastError = "System helper is unavailable.";
    if (scene === "enable" || scene === "disable") {
      const on = scene === "enable";
      rech.enabled = pt.enabled = slo.enabled = fix.enabled = freshPaint.enabled = on;
      rech.loadedInVrserver = pt.loadedInVrcompositor = slo.active = fix.guardMapped = freshPaint.loadedInVrserver = !on;
      state.pendingSlo = state.pendingFixDac = state.pendingSteamvrRestart = true;
    }
    if (scene === "outdatedRestart") {
      pt.enabled = slo.enabled = true;
      pt.loadedInVrcompositor = slo.active = false;
      state.pendingSlo = state.pendingSteamvrRestart = state.pendingReboot = true;
      state.update.offer = {
        previewPhase: "confirm",
        tag: "batch:passtrue@0.1.3,slo@0.1.2",
        affectsEnabled: true,
        isPrerelease: false,
        restarts: ["steamvr", "slo"],
        passtruePcBumped: null,
        components: [
          { id: "passtrue", name: "PassTrue", tag: "passtrue-v0.1.3", fromVersion: "0.1.2", toVersion: "0.1.3", restart: "steamvr", enabled: true },
          { id: "slo", name: "Single-Link Operation", tag: "slo-v0.1.2", fromVersion: "0.1.1", toVersion: "0.1.2", restart: "slo", enabled: true },
        ],
      };
    }
    if (scene === "reboot") state.pendingReboot = true;
    if (scene === "checking") state.update.checking = true;
    if (scene === "checked") state.update.checked = true;
    if (scene === "failed") state.update.checkError = "GitHub release check failed.";
    if (scene === "offer") {
      state.update.offer = offer;
      if (!offer.components[0].enabled) rech.enabled = rech.loadedInVrserver = false;
    }
    if (scene === "complete") {
      state.update.status = previewUpdateStatus(offer, "complete");
      for (const c of offer.components) {
        if (c.id === "core") state.corniceVersion = c.toVersion;
        else mods[c.id].version = c.toVersion;
      }
    }
    return state;
  }

  function previewAction(current, request) {
    const state = JSON.parse(JSON.stringify(current));
    const { rechargeables, passtrue, slo, fixdacsleep, cheapdac } = state.modules;
    const { action, enabled } = request;
    if (action === "set_chemistry") rechargeables.chemistry = request.value;
    if (action === "set_slo_config") slo.config = request.config;
    if (action === "set_slo_ath12k") {
      slo.ath12kOverrideEnabled = enabled;
      state.pendingReboot = !state.pendingReboot;
    }
    if (action === "set_arcturus_tweaks_config") {
      const a = state.modules["arcturus-tweaks"];
      if (typeof request.wbEnabled === "boolean") a.wbEnabled = request.wbEnabled;
      if (typeof request.ledPreviewEnabled === "boolean") a.ledPreviewEnabled = request.ledPreviewEnabled;
      if (typeof request.wbMode === "string") a.wbMode = request.wbMode;
      if (typeof request.wbKelvin === "number") a.wbKelvin = request.wbKelvin;
      if (typeof request.notifSizeEnabled === "boolean") a.notifSizeEnabled = request.notifSizeEnabled;
      if (typeof request.notifSizePct === "number") a.notifSizePct = request.notifSizePct;
    }
    for (const [id, mod] of Object.entries(state.modules)) {
      if (action !== "set_" + id + "_enabled") continue;
      if (id === "laser-first") {
        mod.active = enabled;
        mod.preferGamepadMode = !enabled;
        mod.appliedLive = !!mod.vrserverRunning;
      }
      if (id === "slo" && mod.enabled !== enabled) state.pendingSlo = !state.pendingSlo;
      if (id === "fixdacsleep" && mod.enabled !== enabled) state.pendingFixDac = !state.pendingFixDac;
      if (id === "cheapdac") cheapdac.active = enabled;
      if (id === "arcturus-tweaks") state.modules["arcturus-tweaks"].loadedInCc = enabled;
      mod.enabled = enabled;
    }
    if (action === "restart_steamvr" || action === "reboot_system") {
      const freshPaint = state.modules["fresh-paint"];
      rechargeables.loadedInVrserver = rechargeables.enabled;
      passtrue.loadedInVrcompositor = passtrue.enabled;
      if (freshPaint) freshPaint.loadedInVrserver = freshPaint.enabled;
      slo.active = slo.enabled;
      fixdacsleep.guardMapped = fixdacsleep.enabled;
      state.pendingSlo = state.pendingFixDac = false;
      if (action === "reboot_system") state.pendingReboot = false;
    }
    const fpMod = state.modules["fresh-paint"];
    state.pendingSteamvrRestart = !!(state.pendingSlo || state.pendingFixDac ||
      rechargeables.enabled !== rechargeables.loadedInVrserver ||
      passtrue.enabled !== passtrue.loadedInVrcompositor ||
      (fpMod && fpMod.enabled !== fpMod.loadedInVrserver));
    if (action === "check_updates") state.update = { checked: true };
    if (action === "clear_error") state.lastError = null;
    if (action === "legacy_review") state.reviewing = request.value;
    return state;
  }

  // Only test notices have this flag. Never replace, acknowledge or dismiss a
  // production notice when showing a preview, even if its version matches.
  let previewSerial = 0;
  function showPreviewNotice(spec) {
    dispatchCorniceNotification({
      ...spec, id: "preview:" + (++previewSerial), preview: true,
      replacePredicate: null,
    }, 0);
  }

  function previewNotice(event, modules) {
    if (event === "missing") return missingPcNotice({ name: "GAMING-PC", key: "preview" }, true);
    if (event === "new-module") return newModulesNotice(["arcturus-tweaks"], true);
    if (event === "legacy") return {
      kind: "update", moduleId: "rechargeables", title: "frame-rechargeables Update",
      shortBody: "v0.2.2 is available",
      body: "Version v0.2.2 is available. Select to update.",
      onActivate: ev => openLegacyPreview("update", ev),
    };
    const mod = modules.find(m => m.id === event);
    const messages = {
      rechargeables: "Controller battery type changed to Ni-MH.",
      "laser-first": "Laser pointer mode applied live without restarting SteamVR.",
      passtrue: "The Windows PC fix was detected on GAMING-PC.",
      slo: "Streaming over the dongle. Router Wi-Fi is paused.",
      fixdacsleep: "USB-C audio reconnected after sleep.",
      cheapdac: "USB DAC detected. Audio keep-alive is active.",
      "arcturus-tweaks": "Arcturus Tweaks v0.1.1 is available.",
      "fresh-paint": "VR Settings theme loaded into SteamVR.",
    };
    return {
      kind: "mod", moduleId: event, title: mod.title, shortBody: messages[event], body: messages[event],
      onActivate: ev => showPreviewDialog({ bAlertDialog: true, strTitle: mod.title,
        strDescription: messages[event], strOKButtonText: "OK" }, ev),
    };
  }

  function showPreviewDialog(props, ev, Component = null) {
    const owner = getModalOwnerWindow(ev);
    findModalApisAsync().then(ok => {
      if (!ok || disposed) return;
      ShowModalFn(ReactMod.createElement(Component || ConfirmModalComp, props), owner,
        { strTitle: props.strTitle, bNeverPopOut: true });
    });
  }

  // Reproduce the standalone frame-rechargeables prompts without loading its
  // bindings, touching the migration flag, starting Konsole or collecting input.
  function LegacyPreviewModal({ start, closeModal, onFinish }) {
    const [phase, setPhase] = ReactMod.useState(start);
    ReactMod.useEffect(() => {
      const next = { launching: "done", updating: "installing", installing: "done" }[phase];
      if (!next) return;
      const timer = setTimeout(() => {
        if (next !== "done") return setPhase(next);
        closeModal?.();
        onFinish?.();
      }, 2400);
      return () => clearTimeout(timer);
    }, [phase]);
    const el = ReactMod.createElement;
    const modal = props => el(ConfirmModalComp, { closeModal, ...props });
    if (phase === "launching" || phase === "updating" || phase === "installing") {
      return modal({
        bProgressDialog: true, bDisableBackgroundDismiss: true,
        strTitle: phase === "launching" ? "Opening Cornice Installer" : "Updating frame-rechargeables",
        strDescription: phase === "launching" ? "Launching Konsole..." : phase === "updating"
          ? "Downloading and verifying v0.2.2..." : "Installing v0.2.2... SteamVR will restart shortly.",
      });
    }
    if (phase === "error" || phase === "updateError") return modal({
      bAlertDialog: true, bDestructiveWarning: phase === "updateError",
      strTitle: phase === "error" ? "Could Not Open Installer" : "Update Failed",
      strDescription: phase === "error"
        ? "Could not open Konsole automatically. Open Konsole and run: sh ~/upgrade-to-cornice.sh"
        : "This update is no longer available. Open Battery Chemistry to check again.",
      strOKButtonText: "Close",
    });
    const upgrade = phase === "update";
    return modal({
      bCloseAfterOK: false, strTitle: upgrade ? "Update frame-rechargeables?" : "Switch to Cornice",
      strDescription: el(ReactMod.Fragment, null,
        el("div", null, upgrade ? "Update from v0.2.1 to v0.2.2?"
          : "frame-rechargeables is now part of Cornice, a single settings menu for Steam Frame mods."),
        el("div", { style: { marginTop: upgrade ? "6px" : "8px" } }, upgrade
          ? "SteamVR will briefly restart to apply the update."
          : "Your battery chemistry setting will be kept. Select Open Installer to switch (you may be asked to set or enter your SteamOS password once).")),
      strOKButtonText: upgrade ? "Update & Restart" : "Open Installer", strCancelButtonText: "Later",
      onOK: () => setPhase(upgrade ? "updating" : "launching"),
    });
  }

  function openLegacyPreview(start, ev, onFinish) {
    showPreviewDialog({ start, onFinish, strTitle: "frame-rechargeables" }, ev, LegacyPreviewModal);
  }

  function legacySections(tools, state, dispatch) {
    const { Section, dropdown, actionRow, preview, live } = tools;
    const chemistry = state.modules.rechargeables.chemistry;
    const controller = () => preview({ ...state, legacy: "controller" });
    if (state.legacy === "terminal") {
      const current = live.migrationPreview;
      const waiting = !current || current.serial === state.previousSerial || current.status === "running";
      return [renderSection(Section, "Switch to Cornice", [
        renderStatusField("Cornice installer", "Dry run in Konsole", waiting ? "Opening or in progress"
          : current.status === "closed" ? "Setup did not finish" : "Could not open Konsole"),
        actionRow("retry", "Steam Frame Controllers", "Your original settings are unchanged.",
          "Return to Controller", controller, waiting),
      ])];
    }
    const change = value => dispatch({ action: "set_chemistry", value });
    const battery = dropdown("old-battery", "Battery Chemistry",
      "Calibrate controller battery percentage for disposable alkaline or rechargeable Ni-MH AA cells.",
      [{ data: "alkaline", label: "Alkaline (1.5V)" }, { data: "nimh", label: "Ni-MH (1.2V Rechargeable)" }],
      chemistry, change);
    if (state.legacy === "modern") {
      return [renderSection(Section, "Steam Frame Controllers", [
        controllerBatteryRow(tools.DropdownItem, chemistry, change),
        actionRow("cornice", "Cornice", "Check the migrated battery setting under Rechargeables.",
          "Open", () => preview(previewState("migrated", "After migration", null, chemistry))),
      ])];
    }
    const launch = ev => openLegacyPreview("ready", ev, () => {
      if (state.scenario === "launcher") {
        openLegacyPreview("error");
        return;
      }
      preview({ ...state, legacy: "terminal", previousSerial: live.migrationPreview?.serial });
      sendAction({ action: "preview_migration", scenario: state.scenario });
    });
    const rows = [
      battery,
      actionRow("switch", "Switch to Cornice",
        "frame-rechargeables moved into Cornice. Open the installer to switch and keep your setting.",
        "Open Installer", launch),
    ];
    if (state.legacy === "auto") rows.push(ReactMod.createElement(AutoMigrationPrompt, { key: "auto", launch }));
    if (state.legacy === "oldUpdate") {
      const reviewing = state.reviewing;
      const options = reviewing ? [
        { data: "idle", label: "Confirm update" }, { data: "install", label: "Install and restart SteamVR" },
        { data: "cancel", label: "Cancel" },
      ] : [{ data: "idle", label: "Choose an action" }, { data: "review", label: "Review v0.2.2" }];
      rows.push(dropdown("old-update", "frame-rechargeables Update",
        reviewing ? "Install v0.2.2? SteamVR will briefly restart." : "v0.2.2 is available.",
        options, "idle", value => {
          dispatch({ action: "legacy_review", value: value === "review" });
          if (value === "install") openLegacyPreview("updating");
        }));
    }
    return [renderSection(Section, "Steam Frame Controllers", rows)];
  }

  function AutoMigrationPrompt({ launch }) {
    ReactMod.useEffect(() => {
      const timer = setTimeout(launch, 800);
      return () => clearTimeout(timer);
    }, []);
    return null;
  }

  function developerSections(tools) {
    const { Section, actionRow, dropdown, choices, choose, modules, preview, live } = tools;
    const section = (title, rows) => renderSection(Section, title, rows);
    const picker = (key, label, options, description) => dropdown(key, label, description,
      options.map(([data, text]) => ({ data, label: text })), choices[key] ?? options[0][0],
      value => choose({ [key]: value }));
    const button = (key, label, text, click, description, disabled) =>
      actionRow(key, label, description, text, click, disabled);
    const target = choices.target || "core";
    const phase = choices.phase || "confirm";
    const scene = choices.scene || "active";
    const notice = choices.notice || "missing";
    const offer = previewOffer(target);
    const running = live.migrationPreview?.status === "running";
    const legacy = kind => {
      const rehearsal = previewState("migrated", "Migration dry run", null,
        live.modules?.rechargeables?.chemistry || "nimh");
      preview({ ...rehearsal, legacy: kind, scenario: choices.scenario || "normal" });
    };
    const states = [
      ["active", "All active"], ["disabled", "All disabled"], ["uninstalled", "Not installed"],
      ["enable", "Pending enable"], ["disable", "Pending disable"], ["reboot", "Headset restart"],
      ["outdatedRestart", "Restart with outdated mod"],
      ["helper", "Helper unavailable"], ["stopped", "Services stopped"], ["error", "Action failed"],
      ["idle", "Waiting for devices"], ["missing", "Windows fix missing"], ["dongle", "Dongle streaming"],
      ["checking", "Checking for updates"], ["failed", "Update check failed"], ["checked", "Up to date"],
      ["migrated", "Only Rechargeables"],
    ];
    return [
      section("Developer menu", [
        renderStatusField("Interface previews", "Sample data only. No settings, updates or restarts are applied.", null),
      ]),
      section("Migration from frame-rechargeables", [
        picker("scenario", "Installer scenario", [
          ["normal", "Standard"], ["first", "First password setup"], ["cached", "Already authorized"],
          ["launcher", "Konsole unavailable"], ["download", "Download failed"], ["auth", "Authorization failed"],
          ["release", "Release unavailable"],
        ]),
        button("dry-run", "Migration dry run", running ? "Running" : "Start dry run", () => legacy("auto"),
          "Follow the original prompt into real Konsole. Press Enter at simulated prompts. Never type a password.", running),
        button("legacy", "Old Controller settings", "Open", () => legacy("controller"),
          "Change battery chemistry, then open the installer manually.", running),
        button("new", "Controller settings after migration", "Open", () => legacy("modern")),
      ]),
      section("Updates", [
        picker("target", "Update package", [
          ["core", "Cornice Core"], ...modules.map(m => [m.id, m.title]),
          ["pc", "PassTrue + PC fix"], ["disabled", "Disabled mod"], ["all", "All components"], ["beta", "Pre-release"],
        ]),
        button("update-notice", "Update notification", "Show notification", () => showPreviewNotice(updateNotice(offer)),
          "Shows a Steam toast and a tray entry. Select it to review the update."),
        button("offer", "Update available in Settings", "Open", () => preview(previewState("offer", "Update available", offer))),
        picker("phase", "Update dialog", [
          ["confirm", "Review and install"], ["verifying", "Verifying"], ["downloading", "Downloading"],
          ["installing", "Installing"], ["restart", "Restarting SteamVR"], ["error", "Update failed"],
          ["interrupted", "Interrupted"], ["complete", "Installed"],
        ]),
        button("review", "Update sequence", "Preview", ev => {
          if (phase === "complete") preview(previewState("complete", "Update installed", offer));
          else openUpdateModal(previewOffer(target, phase), ev);
        }, "Confirming plays the progress dialogs without installing anything."),
      ]),
      section("Notifications", [
        picker("notice", "Notification", [
          ["missing", "Windows fix missing"], ["new-module", "New module available"], ["legacy", "Legacy update"],
          ...modules.map(m => [m.id, m.title + " sample"]),
        ], "Samples show each mod\u2019s branding with example text."),
        button("toast", "Steam toast and tray", "Show notification", () => showPreviewNotice(previewNotice(notice, modules))),
        button("activation", "When selected", "Open dialog", ev => previewNotice(notice, modules).onActivate(ev)),
        button("clear", "Remove test notifications", "Clear previews",
          () => removeCorniceNotifsFromTray(() => true, true), "Leaves regular notifications in place."),
      ]),
      section("Settings and confirmations", [
        picker("scene", "Settings state", states),
        button("settings", "Interactive settings", "Open", () => {
          preview(previewState(scene, states.find(([id]) => id === scene)[1], offer));
        }, "Try switches, Advanced pages, errors, restart and reboot confirmations."),
      ]),
      section("Legacy updates", [
        button("legacy-update", "Controller update controls", "Open", () => legacy("oldUpdate")),
        picker("oldPhase", "Standalone update", [
          ["update", "Review and install"], ["updating", "Downloading"], ["installing", "Installing"],
          ["updateError", "Update failed"], ["error", "Installer failed"],
        ]),
        button("old-dialog", "frame-rechargeables dialog", "Preview", ev => openLegacyPreview(choices.oldPhase || "update", ev)),
      ]),
    ];
  }
