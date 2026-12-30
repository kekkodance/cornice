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
  for (const id of ["rechargeables", "laser-first", "passtrue", "slo", "fixdacsleep", "cheapdac", "arcturus-tweaks", "fresh-paint"]) {
    modules[id] = { installed: true, enabled: true, active: true };
  }
  modules["laser-first"].preferGamepadMode = false;
  modules["laser-first"].appliedLive = true;
  modules["laser-first"].vrserverRunning = true;
  modules["arcturus-tweaks"].appInstalled = true;
  modules["arcturus-tweaks"].loadedInCc = true;
  modules["fresh-paint"].cssServed = 2;
  modules["fresh-paint"].jsServed = 2;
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
  assert.equal(mods.children.length, 8);
  assert.deepEqual(mods.children.slice(0, 2).map(r => r.key), ["rechargeables", "laser-first"]);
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
  assert.equal(ui.actions.length, 8);
  assert.equal(ui.dialogs.length, 0);
});

test("B button returns one page back from Advanced even when focus is on Settings root or sidebar, without hijacking overlays or hidden tabs", () => {
  const ui = settings();
  const doc = ui.node.ownerDocument;
  const overlays = [];
  let visible = true;
  const sidebarItem = { id: "sidebar-cornice", contains: () => false, closest: () => null };
  const settingsRoot = { contains: t => t === sidebarItem || t === ui.node || t === settingsRoot };
  const contentCol = { parentElement: settingsRoot };
  const appRoot = { contains: t => t === ui.node || t === settingsRoot || t === sidebarItem, closest: () => null };
  const qamPanel = { contains: () => false, closest: () => null };
  const searchInput = { contains: () => false, closest: sel => sel.includes("input") ? searchInput : null };

  ui.node.isConnected = true;
  ui.node.getClientRects = () => (visible ? [{ width: 800, height: 600 }] : []);
  ui.node.closest = sel => (sel === ".DialogContentTransition" ? contentCol : null);
  doc.querySelectorAll = () => overlays;

  const openLaserFirstAdvanced = () => {
    const mods = ui.sections()[1].children;
    const lf = mods.find(r => r.key === "laser-first");
    lf.children[0].children[0].onClick();
    assert.equal(ui.sections()[0].label, "Laser First");
  };
  const fireDocCancel = (target) => {
    const ev = new Event("vgp_oncancel", { cancelable: true });
    Object.defineProperty(ev, "target", { value: target });
    doc.dispatchEvent(ev);
    return ev;
  };

  // 1. VR laser B / bottom (B) Back dispatches vgp_oncancel on app root (ancestor of node)
  openLaserFirstAdvanced();
  let ev = fireDocCancel(appRoot);
  assert.equal(ev.defaultPrevented, true);
  assert.equal(ui.sections()[1].label, "Mods");

  // 2. Sidebar-focused B dispatches vgp_oncancel inside PagedSettingsDialog
  openLaserFirstAdvanced();
  ev = fireDocCancel(sidebarItem);
  assert.equal(ev.defaultPrevented, true);
  assert.equal(ui.sections()[1].label, "Mods");

  // 3. Open dropdown ([role="option"]) or modal must NOT be hijacked
  openLaserFirstAdvanced();
  const dropdownOpt = { isConnected: true, getClientRects: () => [{ width: 200, height: 32 }], contains: () => false };
  overlays.push(dropdownOpt);
  ev = fireDocCancel(appRoot);
  assert.equal(ev.defaultPrevented, false);
  assert.equal(ui.sections()[0].label, "Laser First");
  overlays.length = 0;

  // 4. Hidden Cornice tab (switched to another Settings section) must NOT hijack B
  visible = false;
  ev = fireDocCancel(appRoot);
  assert.equal(ev.defaultPrevented, false);
  assert.equal(ui.sections()[0].label, "Laser First");
  visible = true;

  // 5. Focused search input or unrelated overlay (QAM / Main Menu) must NOT be hijacked
  ev = fireDocCancel(searchInput);
  assert.equal(ev.defaultPrevented, false);
  ev = fireDocCancel(qamPanel);
  assert.equal(ev.defaultPrevented, false);
  assert.equal(ui.sections()[0].label, "Laser First");

  // 6. Once overlays are gone and tab is visible, B returns cleanly to Cornice overview
  ev = fireDocCancel(appRoot);
  assert.equal(ev.defaultPrevented, true);
  assert.equal(ui.sections()[1].label, "Mods");

  // 7. On the overview page, pressing B is NOT intercepted by Cornice
  ev = fireDocCancel(appRoot);
  assert.equal(ev.defaultPrevented, false);
});

test("restart is explicit, confirmed and names the pending mods", () => {
  const ui = settings();
  const restart = ui.sections()[0].children[1];
  assert.match(restart.description, /Rechargeables, PassTrue, and Fresh Paint/);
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
  assert.equal(row().description, "8 of 8 mods enabled");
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

test("laser first advanced shows live preferGamepadMode diagnostics", () => {
  const ui = settings();
  const row = ui.sections()[1].children.find(r => r.key === "laser-first");
  row.children[0].children[0].onClick();
  const fields = ui.sections()[0].children;
  assert.equal(fields[1].label, "Default input mode");
  assert.equal(fields[1].children[0], "Laser pointer");
  assert.equal(fields[2].label, "SteamVR setting");
  assert.equal(fields[2].children[0], "false");
  assert.equal(fields[3].label, "Live sync");
  assert.equal(fields[3].children[0], "Applied live");

  // Enabled offline with preferGamepadMode=false saved to steamvr.vrsettings
  ui.state.modules["laser-first"].vrserverRunning = false;
  ui.state.modules["laser-first"].appliedLive = false;
  assert.equal(ui.sections()[0].children[3].children[0], "Saved to steamvr.vrsettings");

  // Enabled offline but not yet written
  ui.state.modules["laser-first"].preferGamepadMode = true;
  assert.equal(ui.sections()[0].children[3].children[0], "Not applied yet");

  // Disabled stock default (both running and stopped)
  ui.state.modules["laser-first"].enabled = false;
  ui.state.modules["laser-first"].vrserverRunning = true;
  assert.equal(ui.sections()[0].children[1].children[0], "Gamepad (stock)");
  assert.equal(ui.sections()[0].children[2].children[0], "true (stock default)");
  assert.equal(ui.sections()[0].children[3].children[0], "Stock default");

  // Disabled just reverted live
  ui.state.modules["laser-first"].appliedLive = true;
  assert.equal(ui.sections()[0].children[3].children[0], "Reverted live");
});

test("fresh paint advanced shows vrserver hook and injected asset diagnostics", () => {
  const ui = settings();
  ui.state.modules["fresh-paint"].loadedInVrserver = true;
  const row = ui.sections()[1].children.find(r => r.key === "fresh-paint");
  row.children[0].children[0].onClick();
  const fields = ui.sections()[0].children;
  assert.equal(fields[1].label, "SteamVR server hook");
  assert.equal(fields[1].children[0], "Loaded");
  assert.equal(fields[2].label, "Assets injected");
  assert.equal(fields[2].children[0], "2 / 2");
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
    assert.equal(ui.sections().find(s => s.label === "Mods").children.length, 8);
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

// Model the Steam side of navigation with a local OpenVR property store.
test("Fresh Paint routes Back and Search only from active VR Settings", async () => {
  const values = new Map(), subscriptions = new Map(), calls = [];
  const paths = {
    SetStringPathProperty(key, value) {
      values.set(key, value);
      return subscriptions.get(key)?.(value);
    },
    GetStringPathProperty: key => values.get(key),
    RegisterForPathPropertyChange(key, callback) {
      subscriptions.set(key, callback);
      return { unregister: () => subscriptions.delete(key) };
    },
  };
  const action = { active: true, icon: { enum: 21 } };
  let headerInput = null;
  const input = {
    isConnected: true, placeholder: "Find games", closest: () => ({ innerText: "14:26" }),
    getBoundingClientRect: () => ({ width: 440 }),
    focus: () => calls.push("focus"), click: () => calls.push("click"),
  };
  const localized = {
    "#ActionButtonLabelBack": "Indietro",
    "#ActionButtonLabelSelect": "Seleziona",
    "#SearchPlaceholder": "Cerca giochi o profili...",
  };
  const window = {
    LocalizationManager: { LocalizeString: key => localized[key] || key },
    SteamClient: { OpenVR: { PathProperties: paths, VROverlay: {
      SwitchToDashboardOverlay(key) { calls.push(key); action.active = false; },
    } } },
    vrFrameStore: { activeFrame: { isVisible: true, actionDefinitions: [action] } },
    SteamUIStore: { WindowStore: { VRGamepadUIMainWindowInstance: {
      BrowserWindow: { document: { querySelector: () => headerInput } },
    } } },
  };
  const code = source.slice(source.indexOf("  function connectFreshPaint()"),
    source.indexOf("  function getModalOwnerWindow"));
  const sync = vm.runInNewContext(code + "\nsyncFreshPaint", {
    window, LOG: "", console, clearTimeout, setTimeout: fn => fn(),
  });
  const state = { modules: { "fresh-paint": { loadedInVrserver: true } } };
  sync(state);
  sync(state);
  const base = "/cornice/fresh_paint/";
  const send = (intent, time = Date.now()) =>
    paths.SetStringPathProperty(base + "request", intent + ":" + time);
  assert.equal(subscriptions.size, 1);
  // Cold boot before #header mounts still publishes localized Back, Select, and Search.
  assert.deepEqual(JSON.parse(values.get(base + "labels")), {
    search: "Cerca giochi o profili...",
    back: "Indietro",
    select: "Seleziona",
  });
  headerInput = input;
  await send("ready");
  // Mounted #header with unrelated text must not overwrite the localized Back label.
  assert.deepEqual(JSON.parse(values.get(base + "labels")), {
    search: input.placeholder,
    back: "Indietro",
    select: "Seleziona",
  });
  await send("back", Date.now() - 30000);
  await send("unknown");
  assert.deepEqual(calls, []);
  await send("back");
  await send("search");
  assert.deepEqual(calls, ["valve.steam.gamepadui.main"]);
  action.active = true;
  await send("search", Date.now() + 1);
  assert.deepEqual(calls.slice(1), ["valve.steam.gamepadui.main", "focus", "click"]);
  sync({});
  assert.equal(subscriptions.size, 0);
  assert.equal(values.get(base + "labels"), "");
});

test("Fresh Paint footer wires localized Select hint and clickable Back button", () => {
  const script = fs.readFileSync(path.join(__dirname, "../../modules/fresh-paint/vrsettings-tagger.js"), "utf8");
  const sent = [];
  const makeEl = tag => {
    const el = {
      tagName: tag.toUpperCase(),
      className: "",
      textContent: "",
      attrs: {},
      children: [],
      listeners: {},
      hidden: false,
      setAttribute(k, v) { this.attrs[k] = v; },
      removeAttribute(k) { delete this.attrs[k]; },
      appendChild(c) { this.children.push(c); return c; },
      addEventListener(ev, fn) { this.listeners[ev] = fn; },
      remove() {},
      get firstElementChild() { return this.children[0] || null; },
      get lastElementChild() { return this.children[this.children.length - 1] || null; },
      querySelector(sel) {
        const cls = sel.replace(/^\./, "");
        return this.children.find(c => c.className === cls) || null;
      },
    };
    return el;
  };
  const panel = makeEl("div");
  const root = {
    isConnected: true,
    classList: { contains: c => c === "Overlay" },
    querySelector: sel => sel === ".SettingsMainPanel" ? panel : null,
    querySelectorAll: () => [],
  };
  const labels = JSON.stringify({ back: "Indietro", select: "Seleziona", search: "Cerca..." });
  vm.runInNewContext(script, {
    window: {
      VRHTML: {
        VRPathProperties: {
          RegisterForStringPathPropertyChangedEvents: () => ({ unregister() {} }),
          GetStringPathProperty: () => labels,
          SetStringPathProperty: (k, v) => sent.push([k, v]),
        },
      },
    },
    document: {
      readyState: "complete",
      body: {},
      addEventListener() {},
      createElement: makeEl,
      querySelector: () => root,
    },
    MutationObserver: class { observe() {} },
    requestAnimationFrame: fn => fn(),
  });
  const footer = panel.querySelector(".FreshPaintFooter");
  assert.ok(footer);
  assert.equal(footer.firstElementChild.tagName, "SPAN");
  assert.equal(footer.firstElementChild.attrs["data-vr-button"], "A");
  assert.equal(footer.firstElementChild.textContent, "Seleziona");
  assert.equal(footer.lastElementChild.tagName, "BUTTON");
  assert.equal(footer.lastElementChild.attrs["data-vr-button"], "B");
  assert.equal(footer.lastElementChild.textContent, "Indietro");
  footer.lastElementChild.listeners.click();
  assert.ok(sent.some(([k, v]) => k === "/cornice/fresh_paint/request" && /^back:\d{13}$/.test(v)));
});

test("Fresh Paint ignores unrelated dashboard and scroll mutations", () => {
  const script = fs.readFileSync(path.join(__dirname, "../../modules/fresh-paint/vrsettings-tagger.js"), "utf8");
  const frames = [];
  let observe;
  const root = {
    isConnected: true,
    contains: node => node.inSettings,
    classList: { contains: () => false },
    querySelector: () => null,
    querySelectorAll: () => [],
  };
  vm.runInNewContext(script, {
    window: {},
    document: {
      readyState: "complete", body: {}, addEventListener() {},
      querySelector: () => root.isConnected ? root : null,
    },
    MutationObserver: class {
      constructor(fn) { observe = fn; }
      observe() {}
    },
    requestAnimationFrame: fn => frames.push(fn),
  });
  const unrelated = { type: "childList", target: {}, addedNodes: [] };
  const hover = { type: "attributes", target: { inSettings: true, matches: () => false } };
  for (let i = 0; i < 60; i++) observe([unrelated, hover]);
  assert.equal(frames.length, 0);
  const tab = { type: "attributes", target: { inSettings: true, matches: () => true } };
  observe([tab]);
  observe([tab]);
  assert.equal(frames.length, 1);
  frames.shift()();
  root.isConnected = false;
  observe([unrelated]);
  frames.shift()();
  observe([unrelated]);
  assert.equal(frames.length, 0);
  observe([{ type: "childList", addedNodes: [{ nodeType: 1, matches: () => true }] }]);
  assert.equal(frames.length, 1);
});
