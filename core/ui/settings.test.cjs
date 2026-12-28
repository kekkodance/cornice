"use strict";

// Render the injected settings component with Steam controls replaced by records.
// No Steam process, network connection or headset is needed for these checks.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const path = require("node:path");
const test = require("node:test");
const source = fs.readFileSync(path.join(__dirname, "inject.js"), "utf8");
const start = source.indexOf("  const CHEMISTRY_OPTIONS");
const previews = fs.readFileSync(path.join(__dirname, "previews.js"), "utf8");
const defaults = source.slice(source.indexOf("  function defaultState"), source.indexOf("  if (window.__corniceInstalled)"));
const end = source.indexOf("  function SafeCorniceSettingsPage", start);
assert.ok(start > 0 && end > start);

function settings() {
  const modules = {};
  for (const id of ["rechargeables", "passtrue", "slo", "fixdacsleep", "cheapdac", "arcturus-tweaks"]) {
    modules[id] = { installed: true, enabled: true, active: true };
  }
  modules["arcturus-tweaks"].appInstalled = true;
  modules["arcturus-tweaks"].loadedInCc = true;
  const state = { modules, update: {}, rootHelperAvailable: true, pendingSteamvrRestart: true };
  const controls = {
    Section: "section", Field: "field", ButtonItem: "action", ButtonControl: "button",
    ToggleControl: "switch", DropdownItem: "dropdown", ToggleField: "toggle",
  };
  const actions = [];
  const dialogs = [];
  const node = Object.assign(new EventTarget(), {
    ownerDocument: new EventTarget(),
    contains: () => false,
    focus() {},
    scrollIntoView() {},
    querySelector(selector) {
      if (selector === "[tabindex]") return null;
      return { focus() { node.focused = selector; }, scrollIntoView() {} };
    },
  });
  const refs = [{ current: node }, { current: null }];
  let refIndex;
  const values = [];
  let hook;
  let cleanup;
  const render = vm.runInNewContext(defaults + source.slice(start, end).replace("/*__PREVIEWS__*/", previews) + "\nCorniceSettingsPage", {
    useCorniceState: () => state,
    useNativeControls: () => controls,
    StatusFieldComp: controls.Field,
    NotifLogo: "logo",
    sendAction: action => actions.push(action),
    openSimpleConfirmModal: options => dialogs.push(options),
    ReactMod: {
      createElement: (type, props, ...children) => ({ type, ...props, children: children.flat() }),
      useState(initial) {
        const i = hook++;
        if (!(i in values)) values[i] = initial;
        return [values[i], next => { values[i] = typeof next === "function" ? next(values[i]) : next; }];
      },
      useRef: () => refs[refIndex++],
      useEffect(effect, deps) {
        if (!deps.length) return;
        cleanup?.();
        cleanup = effect();
      },
    },
  });
  return {
    node, state, controls, actions, dialogs, values,
    sections() { refIndex = hook = 0; return render().children; },
  };
}

test("each mod has independent Advanced and switch actions, with focus restored on Back", () => {
  const ui = settings();
  const [info, mods] = ui.sections();
  assert.equal(info.label, "Info");
  assert.equal(mods.label, "Mods");
  assert.equal(mods.children.length, 6);
  for (const row of mods.children) {
    const [button, toggle] = row.children[0].children;
    assert.equal(button.children[0], "Advanced");
    assert.equal(toggle.type, "switch");
    button.onClick();
    const [details] = ui.sections();
    assert.equal(details.label, toggle["aria-label"]);
    assert.equal(details.children[0].type, "field");
    assert.equal(details.children[0].label, "Status");
    assert.doesNotMatch(JSON.stringify(details), /github\.com|"Back"/);
    ui.node.dispatchEvent(new Event("vgp_oncancel"));
    assert.equal(ui.sections()[1].label, "Mods");
    assert.ok(ui.node.focused.includes(row.key));
    toggle.onChange(false);
    assert.equal(ui.actions.at(-1).action, "set_" + row.key + "_enabled");
    assert.equal(ui.actions.at(-1).enabled, false);
  }
  assert.equal(ui.actions.length, 6);
  assert.equal(ui.dialogs.length, 0);
});

test("restart is explicit, confirmed and names the pending mods", () => {
  const ui = settings();
  const restart = ui.sections()[0].children[1];
  assert.match(restart.description, /Rechargeables and PassTrue/);
  restart.onClick();
  assert.equal(ui.actions.length, 0);
  ui.dialogs[0].onOK();
  assert.equal(ui.actions[0].action, "restart_steamvr");
});

test("restarting warns when a newly enabled pending mod has an update available", () => {
  const ui = settings();
  ui.state.update = {
    offer: {
      tag: "passtrue-v0.1.3",
      affectsEnabled: true,
      components: [{ id: "passtrue", name: "PassTrue", fromVersion: "0.1.2", toVersion: "0.1.3", enabled: true }],
    },
  };
  ui.sections()[0].children[1].onClick();
  assert.equal(ui.dialogs.at(-1).okText, "Restart Anyway");
  assert.match(JSON.stringify(ui.dialogs.at(-1).description), /PassTrue has an update available \(v0\.1\.3\)/);

  // Turning off an outdated mod does not warn about updating it
  ui.state.modules.passtrue.enabled = false;
  ui.state.modules.passtrue.loadedInVrcompositor = true;
  ui.sections()[0].children[1].onClick();
  assert.equal(ui.dialogs.at(-1).okText, "Restart SteamVR");

  // Device restart warns if enabled SLO has an update
  ui.state.pendingReboot = true;
  ui.state.update = {
    offer: {
      tag: "slo-v0.1.2",
      affectsEnabled: true,
      components: [{ id: "slo", name: "Single-Link Operation", fromVersion: "0.1.1", toVersion: "0.1.2", enabled: true }],
    },
  };
  const rebootRow = ui.sections()[0].children.find(r => r.key === "reboot");
  rebootRow.onClick();
  assert.equal(ui.dialogs.at(-1).okText, "Restart Anyway");
  assert.match(JSON.stringify(ui.dialogs.at(-1).description), /Single-Link Operation has an update available \(v0\.1\.2\)/);
});

test("version and update button share a row with accurate check feedback", () => {
  const ui = settings();
  const row = () => ui.sections()[0].children[0];
  assert.equal(row().label, "Version v0.1.0");
  ui.state.corniceVersion = "1.2.3";
  assert.equal(row().label, "Version v1.2.3");
  assert.equal(row().description, "6 of 6 mods enabled");
  assert.equal(row().children[0], "Check for Updates");
  row().onClick();
  assert.equal(ui.actions[0].action, "check_updates");
  ui.state.update = { checking: true };
  assert.equal(row().disabled, true);
  ui.state.update = { checked: true };
  assert.match(row().description, /Up to date/);
  ui.state.update = { checkError: "exit status: 22" };
  assert.match(row().description, /check for updates/);
  assert.doesNotMatch(row().description, /exit status| \? /);
  ui.state.update = { offer: { tag: "v2" } };
  assert.equal(row().children[0], "Review & Update");
  ui.state.update = {
    offer: {
      tag: "slo-v0.1.2",
      affectsEnabled: true,
      components: [{ id: "slo", name: "Single-Link Operation", fromVersion: "0.1.1", toVersion: "0.1.2", enabled: true }],
    },
  };
  assert.equal(row().children[0], "Review & Update");
  assert.match(row().description, /Single-Link Operation v0\.1\.2 available/);
  ui.state.update = {
    checked: true,
    offer: {
      tag: "slo-v0.1.2",
      affectsEnabled: false,
      components: [{ id: "slo", name: "Single-Link Operation", fromVersion: "0.1.1", toVersion: "0.1.2", enabled: false }],
    },
  };
  assert.equal(row().children[0], "Check for Updates");
  assert.match(row().description, /Up to date/);
});

test("arcturus tweaks advanced hides dependent controls when feature toggles are off", () => {
  const ui = settings();
  const row = ui.sections()[1].children.find(r => r.key === "arcturus-tweaks");
  row.children[0].children[0].onClick();
  const keys = () => ui.sections()[1].children.map(c => c.key);
  assert.ok(keys().includes("arcturus-wb-mode"));
  assert.ok(keys().includes("arcturus-reset"));
  assert.ok(keys().includes("arcturus-notif-pct"));

  ui.state.modules["arcturus-tweaks"].wbEnabled = false;
  assert.ok(!keys().includes("arcturus-wb-mode"));
  assert.ok(!keys().includes("arcturus-reset"));
  assert.ok(keys().includes("arcturus-notif-pct"));

  ui.state.modules["arcturus-tweaks"].notifSizeEnabled = false;
  assert.ok(!keys().includes("arcturus-notif-pct"));
});

test("unavailable services disable only the affected switches", () => {
  const ui = settings();
  ui.state.rootHelperAvailable = false;
  const rows = ui.sections()[1].children;
  for (const row of rows) {
    assert.equal(row.children[0].children[1].disabled, ["slo", "fixdacsleep"].includes(row.key));
  }
});

test("pending changes show the live state and explain the next restart separately", () => {
  const ui = settings();
  const mod = ui.state.modules.rechargeables;
  mod.version = "0.2.2";
  ui.sections()[1].children[0].children[0].children[0].onClick();
  const row = () => ui.sections()[0].children[0];
  assert.equal(row().children[0], "Inactive");
  assert.match(row().description, /Turns on after SteamVR restarts/);
  mod.enabled = false;
  mod.loadedInVrserver = true;
  assert.equal(row().children[0], "Active");
  assert.match(row().description, /Turns off after SteamVR restarts/);
  mod.loadedInVrserver = false;
  assert.equal(row().children[0], "Disabled");
  assert.equal(row().description, "Version 0.2.2");
});

function developer() {
  const ui = settings();
  ui.sections().at(-1).children[0].onClick();
  function find(key) {
    return ui.sections().flatMap(s => s.children).find(row => row.key === key);
  }
  return { ui, find };
}

test("all developer settings scenarios render and exit without changing the live model", () => {
  const { ui, find } = developer();
  const live = JSON.stringify(ui.state);
  for (const option of find("scene").rgOptions) {
    find("scene").onChange(option);
    find("settings").onClick();
    assert.equal(ui.sections().find(s => s.label === "Mods").children.length, 6);
    find("exit").onClick();
  }
  assert.equal(JSON.stringify(ui.state), live);
  assert.deepEqual(ui.actions, []);
});

test("preview switches, restart confirmation and check for updates stay local", () => {
  const { ui, find } = developer();
  find("settings").onClick();
  find("rechargeables").children[0].children[1].onChange(false);
  assert.match(find("restart").description, /Rechargeables/);
  find("restart").onClick();
  ui.dialogs.at(-1).onOK();
  assert.equal(find("restart"), undefined);
  find("updates").onClick();
  assert.match(find("updates").description, /Up to date/);
  assert.equal(ui.state.modules.rechargeables.enabled, true);
  assert.deepEqual(ui.actions, []);
});

test("every update preview has a simulated end state and no installer token", () => {
  const { find } = developer();
  const { previewOffer, previewUpdateStatus } = vm.runInNewContext(previews +
    "\n({ previewOffer, previewUpdateStatus })");
  for (const target of find("target").rgOptions) {
    for (const phase of find("phase").rgOptions) {
      const offer = previewOffer(target.data, phase.data);
      assert.equal(offer.token, undefined);
      assert.ok(offer.previewPhase);
      let stage = offer.previewPhase === "confirm" ? "verifying" : offer.previewPhase;
      for (let i = 0; i < 6; i++) {
        const status = previewUpdateStatus(offer, stage);
        if (!status.next) {
          assert.ok(["complete", "error"].includes(status.phase));
          stage = "finished";
          break;
        }
        stage = status.next;
      }
      assert.equal(stage, "finished");
    }
  }
});

test("old and new Controller rows preserve sample chemistry without changing the real one", () => {
  const { ui, find } = developer();
  ui.state.modules.rechargeables.chemistry = "alkaline";
  find("legacy").onClick();
  find("old-battery").onChange({ data: "nimh" });
  assert.equal(find("old-battery").selectedOption, "nimh");
  find("exit").onClick();
  find("new").onClick();
  find("controller-battery").onChange({ data: "nimh" });
  find("cornice").onClick();
  find("rechargeables").children[0].children[0].onClick();
  assert.equal(find("chemistry").selectedOption, "nimh");
  assert.equal(ui.state.modules.rechargeables.chemistry, "alkaline");
  assert.deepEqual(ui.actions, []);
});

test("new-module notification uses module logo for single mod and core logo for multiple", () => {
  const code = source.slice(
    source.indexOf("  const NEW_MODULE_META"),
    source.indexOf("  window.__corniceUpdateState")
  );
  const newModulesNotice = vm.runInNewContext(code + "\nnewModulesNotice", {});
  const single = newModulesNotice(["arcturus-tweaks"], false);
  assert.equal(single.moduleId, "arcturus-tweaks");
  assert.equal(single.title, "New Mod: Arcturus Tweaks");
  assert.equal(single.ackKey, "new-modules:arcturus-tweaks");
  assert.equal(single.kind, "new-modules");

  const multi = newModulesNotice(["arcturus-tweaks", "cheapdac"], false);
  assert.equal(multi.moduleId, "core");
  assert.equal(multi.title, "New Mods Available");
  assert.equal(multi.ackKey, "new-modules:arcturus-tweaks,cheapdac");
  assert.match(multi.shortBody, /Arcturus Tweaks and I Have a Cheap DAC/);
});

test("clearing a test toast leaves real update and mod tray entries alone", () => {
  const ordinary = { id: "real", kind: "update", tag: "v0.1.1" };
  const notices = [ordinary, { id: "pc", kind: "mod" }, { ...ordinary, id: "preview", preview: true }];
  const removed = [];
  const store = {
    m_rgNotificationTray: notices.map(n => ({ notifications: [{ __corniceNotif: n }] })),
    RemoveGroupFromTray(group) { removed.push(group.notifications[0].__corniceNotif.id); },
  };
  const code = source.slice(source.indexOf("  function removeCorniceNotifsFromTray"),
    source.indexOf("  function UpdateConfirmModal"));
  const clear = vm.runInNewContext(code + "\nremoveCorniceNotifsFromTray", {
    window: { NotificationStore: store }, activeNotifIds: new Set(),
  });
  clear(() => true, true);
  assert.deepEqual(removed, ["preview"]);
  clear(() => true);
  assert.deepEqual(removed, ["preview", "real", "pc"]);
});
