/*
 * inject.js - Cornice native SteamOS Settings section, inline Controller Battery
 * Chemistry row, and native SteamOS update notification/modal injector.
 *
 * Supports both Webpack-based SteamUI (window.webpackChunksteamui) and
 * Vite/ESM-based SteamUI (<script type="module"> / <link rel="modulepreload">).
 * Uses zero hardcoded module IDs, chunk hashes, or CSS hashes.
 */
(function () {
  "use strict";

  const SCRIPT_ID = "__SCRIPT_ID__";
  const LOG = "[cornice-ui]";

  /* Cleanly retire any still-resident legacy frame-rechargeables injection without needing a Steam restart. */
  try {
    if (typeof window.__frameRechargeablesDispose === "function") {
      window.__frameRechargeablesDispose();
    }
  } catch (_) {}

  if (!window.__corniceStateListeners) {
    window.__corniceStateListeners = new Set();
  }

  function defaultState() {
    return {
      corniceVersion: "0.1.0",
      repo: "kekkodance/cornice",
      rootHelperAvailable: false,
      pendingSteamvrRestart: false,
      pendingReboot: false,
      lastError: null,
      newModules: [],
      modules: {
        rechargeables: {
          installed: false,
          enabled: false,
          loadedInVrserver: false,
          chemistry: "nimh",
          version: "",
        },
        "laser-first": {
          installed: false,
          enabled: false,
          active: false,
          preferGamepadMode: true,
          appliedLive: false,
          vrserverRunning: false,
          version: "",
        },
        passtrue: {
          installed: false,
          enabled: false,
          loadedInVrcompositor: false,
          distortPatched: 0,
          fsharpPatched: 0,
          fallbackCount: 0,
          pcStatus: "idle",
          dismissedPcHosts: [],
          lastNote: "",
          version: "",
          pcCompanionVersion: "",
        },
        slo: {
          installed: false,
          enabled: false,
          active: false,
          mode: "stopped",
          rxReorderRuntime: "unknown",
          ath12kOverrideEnabled: false,
          ath12kRebootNeeded: false,
          qosActive: false,
          mtuProbeActive: false,
          mtuProbesDropped: 0,
          config: {
            routerTeardownWlanap: true,
            dongleSuppressWlan0: true,
            reloadAth12kOnResume: true,
            disableAspmOnStream: 1,
            tagVrlinkUplinkQos: true,
            dropVrlinkMtuProbe: 1,
            regdomTarget: "",
          },
          version: "",
        },
        fixdacsleep: {
          installed: false,
          enabled: false,
          dspServiceActive: false,
          guardMapped: false,
          dspPid: 0,
          partnerPresent: false,
          version: "",
        },
        cheapdac: {
          installed: false,
          enabled: false,
          active: false,
          toneReady: false,
          usbSink: null,
          version: "",
        },
        "arcturus-tweaks": {
          installed: false,
          appInstalled: false,
          enabled: false,
          loadedInCc: false,
          wbEnabled: true,
          ledPreviewEnabled: true,
          wbMode: "auto",
          wbKelvin: 4500,
          wbTamedMin: 3500,
          wbTamedMax: 5500,
          notifSizeEnabled: true,
          notifSizePct: 100,
          liveCctK: null,
          version: "",
        },
        "fresh-paint": {
          installed: false,
          enabled: false,
          loadedInVrserver: false,
          cssServed: 0,
          jsServed: 0,
          version: "",
        },
      },
      update: {
        offer: null,
        status: null,
        checking: false,
        checkError: null,
        showToast: false,
      },
    };
  }

  function offerDisplay(offer) {
    const comps = offer && Array.isArray(offer.components) ? offer.components : [];
    const enabledComps = comps.filter(function (c) {
      return c.enabled;
    });
    const visible = enabledComps.length > 0 ? enabledComps : comps;
    const pre = offer && offer.isPrerelease ? " (pre-release)" : "";
    if (visible.length === 1) {
      const c = visible[0];
      const isCore = c.id === "core";
      const displayName = isCore ? "Cornice" : c.name;
      return {
        visible,
        moduleId: isCore ? "cornice" : c.id,
        notifTitle: displayName + " Update",
        summary: displayName + " v" + c.toVersion + " is available",
        shortLabel: displayName + " v" + c.toVersion + " available",
        modalTitle: "Update " + displayName + " (v" + c.toVersion + pre + ")?",
        progressTitle: "Updating " + displayName,
      };
    }
    if (visible.length > 1) {
      const names = visible.map(function (c) {
        return c.id === "core" ? "Cornice" : c.name;
      });
      return {
        visible,
        moduleId: "cornice",
        notifTitle: "Cornice Updates",
        summary: "Updates available (" + names.join(", ") + ")",
        shortLabel: visible.length + " updates available",
        modalTitle: "Install " + visible.length + " Cornice Updates" + pre + "?",
        progressTitle: "Updating Cornice",
      };
    }
    const tag = offer && offer.tag ? offer.tag : "Update";
    return {
      visible,
      moduleId: "cornice",
      notifTitle: "Cornice Update",
      summary: tag + " is available",
      shortLabel: "Update " + tag + " available",
      modalTitle: "Update Cornice (" + tag + pre + ")?",
      progressTitle: "Updating Cornice",
    };
  }

  if (window.__corniceInstalled) {
    if (window.__corniceScriptId === SCRIPT_ID) {
      return "ready";
    }
    if (typeof window.__corniceDispose !== "function") {
      return "legacy";
    }
    try {
      window.__corniceDispose();
    } catch (_) {}
  }

  window.__corniceState = window.__corniceState || defaultState();
  window.__corniceInstalled = true;
  window.__corniceScriptId = SCRIPT_ID;

  const instanceId = Symbol("cornice");
  let disposed = false;
  let installRetryTimer = null;
  const notifRetryTimers = new Map();
  let activeModalMountGuard = null;
  let activeModalToken = null;
  let wpReq = null;
  let ReactMod = null;

  /* Dynamically discovered native SteamUI components */
  let DropdownItemComp = null;
  let ToggleFieldComp = null;
  let ToggleControlComp = null;
  let ButtonControlComp = null;
  let ButtonItemComp = null;
  let StatusFieldComp = null;
  let SectionComp = null;
  let ConfirmModalComp = null;
  let ShowModalFn = null;
  let SafeBoundaryComp = null;

  let esmScanPromise = null;
  let esmScanPending = false;
  let esmScanPendingControlsOnly = true;
  let jsxHooked = false;
  let installed = false;
  let perfObs = null;
  const activeNotifIds = new Set();
  const renderedNotifKeys = new Set();
  let remoteDevices = [];
  let remoteDevicesSub = null;
  let cachedLogonSessions = null;
  let cachedLogonAt = 0;
  let logonFetchInFlight = null;
  const passtrueSeenActiveHosts = new Set();
  const passtrueNotifiedHosts = new Set();
  let passtrueCheckInFlight = false;

  const patchedJsxMods = new WeakSet();
  const patchedEntries = [];
  const checkedFns = new WeakSet();
  const wrappedMap = new WeakMap();
  const knownEsmUrls = new Set();
  const scannedEsmUrls = new Set();
  const failedEsmCounts = new Map();
  const controlsWaiters = new Set();

  function allControlsFound() {
    return !!(DropdownItemComp && ToggleFieldComp && ButtonItemComp && StatusFieldComp &&
      ToggleControlComp && ButtonControlComp && SectionComp);
  }

  function notifyControlsWaiters() {
    for (const cb of controlsWaiters) {
      try {
        cb();
      } catch (_) {}
    }
    if (allControlsFound()) {
      controlsWaiters.clear();
      maybeDisconnectPerfObserver();
    }
  }

  function sendAction(payloadObj) {
    try {
      if (typeof window.__corniceAction === "function") {
        window.__corniceAction(JSON.stringify(payloadObj));
      } else {
        console.warn(LOG, "Host binding __corniceAction not available");
      }
    } catch (err) {
      console.error(LOG, "Failed to call __corniceAction:", err);
    }
  }

  function dispose() {
    if (disposed) return;
    disposed = true;
    syncFreshPaint({});
    if (installRetryTimer !== null) {
      clearTimeout(installRetryTimer);
      installRetryTimer = null;
    }
    for (const timer of notifRetryTimers.values()) {
      clearTimeout(timer);
    }
    notifRetryTimers.clear();
    if (remoteDevicesSub) {
      try {
        if (typeof remoteDevicesSub.unregister === "function") {
          remoteDevicesSub.unregister();
        }
      } catch (_) {}
      remoteDevicesSub = null;
    }
    if (activeModalMountGuard !== null) {
      clearTimeout(activeModalMountGuard);
      activeModalMountGuard = null;
    }
    if (
      activeModalToken !== null &&
      window.__corniceModalToken === activeModalToken &&
      !window.__corniceModalMounted
    ) {
      window.__corniceModalOpen = false;
      window.__corniceModalToken = null;
    }
    activeModalToken = null;
    if (window.__corniceOpenUpdateModal === openUpdateModal) {
      delete window.__corniceOpenUpdateModal;
    }
    disconnectPerfObserver();
    controlsWaiters.clear();
    removeCorniceNotifsFromTray();
    for (let i = patchedEntries.length - 1; i >= 0; i--) {
      const entry = patchedEntries[i];
      try {
        if (entry.mod[entry.key] === entry.wrapper) {
          setModuleProp(entry.mod, entry.key, entry.original);
        }
      } catch (_) {}
    }
    patchedEntries.length = 0;
    if (window.__corniceDispose === dispose) {
      window.__corniceInstalled = false;
      delete window.__corniceScriptId;
      delete window.__corniceDispose;
    }
  }
  window.__corniceDispose = dispose;

  function disconnectPerfObserver() {
    if (perfObs) {
      try {
        perfObs.disconnect();
      } catch (_) {}
      perfObs = null;
    }
  }

  function maybeDisconnectPerfObserver() {
    if (installed && allControlsFound()) {
      disconnectPerfObserver();
    }
  }

  function isJsModuleUrl(u) {
    const origin = window.location.origin;
    if (!u || !u.startsWith(origin + "/") || u.includes("/localization/")) {
      return false;
    }
    let path = u.slice(origin.length);
    const q = path.indexOf("?");
    if (q !== -1) path = path.slice(0, q);
    const h = path.indexOf("#");
    if (h !== -1) path = path.slice(0, h);
    return path.endsWith(".js") || path.endsWith(".mjs");
  }

  function recordEsmUrl(u) {
    if (isJsModuleUrl(u)) {
      if (!knownEsmUrls.has(u)) {
        knownEsmUrls.add(u);
        return true;
      }
    }
    return false;
  }

  try {
    if (
      typeof performance !== "undefined" &&
      typeof performance.setResourceTimingBufferSize === "function"
    ) {
      performance.setResourceTimingBufferSize(2000);
    }
    if (typeof PerformanceObserver === "function") {
      perfObs = new PerformanceObserver(function (list) {
        if (disposed) return;
        let added = false;
        for (const entry of list.getEntries()) {
          if (recordEsmUrl(entry && entry.name)) {
            added = true;
          }
        }
        if (added && controlsWaiters.size > 0 && !allControlsFound()) {
          triggerEsmScan(true).catch(function () {});
        }
      });
      perfObs.observe({ type: "resource", buffered: true });
    }
  } catch (_) {}

  function captureWebpackRequire() {
    if (wpReq) return wpReq;
    if (typeof window.__corniceWpReq === "function") {
      wpReq = window.__corniceWpReq;
      return wpReq;
    }
    const chunk = window.webpackChunksteamui;
    if (!Array.isArray(chunk) || chunk.push === Array.prototype.push) return null;
    try {
      const chunkId = 999887654 + Math.floor(Math.random() * 1000000);
      chunk.push([
        [chunkId],
        {},
        (req) => {
          wpReq = req;
        },
      ]);
      if (typeof wpReq === "function") {
        window.__corniceWpReq = wpReq;
      }
    } catch (err) {
      console.error(LOG, "Failed to capture webpack require:", err);
    }
    return wpReq;
  }

  function isReactObject(exp) {
    return (
      exp &&
      (typeof exp === "object" || typeof exp === "function") &&
      typeof exp.createElement === "function" &&
      typeof exp.useState === "function" &&
      typeof exp.useEffect === "function"
    );
  }

  function isJsxRuntimeObject(exp) {
    if (!exp || typeof exp !== "object") return false;
    if (typeof exp.jsx === "function" && typeof exp.jsxs === "function") return true;
    if (typeof exp.jsx === "function" && Object.keys(exp).length === 1) return true;
    return false;
  }

  function componentSource(v) {
    let fn = null;
    if (typeof v === "function") {
      fn = v;
    } else if (v && typeof v === "object" && typeof v.render === "function") {
      fn = v.render;
    }
    if (!fn) return "";
    try {
      return Function.prototype.toString.call(fn);
    } catch (_) {
      return "";
    }
  }

  function inspectExportsForControls(exp) {
    if (allControlsFound() || !exp || typeof exp !== "object") return allControlsFound();
    let keys;
    try {
      keys = Object.keys(exp);
    } catch (_) {
      return false;
    }
    let foundAny = false;
    for (const k of keys) {
      if (allControlsFound()) break;
      let v;
      try {
        v = exp[k];
      } catch (_) {
        continue;
      }
      if (!v) continue;
      const src = componentSource(v);
      if (!src) continue;

      if (
        !DropdownItemComp &&
        typeof v === "function" &&
        src.includes("dropDownControlRef") &&
        src.includes("childrenContainerWidth") &&
        src.includes("bottomSeparator")
      ) {
        DropdownItemComp = v;
        foundAny = true;
        console.log(LOG, "Found native DropdownItem");
      } else if (
        !ToggleFieldComp &&
        typeof v === "object" &&
        typeof v.render === "function" &&
        src.includes("ToggleField") &&
        src.length < 300
      ) {
        ToggleFieldComp = v;
        foundAny = true;
        console.log(LOG, "Found native ToggleField");
      } else if (
        !ToggleControlComp &&
        typeof v === "function" &&
        src.includes("ToggleControl") && src.length < 200
      ) {
        ToggleControlComp = v;
        foundAny = true;
      } else if (
        !ButtonControlComp &&
        typeof v.render === "function" &&
        src.includes("accessibilityNameOrder") &&
        src.includes("fieldChildren") &&
        src.includes("fieldClassName") &&
        !src.includes("childrenLayout")
      ) {
        ButtonControlComp = v;
        foundAny = true;
      } else if (
        !ButtonItemComp &&
        typeof v === "object" &&
        typeof v.render === "function" &&
        src.includes("accessibilityNameOrder") &&
        src.includes("fieldClassName") &&
        src.includes("childrenLayout") &&
        src.includes("bottomSeparator")
      ) {
        ButtonItemComp = v;
        foundAny = true;
        console.log(LOG, "Found native ButtonItem");
      } else if (
        !StatusFieldComp &&
        src.includes("spacingBetweenLabelAndChild") &&
        src.includes("iconLocation") &&
        src.includes("transparentBackground") &&
        src.includes("childrenLayout") &&
        !src.includes("inputClassName")
      ) {
        StatusFieldComp = v;
        foundAny = true;
        console.log(LOG, "Found native status field");
      } else if (
        !SectionComp &&
        typeof v === "function" &&
        src.includes("DialogSettingsSection") &&
        src.includes("labelId")
      ) {
        SectionComp = v;
        foundAny = true;
        console.log(LOG, "Found native DialogSettingsSection");
      }
    }
    if (foundAny) {
      notifyControlsWaiters();
    }
    return allControlsFound();
  }

  function iterWebpackCachedExports(req) {
    const out = [];
    if (!req.c) return out;
    for (const mod of Object.values(req.c)) {
      const exp = mod && mod.exports;
      if (exp && (typeof exp === "object" || typeof exp === "function")) {
        out.push(exp);
      }
    }
    return out;
  }

  function iterWebpackFactoryExports(req, factoryMatcher) {
    const out = [];
    if (!req.m) return out;
    for (const [id, factory] of Object.entries(req.m)) {
      if (req.c && Object.prototype.hasOwnProperty.call(req.c, id)) continue;
      if (typeof factory !== "function") continue;
      let src = "";
      try {
        src = Function.prototype.toString.call(factory);
      } catch (_) {
        continue;
      }
      if (!factoryMatcher(src)) continue;
      try {
        const exp = req(id);
        if (exp && (typeof exp === "object" || typeof exp === "function")) {
          out.push(exp);
        }
      } catch (_) {}
    }
    return out;
  }

  function setModuleProp(obj, key, val) {
    try {
      const desc = Object.getOwnPropertyDescriptor(obj, key);
      if (desc && !desc.writable && !desc.set) {
        if (!desc.configurable) return false;
        Object.defineProperty(obj, key, {
          value: val,
          writable: true,
          enumerable: desc.enumerable !== false,
          configurable: true,
        });
        return true;
      }
      obj[key] = val;
      return obj[key] === val;
    } catch (err) {
      console.error(LOG, "Failed to patch jsx-runtime." + key + ":", err);
      return false;
    }
  }

  function patchJsxRuntime(jsxMod) {
    if (disposed || !isJsxRuntimeObject(jsxMod)) return false;
    if (patchedJsxMods.has(jsxMod)) {
      jsxHooked = true;
      return true;
    }

    const origJsx = jsxMod.jsx;
    const origJsxs = jsxMod.jsxs;
    const hasJsxs = typeof origJsxs === "function";
    if (
      origJsx &&
      origJsx.__corniceInstance === instanceId &&
      (!hasJsxs || origJsxs.__corniceInstance === instanceId)
    ) {
      patchedJsxMods.add(jsxMod);
      jsxHooked = true;
      return true;
    }

    function patchedJsx(type, props, key) {
      if (disposed || !ReactMod) {
        if (arguments.length <= 3) return origJsx(type, props, key);
        return origJsx.apply(null, arguments);
      }
      const wrapped = maybeWrapType(type);
      if (arguments.length <= 3) return origJsx(wrapped, props, key);
      const args = Array.prototype.slice.call(arguments);
      args[0] = wrapped;
      return origJsx.apply(null, args);
    }
    patchedJsx.__corniceInstance = instanceId;

    const jsxOk = setModuleProp(jsxMod, "jsx", patchedJsx);
    let ok = jsxOk;
    if (hasJsxs) {
      function patchedJsxs(type, props, key) {
        if (disposed || !ReactMod) {
          if (arguments.length <= 3) return origJsxs(type, props, key);
          return origJsxs.apply(null, arguments);
        }
        const wrapped = maybeWrapType(type);
        if (arguments.length <= 3) return origJsxs(wrapped, props, key);
        const args = Array.prototype.slice.call(arguments);
        args[0] = wrapped;
        return origJsxs.apply(null, args);
      }
      patchedJsxs.__corniceInstance = instanceId;
      const jsxsOk = setModuleProp(jsxMod, "jsxs", patchedJsxs);
      ok = jsxOk && jsxsOk;
      if (ok) {
        patchedEntries.push({ mod: jsxMod, key: "jsx", wrapper: patchedJsx, original: origJsx });
        patchedEntries.push({ mod: jsxMod, key: "jsxs", wrapper: patchedJsxs, original: origJsxs });
      } else {
        if (jsxOk && jsxMod.jsx === patchedJsx) setModuleProp(jsxMod, "jsx", origJsx);
        if (jsxsOk && jsxMod.jsxs === patchedJsxs) setModuleProp(jsxMod, "jsxs", origJsxs);
      }
    } else if (ok) {
      patchedEntries.push({ mod: jsxMod, key: "jsx", wrapper: patchedJsx, original: origJsx });
    }

    if (ok) {
      patchedJsxMods.add(jsxMod);
      jsxHooked = true;
      console.log(LOG, "Installed jsx-runtime hook");
    }
    return ok;
  }

  function tryWebpackHook() {
    const req = captureWebpackRequire();
    if (!req || (!req.c && !req.m)) return false;

    const inspectList = function (list) {
      for (const exp of list) {
        if (!ReactMod && isReactObject(exp)) ReactMod = exp;
        if (isJsxRuntimeObject(exp)) patchJsxRuntime(exp);
        inspectExportsForControls(exp);
      }
    };

    inspectList(iterWebpackCachedExports(req));
    if (!(ReactMod && jsxHooked) && req.m) {
      inspectList(
        iterWebpackFactoryExports(req, function (src) {
          const isReact =
            src.includes(".createElement=") &&
            src.includes(".useState=") &&
            src.includes(".useEffect=");
          const isJsx =
            (src.includes(".jsx=") && src.includes(".jsxs=")) ||
            (src.includes("jsx:") && src.includes("jsxs:"));
          return isReact || isJsx;
        })
      );
    }
    if (ReactMod && jsxHooked) {
      maybeDisconnectPerfObserver();
      return true;
    }
    return false;
  }

  function findControlsSync() {
    if (allControlsFound()) return true;
    const req = captureWebpackRequire();
    if (req && (req.c || req.m)) {
      for (const exp of iterWebpackCachedExports(req)) {
        if (inspectExportsForControls(exp)) return true;
      }
      if (req.m) {
        const candidates = iterWebpackFactoryExports(req, function (src) {
          return (
            src.includes("dropDownControlRef") ||
            src.includes("DialogSettingsSection") ||
            src.includes("accessibilityNameOrder")
          );
        });
        for (const exp of candidates) {
          if (inspectExportsForControls(exp)) return true;
        }
      }
    }
    return allControlsFound();
  }

  function collectEsmUrls() {
    try {
      for (const node of document.querySelectorAll('script[type="module"][src]')) {
        recordEsmUrl(node.src);
      }
    } catch (_) {}
    try {
      for (const entry of performance.getEntriesByType("resource")) {
        recordEsmUrl(entry && entry.name);
      }
    } catch (_) {}
    try {
      for (const node of document.querySelectorAll('link[rel="modulepreload"][href]')) {
        recordEsmUrl(node.href);
      }
    } catch (_) {}
    return Array.from(knownEsmUrls);
  }

  async function scanEsmModules(wantControlsOnly) {
    if (disposed) return false;
    const urls = collectEsmUrls();

    for (const url of urls) {
      if (disposed) return false;
      if (wantControlsOnly ? allControlsFound() : ReactMod && jsxHooked) break;
      if (scannedEsmUrls.has(url)) continue;

      let mod;
      try {
        mod = await import(url);
      } catch (_) {
        const fails = (failedEsmCounts.get(url) || 0) + 1;
        failedEsmCounts.set(url, fails);
        if (fails >= 2) scannedEsmUrls.add(url);
        continue;
      }
      if (disposed) return false;
      if (!mod || typeof mod !== "object") {
        scannedEsmUrls.add(url);
        continue;
      }

      try {
        if (!ReactMod && isReactObject(mod)) ReactMod = mod;
        inspectExportsForControls(mod);
        if (mod.default) inspectExportsForControls(mod.default);
      } catch (_) {}

      let keys;
      try {
        keys = Object.keys(mod);
      } catch (_) {
        scannedEsmUrls.add(url);
        continue;
      }
      let finishedKeys = true;
      for (const k of keys) {
        if (wantControlsOnly ? allControlsFound() : ReactMod && jsxHooked) {
          finishedKeys = false;
          break;
        }
        let exp;
        try {
          exp = mod[k];
        } catch (_) {
          continue;
        }
        if (typeof exp === "function") {
          let src = "";
          try {
            src = Function.prototype.toString.call(exp);
          } catch (_) {
            continue;
          }
          if (src.includes("={exports:{}}).exports,")) {
            let cjs;
            try {
              cjs = exp();
            } catch (_) {
              continue;
            }
            if (!ReactMod && isReactObject(cjs)) ReactMod = cjs;
            if (isJsxRuntimeObject(cjs)) patchJsxRuntime(cjs);
            inspectExportsForControls(cjs);
          }
        } else if (exp && typeof exp === "object") {
          if (!ReactMod && isReactObject(exp)) ReactMod = exp;
          if (isJsxRuntimeObject(exp)) patchJsxRuntime(exp);
          inspectExportsForControls(exp);
        }
      }
      if (finishedKeys || allControlsFound()) {
        scannedEsmUrls.add(url);
      }
    }

    return !!(ReactMod && jsxHooked);
  }

  function triggerEsmScan(wantControlsOnly) {
    if (disposed) return Promise.resolve(false);
    if (esmScanPromise) {
      esmScanPending = true;
      if (!wantControlsOnly) esmScanPendingControlsOnly = false;
      return esmScanPromise;
    }
    esmScanPromise = scanEsmModules(wantControlsOnly).finally(function () {
      esmScanPromise = null;
      if (!disposed && esmScanPending) {
        const nextControlsOnly = esmScanPendingControlsOnly;
        esmScanPending = false;
        esmScanPendingControlsOnly = true;
        if (nextControlsOnly ? !allControlsFound() : !(ReactMod && jsxHooked)) {
          triggerEsmScan(nextControlsOnly);
        }
      }
    });
    return esmScanPromise;
  }

  function getSafeBoundary() {
    if (SafeBoundaryComp || !ReactMod || typeof ReactMod.Component !== "function") {
      return SafeBoundaryComp;
    }
    SafeBoundaryComp = class CorniceErrorBoundary extends ReactMod.Component {
      constructor(props) {
        super(props);
        this.state = { failed: false };
      }
      static getDerivedStateFromError() {
        return { failed: true };
      }
      componentDidCatch(err) {
        console.error(LOG, "UI render error (isolated):", err);
      }
      render() {
        return this.state.failed ? null : this.props.children;
      }
    };
    return SafeBoundaryComp;
  }

  function useCorniceState() {
    const tuple = ReactMod.useState(function () {
      return window.__corniceState;
    });
    const state = tuple[0];
    const setState = tuple[1];
    ReactMod.useEffect(function () {
      const listener = function (next) {
        setState(next);
      };
      window.__corniceStateListeners.add(listener);
      setState(window.__corniceState);
      return function () {
        window.__corniceStateListeners.delete(listener);
      };
    }, []);
    return state;
  }

  function useNativeControls() {
    const tickTuple = ReactMod.useState(0);
    const setTick = tickTuple[1];
    ReactMod.useEffect(function () {
      if (findControlsSync()) {
        setTick(function (n) {
          return n + 1;
        });
        return;
      }
      const onFound = function () {
        setTick(function (n) {
          return n + 1;
        });
      };
      controlsWaiters.add(onFound);
      triggerEsmScan(true).catch(function () {});
      return function () {
        controlsWaiters.delete(onFound);
      };
    }, []);
    return {
      DropdownItem: DropdownItemComp,
      ToggleField: ToggleFieldComp,
      ToggleControl: ToggleControlComp,
      ButtonControl: ButtonControlComp,
      Field: StatusFieldComp,
      ButtonItem: ButtonItemComp,
      Section: SectionComp,
    };
  }

  /* ---- SVG Icons (using Valve Steam Frame svr_vr_link.svg & svr_settings.svg paths) ---- */

  const FRAME_HMD_PATH =
    "M623.046 487.106C685.758 492.327 747.88 503.29 808.537 519.89C833.086 528.427 854.245 543.98 869.101 564.406C883.956 584.832 891.779 609.128 891.491 633.95L967.111 653.4V797.476L891.238 815.725C889.086 846.535 878.162 876.212 859.632 901.587C841.102 926.962 815.662 947.083 786.028 959.801L710.155 990.297C694.741 996.297 677.647 997.191 661.633 992.834C645.618 988.477 631.617 979.124 621.889 966.284C610.104 949.258 593.665 935.594 574.331 926.754C554.997 917.914 533.495 914.23 512.126 916.098C490.862 914.034 469.405 917.476 450.035 926.058C430.664 934.641 414.104 948.044 402.111 964.844C392.383 977.684 378.381 987.037 362.367 991.393C346.352 995.75 329.259 994.856 313.845 988.856L237.972 958.36C208.338 945.642 182.897 925.521 164.367 900.146C145.837 874.771 134.913 845.094 132.762 814.285L56.8889 796.035V651.959L132.762 633.95C132.474 609.128 140.296 584.832 155.152 564.406C170.008 543.98 191.167 528.427 215.716 519.89C276.29 503.313 338.324 492.357 400.949 487.127C474.98 480.95 549.02 480.94 623.046 487.106Z";

  const FRAME_HMD_NOTCHED_PATH =
    "M512 625.778C574.838 625.778 625.778 574.838 625.778 512C625.778 503.449 624.834 495.118 623.046 487.106C685.758 492.327 747.88 503.29 808.537 519.89C833.086 528.427 854.245 543.98 869.101 564.406C883.956 584.832 891.779 609.128 891.491 633.95L967.111 653.4V797.476L891.238 815.725C889.086 846.535 878.162 876.212 859.632 901.587C841.102 926.962 815.662 947.083 786.028 959.801L710.155 990.297C694.741 996.297 677.647 997.191 661.633 992.834C645.618 988.477 631.617 979.124 621.889 966.284C610.104 949.258 593.665 935.594 574.331 926.754C554.997 917.914 533.495 914.23 512.126 916.098C490.862 914.034 469.405 917.476 450.035 926.058C430.664 934.641 414.104 948.044 402.111 964.844C392.383 977.684 378.381 987.037 362.367 991.393C346.352 995.75 329.259 994.856 313.845 988.856L237.972 958.36C208.338 945.642 182.897 925.521 164.367 900.146C145.837 874.771 134.913 845.094 132.762 814.285L56.8889 796.035V651.959L132.762 633.95C132.474 609.128 140.296 584.832 155.152 564.406C170.008 543.98 191.167 528.427 215.716 519.89C276.29 503.313 338.324 492.357 400.949 487.127C399.164 495.133 398.222 503.457 398.222 512C398.222 574.838 449.162 625.778 512 625.778Z";

  const POWER_ICON_PATH =
    "M33 18C33.0014 20.7047 32.2715 23.3594 30.8875 25.6832C29.5035 28.0069 27.517 29.9133 25.1382 31.2004C22.7594 32.4875 20.0769 33.1075 17.3746 32.9947C14.6722 32.8819 12.0507 32.0406 9.7874 30.5597C7.52413 29.0789 5.70334 27.0137 4.5178 24.5827C3.33226 22.1517 2.82607 19.4454 3.05281 16.7502C3.27955 14.0551 4.2308 11.4714 5.80584 9.2726C7.38089 7.07385 9.52113 5.34187 12 4.26V8.79C10.0125 10.0834 8.49624 11.9845 7.67712 14.2098C6.85801 16.4351 6.77992 18.8655 7.45451 21.1388C8.12909 23.4121 9.52023 25.4066 11.4206 26.8249C13.3209 28.2433 15.6287 29.0095 18 29.0095C20.3713 29.0095 22.6791 28.2433 24.5794 26.8249C26.4798 25.4066 27.8709 23.4121 28.5455 21.1388C29.2201 18.8655 29.142 16.4351 28.3229 14.2098C27.5038 11.9845 25.9875 10.0834 24 8.79V4.26C26.6738 5.42694 28.9493 7.34824 30.5478 9.78866C32.1463 12.2291 32.9985 15.0827 33 18ZM20 1H16V15H20V1Z";

  const SLO_WIFI_PATH =
    "M505.05 85.394C567.884 84.2972 630.086 98.087 686.57 125.636C743.053 153.185 792.215 193.71 830.035 243.899C839.489 256.446 857.324 258.952 869.87 249.498C882.416 240.044 884.922 222.209 875.468 209.663C832.245 152.304 776.061 105.989 711.508 74.5044C646.955 43.0201 575.868 27.2603 504.058 28.5138C432.247 29.7672 361.753 47.9983 298.339 81.7163C234.924 115.434 180.39 163.682 139.195 222.515C130.185 235.383 133.312 253.119 146.18 262.13C159.049 271.14 176.785 268.013 185.796 255.145C221.841 203.666 269.559 161.449 325.046 131.946C380.534 102.443 442.216 86.4908 505.05 85.394ZM624.223 253.464C587.912 235.754 547.926 226.89 507.532 227.595C467.139 228.3 427.486 238.555 391.815 257.521C356.145 276.487 325.469 303.627 302.297 336.72C293.287 349.588 275.55 352.716 262.682 343.705C249.813 334.695 246.686 316.958 255.696 304.09C284.018 263.642 321.51 230.472 365.108 207.291C408.705 184.11 457.17 171.576 506.539 170.714C555.909 169.853 604.782 180.687 649.161 202.333C693.541 223.978 732.168 255.82 761.884 295.254C771.338 307.8 768.832 325.635 756.286 335.089C743.74 344.544 725.905 342.037 716.451 329.491C692.138 297.227 660.534 271.174 624.223 253.464ZM510.014 369.795C527.967 369.482 545.739 373.422 561.877 381.293C578.015 389.164 592.061 400.743 602.867 415.082C612.321 427.628 630.156 430.135 642.702 420.681C655.248 411.227 657.755 393.392 648.301 380.846C632.092 359.336 611.023 341.968 586.815 330.161C562.608 318.355 535.95 312.445 509.022 312.915C482.093 313.385 455.657 320.222 431.877 332.866C408.097 345.51 387.646 363.603 372.198 385.665C363.188 398.534 366.315 416.27 379.183 425.281C392.052 434.291 409.788 431.164 418.799 418.295C429.098 403.587 442.731 391.525 458.585 383.096C474.438 374.666 492.062 370.108 510.014 369.795Z";

  const RECH_LEFT_CTRL_PATH =
    "M104.789 78.6405H129.852C131.696 78.6405 133.203 77.1359 133.203 75.2934C133.203 73.451 131.696 71.9464 129.852 71.9464H104.789C102.945 71.9464 101.439 73.451 101.439 75.2934C101.439 77.1359 102.945 78.6405 104.789 78.6405ZM132.895 140.351C132.895 126.165 144.453 114.619 158.655 114.619C172.856 114.619 184.414 126.165 184.414 140.351C184.414 154.538 172.856 166.084 158.655 166.084C144.453 166.084 132.895 154.538 132.895 140.351ZM140.201 140.351C140.201 150.526 148.459 158.775 158.644 158.775C168.829 158.775 177.088 150.526 177.088 140.351C177.088 130.177 168.829 121.927 158.644 121.927C148.459 121.927 140.201 130.177 140.201 140.351ZM111.101 179.707C111.101 177.947 109.677 176.524 107.915 176.524C106.152 176.524 104.728 177.947 104.728 179.707C104.728 181.468 106.152 182.891 107.915 182.891C109.677 182.891 111.101 181.468 111.101 179.707ZM158.644 152.634C165.427 152.634 170.94 147.127 170.94 140.351C170.94 133.575 165.427 128.068 158.644 128.068C151.861 128.068 146.349 133.575 146.349 140.351C146.349 147.127 151.861 152.634 158.644 152.634ZM158.573 259.402H158.614C158.614 259.402 162.179 256.659 165.745 255.472C169.311 254.284 178.338 251.684 180.223 249.688C182.119 247.693 182.447 245.533 181.955 242.564C181.473 239.596 177.58 230.845 175.797 224.857C175.735 224.662 175.674 224.458 175.612 224.243C167.856 228.48 159.669 231.838 151.164 234.274C148.798 258.921 157.855 259.402 158.573 259.402ZM166.329 260.17C164.28 261.04 162.149 262.493 161.421 263.046C160.673 263.629 159.751 263.967 158.798 264.008H158.573C157.517 264.008 153.849 263.711 150.724 259.812C146.974 255.144 145.549 247.007 146.441 235.522C137.024 237.825 127.27 239.002 117.321 239.002C90.8851 239.002 65.7406 230.66 44.8893 215.225C45.1762 215.798 45.4631 216.361 45.7295 216.924C68.6403 265.288 88.0469 397 141.656 397C161.155 397 187.959 382.752 181.043 336.538C181.043 336.538 173.245 297.458 166.329 260.17ZM98.4879 124.179C99.2462 124.179 99.8712 123.565 99.8712 122.797V108.723C99.8712 107.966 99.2564 107.341 98.4879 107.341H85.8849C80.8335 107.341 76.7349 103.237 76.7349 98.2008V84.0961C76.7349 83.3387 76.1202 82.7143 75.3517 82.7143H58.2198C57.4615 82.7143 56.8365 83.3284 56.8365 84.0961V98.2008C56.8365 103.247 52.7277 107.341 47.6865 107.341H35.0835C34.3253 107.341 33.7003 107.955 33.7003 108.723V122.797C33.7003 123.555 34.315 124.179 35.0835 124.179H47.6865C52.738 124.179 56.8365 128.283 56.8365 133.319V147.424C56.8365 148.182 57.4513 148.806 58.2198 148.806H75.3517C76.1099 148.806 76.7349 148.192 76.7349 147.424V133.319C76.7349 128.273 80.8437 124.179 85.8849 124.179H98.4879ZM117.321 234.396C52.5228 234.396 0 181.928 0 117.198C0 52.468 52.5228 0 117.321 0C182.119 0 234.641 52.4782 234.641 117.198C234.641 159.645 212.058 196.811 178.235 217.385C176.893 218.204 175.53 218.992 174.157 219.739C167.108 223.659 159.607 226.863 151.759 229.258C150.16 229.76 148.552 230.21 146.933 230.63C137.475 233.086 127.547 234.396 117.321 234.396ZM158.644 108.477C141.021 108.477 126.737 122.746 126.737 140.351C126.737 157.957 141.021 172.225 158.644 172.225C176.268 172.225 190.551 157.957 190.551 140.351C190.551 122.746 176.268 108.477 158.644 108.477ZM111.685 51.2806C111.685 54.3922 114.206 56.9102 117.321 56.9102C120.436 56.9102 122.956 54.3922 122.956 51.2806C122.956 48.169 120.436 45.651 117.321 45.651C114.206 45.651 111.685 48.169 111.685 51.2806ZM95.2911 75.2934C95.2911 80.5341 99.5433 84.7819 104.789 84.7819H129.852C135.098 84.7819 139.35 80.5341 139.35 75.2934C139.35 70.0528 135.098 65.805 129.852 65.805H104.789C99.5433 65.805 95.2911 70.0528 95.2911 75.2934ZM85.8849 130.32H98.4879C102.648 130.32 106.019 126.953 106.019 122.797V108.723C106.019 104.567 102.648 101.2 98.4879 101.2H85.8849C84.225 101.2 82.8827 99.859 82.8827 98.2008V84.0961C82.8827 79.9404 79.5117 76.5729 75.3517 76.5729H58.2198C54.0598 76.5729 50.6887 79.9404 50.6887 84.0961V98.2008C50.6887 99.859 49.3464 101.2 47.6865 101.2H35.0835C30.9235 101.2 27.5524 104.567 27.5524 108.723V122.797C27.5524 126.953 30.9235 130.32 35.0835 130.32H47.6865C49.3464 130.32 50.6887 131.661 50.6887 133.319V147.424C50.6887 151.58 54.0598 154.947 58.2198 154.947H75.3517C79.5117 154.947 82.8827 151.58 82.8827 147.424V133.319C82.8827 131.661 84.225 130.32 85.8849 130.32ZM119.206 184.047C119.206 174.743 111.654 167.21 102.351 167.21C93.0471 167.21 86.2435 174.027 85.5468 182.696L94.5841 186.432C95.3525 185.91 96.2747 185.603 97.2686 185.603C97.3608 185.603 97.4428 185.603 97.535 185.603L101.552 179.789C101.552 179.789 101.552 179.738 101.552 179.707C101.552 176.207 104.4 173.351 107.915 173.351C111.429 173.351 114.267 176.197 114.267 179.707C114.267 183.218 111.419 186.064 107.915 186.064C107.863 186.064 107.822 186.064 107.771 186.064L102.043 190.148C102.043 190.219 102.043 190.301 102.043 190.373C102.043 193.003 99.9019 195.143 97.2686 195.143C94.9632 195.143 93.0266 193.495 92.586 191.315L86.1206 188.643C88.1186 195.716 94.6251 200.895 102.341 200.895C111.654 200.895 119.196 193.351 119.196 184.057L119.206 184.047ZM99.5536 191.345C98.99 192.686 97.4531 193.321 96.1005 192.768L94.0308 191.918C94.3996 192.686 95.0349 193.321 95.8751 193.669C97.699 194.426 99.7995 193.566 100.558 191.745C100.927 190.864 100.927 189.892 100.558 189.012C100.189 188.131 99.5023 187.435 98.6211 187.067C97.74 186.698 96.8075 186.719 95.9776 187.026L98.1191 187.906C99.4613 188.469 100.097 190.004 99.5433 191.356L99.5536 191.345ZM107.904 183.945C110.241 183.945 112.136 182.051 112.136 179.718C112.136 177.384 110.241 175.49 107.904 175.49C105.568 175.49 103.673 177.384 103.673 179.718C103.673 182.051 105.578 183.945 107.904 183.945Z";

  const RECH_RIGHT_CTRL_PATH =
    "M101.439 75.2934C101.439 73.451 102.945 71.9464 104.789 71.9464H129.852C131.696 71.9464 133.203 73.451 133.203 75.2934C133.203 77.1359 131.696 78.6405 129.852 78.6405H104.789C102.945 78.6405 101.439 77.1359 101.439 75.2934ZM140.99 179.707C140.99 177.947 139.566 176.524 137.803 176.524C136.041 176.524 134.617 177.947 134.617 179.707C134.617 181.468 136.041 182.891 137.803 182.891C139.566 182.891 140.99 181.468 140.99 179.707ZM75.9972 127.966C69.2141 127.966 63.7015 133.473 63.7015 140.249C63.7015 147.025 69.2141 152.532 75.9972 152.532C82.7803 152.532 88.2928 147.025 88.2928 140.249C88.2928 133.473 82.7803 127.966 75.9972 127.966ZM143.305 124.281C148.009 124.281 151.83 120.463 151.83 115.765C151.83 111.067 148.009 107.249 143.305 107.249C138.602 107.249 134.781 111.067 134.781 115.765C134.781 120.463 138.602 124.281 143.305 124.281ZM167.856 99.7567C172.559 99.7567 176.381 95.9388 176.381 91.2406C176.381 86.5424 172.559 82.7245 167.856 82.7245C163.153 82.7245 159.331 86.5424 159.331 91.2406C159.331 95.9388 163.153 99.7567 167.856 99.7567ZM101.746 140.351C101.746 154.538 90.1884 166.084 75.9869 166.084C61.7855 166.084 50.2276 154.538 50.2276 140.351C50.2276 126.165 61.7855 114.619 75.9869 114.619C90.1884 114.619 101.746 126.165 101.746 140.351ZM94.4406 140.249C94.4406 130.075 86.1821 121.825 75.9972 121.825C65.8123 121.825 57.5537 130.075 57.5537 140.249C57.5537 150.423 65.8123 158.673 75.9972 158.673C86.1821 158.673 94.4406 150.423 94.4406 140.249ZM87.7088 230.63C86.0898 230.21 84.4811 229.76 82.8827 229.258C75.034 226.863 67.5336 223.659 60.4842 219.739C59.1111 218.992 57.7484 218.204 56.4062 217.385C22.583 196.811 0 159.645 0 117.198C0 52.4782 52.533 0 117.321 0C182.108 0 234.641 52.4782 234.641 117.198C234.641 181.918 182.119 234.396 117.321 234.396C107.095 234.396 97.1661 233.086 87.7088 230.63ZM149.095 184.047C149.095 174.743 141.543 167.21 132.239 167.21C122.936 167.21 116.132 174.027 115.435 182.696L124.473 186.432C125.241 185.91 126.163 185.603 127.157 185.603C127.249 185.603 127.331 185.603 127.424 185.603L131.44 179.789C131.44 179.789 131.44 179.738 131.44 179.707C131.44 176.207 134.289 173.351 137.803 173.351C141.318 173.351 144.156 176.197 144.156 179.707C144.156 183.218 141.307 186.064 137.803 186.064C137.752 186.064 137.711 186.064 137.66 186.064L131.932 190.148C131.932 190.219 131.932 190.301 131.932 190.373C131.932 193.003 129.79 195.143 127.157 195.143C124.852 195.143 122.915 193.495 122.475 191.315L116.009 188.643C118.007 195.716 124.514 200.895 132.229 200.895C141.543 200.895 149.084 193.351 149.084 184.057L149.095 184.047ZM129.452 191.345C128.889 192.686 127.352 193.321 125.999 192.768L123.93 191.918C124.298 192.686 124.934 193.321 125.774 193.669C127.598 194.426 129.698 193.566 130.457 191.745C130.825 190.864 130.825 189.892 130.457 189.012C130.088 188.131 129.401 187.435 128.52 187.067C127.639 186.698 126.706 186.719 125.876 187.026L128.018 187.906C129.36 188.469 129.995 190.004 129.442 191.356L129.452 191.345ZM137.803 183.945C140.139 183.945 142.035 182.051 142.035 179.718C142.035 177.384 140.139 175.49 137.803 175.49C135.467 175.49 133.571 177.384 133.571 179.718C133.571 182.051 135.477 183.945 137.803 183.945ZM182.528 140.29C182.528 132.193 175.961 125.632 167.856 125.632C159.751 125.632 153.183 132.193 153.183 140.29C153.183 148.386 159.751 154.947 167.856 154.947C175.961 154.947 182.528 148.386 182.528 140.29ZM192.406 101.098C184.301 101.098 177.733 107.659 177.733 115.755C177.733 123.851 184.301 130.412 192.406 130.412C200.511 130.412 207.079 123.851 207.079 115.755C207.079 107.659 200.511 101.098 192.406 101.098ZM153.173 91.2304C153.173 99.3268 159.741 105.888 167.845 105.888C175.95 105.888 182.518 99.3268 182.518 91.2304C182.518 83.134 175.95 76.5729 167.845 76.5729C159.741 76.5729 153.173 83.134 153.173 91.2304ZM143.305 101.098C135.201 101.098 128.633 107.659 128.633 115.755C128.633 123.851 135.201 130.412 143.305 130.412C151.41 130.412 157.978 123.851 157.978 115.755C157.978 107.659 151.41 101.098 143.305 101.098ZM111.685 51.2806C111.685 54.3922 114.206 56.9102 117.321 56.9102C120.436 56.9102 122.956 54.3922 122.956 51.2806C122.956 48.169 120.436 45.651 117.321 45.651C114.206 45.651 111.685 48.169 111.685 51.2806ZM95.291 75.2934C95.291 80.5341 99.5432 84.7819 104.789 84.7819H129.852C135.098 84.7819 139.35 80.5341 139.35 75.2934C139.35 70.0528 135.098 65.805 129.852 65.805H104.789C99.5432 65.805 95.291 70.0528 95.291 75.2934ZM107.894 140.351C107.894 122.746 93.6106 108.477 75.9869 108.477C58.3632 108.477 44.0797 122.746 44.0797 140.351C44.0797 157.957 58.3632 172.225 75.9869 172.225C93.6106 172.225 107.894 157.957 107.894 140.351ZM117.321 239.002C107.382 239.002 97.6272 237.825 88.2108 235.533C89.092 247.017 87.6678 255.144 83.9176 259.812C80.7924 263.711 77.1243 264.008 76.0791 264.008H75.8435C74.8906 263.967 73.9786 263.629 73.2204 263.056C72.4929 262.504 70.3719 261.04 68.3124 260.17C61.3961 297.458 53.5987 336.538 53.5987 336.538C46.6824 382.742 73.4868 397 92.9856 397C146.584 397 166.001 265.288 188.912 216.924C189.178 216.361 189.455 215.798 189.752 215.225C168.901 230.671 143.756 239.002 117.321 239.002ZM192.406 124.281C197.109 124.281 200.931 120.463 200.931 115.765C200.931 111.067 197.109 107.249 192.406 107.249C187.703 107.249 183.881 111.067 183.881 115.765C183.881 120.463 187.703 124.281 192.406 124.281ZM73.7942 257.887C75.1364 258.716 76.0279 259.402 76.0279 259.402H76.0791C76.7964 259.402 85.8541 258.921 83.477 234.274C74.9725 231.838 66.7857 228.48 59.0292 224.243C58.9678 224.458 58.9063 224.662 58.8448 224.857C57.062 230.845 53.1786 239.596 52.6867 242.564C52.2052 245.533 52.5228 247.693 54.4184 249.688C56.3037 251.684 65.3307 254.284 68.8965 255.472C70.6793 256.065 72.4622 257.048 73.7942 257.887ZM167.856 131.764C163.153 131.764 159.331 135.581 159.331 140.28C159.331 144.978 163.153 148.796 167.856 148.796C172.559 148.796 176.381 144.978 176.381 140.28C176.381 135.581 172.559 131.764 167.856 131.764Z";

  function CorniceSidebarIcon() {
    return ReactMod.createElement(
      "svg",
      {
        xmlns: "http://www.w3.org/2000/svg",
        viewBox: "56 59 400 400",
        fill: "none",
        style: { width: "20px", height: "20px", display: "block" },
      },
      ReactMod.createElement(
        "g",
        { transform: "translate(155.2, 34.4) scale(5.6)" },
        ReactMod.createElement("path", { d: "M34 6H2V11H34V6Z", fill: "currentColor" }),
        ReactMod.createElement("path", { d: "M2 15H9V30H2V15Z", fill: "currentColor" }),
        ReactMod.createElement("path", { d: "M34 15H13V30H34V15Z", fill: "currentColor" })
      ),
      ReactMod.createElement(
        "g",
        { transform: "translate(51.2, 51.2) scale(0.4)" },
        ReactMod.createElement("path", { d: FRAME_HMD_PATH, fill: "currentColor" })
      )
    );
  }

  /* Standard per-module notification logo renderer: Cornice updates use the Cornice logo;
   * any mod-originated notification uses that mod's own logo automatically. */
  let notifLogoSeq = 0;
  function NotifLogo(props) {
    const isToast = !!(props && props.isToast);
    const modId = props && props.moduleId ? props.moduleId : "cornice";
    const uidRef = ReactMod.useRef(null);
    if (uidRef.current === null) uidRef.current = ++notifLogoSeq;
    const sfx = (props?.settings ? "s" : isToast ? "t" : "q") + "-" + uidRef.current;
    const svgStyle = {
      width: "100%",
      height: "100%",
      display: "block",
      boxSizing: "border-box",
      padding: isToast ? "2px 0 2px 4px" : "2px",
    };

    if (modId === "passtrue") {
      const redId = "cornice-pt-red-" + sfx;
      const greenId = "cornice-pt-green-" + sfx;
      const notchId = "cornice-pt-notch-" + sfx;
      return ReactMod.createElement(
        "svg",
        { xmlns: "http://www.w3.org/2000/svg", viewBox: "52 52 408 408", fill: "none", style: svgStyle },
        ReactMod.createElement(
          "defs",
          null,
          ReactMod.createElement(
            "clipPath",
            { id: redId },
            ReactMod.createElement("circle", { cx: "211", cy: "133", r: "68" })
          ),
          ReactMod.createElement(
            "clipPath",
            { id: greenId },
            ReactMod.createElement("circle", { cx: "301", cy: "133", r: "68" })
          ),
          ReactMod.createElement(
            "mask",
            { id: notchId, maskUnits: "userSpaceOnUse", x: "0", y: "0", width: "512", height: "512" },
            ReactMod.createElement("rect", { width: "512", height: "512", fill: "white" }),
            ReactMod.createElement("circle", { cx: "256", cy: "211", r: "91", fill: "black" })
          )
        ),
        ReactMod.createElement(
          "g",
          null,
          ReactMod.createElement("circle", { cx: "211", cy: "133", r: "68", fill: "#FF5656" }),
          ReactMod.createElement("circle", { cx: "301", cy: "133", r: "68", fill: "#59BF40" }),
          ReactMod.createElement("circle", {
            cx: "301",
            cy: "133",
            r: "68",
            clipPath: "url(#" + redId + ")",
            fill: "#FFE459",
          }),
          ReactMod.createElement("circle", { cx: "256", cy: "211", r: "68", fill: "#1A9FFF" }),
          ReactMod.createElement("circle", {
            cx: "256",
            cy: "211",
            r: "68",
            clipPath: "url(#" + redId + ")",
            fill: "#FF77D5",
          }),
          ReactMod.createElement(
            "g",
            { clipPath: "url(#" + greenId + ")" },
            ReactMod.createElement("circle", { cx: "256", cy: "211", r: "68", fill: "#69F5EA" }),
            ReactMod.createElement("circle", {
              cx: "256",
              cy: "211",
              r: "68",
              clipPath: "url(#" + redId + ")",
              fill: "#FFFFFF",
            })
          )
        ),
        ReactMod.createElement(
          "g",
          { mask: "url(#" + notchId + ")" },
          ReactMod.createElement(
            "g",
            { transform: "translate(51.2, 51.2) scale(0.4)" },
            ReactMod.createElement("path", { d: FRAME_HMD_NOTCHED_PATH, fill: "#FFFFFF" })
          )
        )
      );
    }

    if (modId === "slo") {
      return ReactMod.createElement(
        "svg",
        { xmlns: "http://www.w3.org/2000/svg", viewBox: "52 52 408 408", fill: "none", style: svgStyle },
        ReactMod.createElement(
          "g",
          { transform: "translate(51.2, 51.2) scale(0.4)" },
          ReactMod.createElement("path", { d: SLO_WIFI_PATH, fill: "#59BF40" }),
          ReactMod.createElement("circle", { cx: "512", cy: "512", r: "56.889", fill: "#59BF40" }),
          ReactMod.createElement("path", { d: FRAME_HMD_NOTCHED_PATH, fill: "#FFFFFF" })
        )
      );
    }

    if (modId === "fixdacsleep") {
      return ReactMod.createElement(
        "svg",
        { xmlns: "http://www.w3.org/2000/svg", viewBox: "52 52 408 408", fill: "none", style: svgStyle },
        ReactMod.createElement(
          "g",
          { transform: "translate(51.2, 51.2) scale(0.4)" },
          ReactMod.createElement("path", { d: FRAME_HMD_NOTCHED_PATH, fill: "#FFFFFF" })
        ),
        ReactMod.createElement(
          "g",
          { transform: "translate(221.8, 223.7) scale(1.9)" },
          ReactMod.createElement("path", { d: POWER_ICON_PATH, fill: "#1A9FFF" })
        ),
        ReactMod.createElement(
          "g",
          { transform: "translate(161.6, 26.7) scale(5.2)" },
          ReactMod.createElement("path", { d: "M14.16 6L5.11 13.4H1V23.27H5.11L14.15 30.67V6H14.16Z", fill: "#FFFFFF" }),
          ReactMod.createElement("path", {
            fillRule: "evenodd",
            clipRule: "evenodd",
            d: "M19.92 15.89L20.1 16.06C21.38 17.32 21.38 19.35 20.1 20.61L19.92 20.78L17.43 18.33L19.92 15.88V15.89Z",
            fill: "#1A9FFF",
          }),
          ReactMod.createElement("path", {
            fillRule: "evenodd",
            clipRule: "evenodd",
            d: "M24.94 10.96L25.12 11.13C29.17 15.11 29.17 21.56 25.12 25.54L24.94 25.71L21.73 22.56L21.91 22.38C24.17 20.14 24.17 16.52 21.91 14.28L21.73 14.1L24.94 10.95V10.96Z",
            fill: "#1A9FFF",
          }),
          ReactMod.createElement("path", {
            fillRule: "evenodd",
            clipRule: "evenodd",
            d: "M29.96 6.02002L30.14 6.19002C36.96 12.89 36.96 23.76 30.14 30.46L29.96 30.63L26.75 27.48L26.93 27.3C31.96 22.34 31.96 14.3 26.93 9.34002L26.75 9.16002L29.96 6.02002Z",
            fill: "#1A9FFF",
          })
        )
      );
    }

    if (modId === "cheapdac") {
      return ReactMod.createElement(
        "svg",
        { xmlns: "http://www.w3.org/2000/svg", viewBox: "52 52 408 408", fill: "none", style: svgStyle },
        ReactMod.createElement(
          "g",
          { transform: "translate(51.2, 51.2) scale(0.4)" },
          ReactMod.createElement("path", { d: FRAME_HMD_NOTCHED_PATH, fill: "#FFFFFF" })
        ),
        ReactMod.createElement(
          "g",
          { transform: "translate(221.8, 223.7) scale(1.9)" },
          ReactMod.createElement("path", { d: POWER_ICON_PATH, fill: "#59BF40" })
        ),
        ReactMod.createElement(
          "g",
          { transform: "translate(166.5, 26.7) scale(5.2)" },
          ReactMod.createElement("path", { d: "M14.16 6L5.11 13.4H1V23.27H5.11L14.15 30.67V6H14.16Z", fill: "#FFFFFF" }),
          ReactMod.createElement("rect", { x: "24.9", y: "5.8", width: "2.6", height: "25.1", fill: "#59BF40" }),
          ReactMod.createElement("path", {
            d: "M31.3 13.4C31 11 28.9 10.2 26.2 10.2C22.9 10.2 20.6 11.7 20.6 14.1C20.6 16.8 23.1 17.7 26.2 18.35C29.3 19 31.8 19.9 31.8 22.6C31.8 25 29.5 26.5 26.2 26.5C23.5 26.5 21.4 25.7 21.1 23.3",
            stroke: "#59BF40",
            strokeWidth: "3.2",
            strokeLinecap: "butt",
            fill: "none",
          })
        )
      );
    }

    if (modId === "arcturus-tweaks") {
      return ReactMod.createElement(
        "svg",
        { xmlns: "http://www.w3.org/2000/svg", viewBox: "52 52 408 408", fill: "none", style: svgStyle },
        ReactMod.createElement(
          "g",
          { transform: "translate(51.2, 51.2) scale(0.4)" },
          ReactMod.createElement("path", { d: FRAME_HMD_PATH, fill: "#FFFFFF" })
        ),
        ReactMod.createElement("path", {
          d: "M168 322 H344 A28 28 0 0 1 344 378 H292 C288 378 286 380 286 384 V411 C286 415 282 417 278 415 C265 408 247 408 234 415 C230 417 226 415 226 411 V384 C226 380 224 378 220 378 H168 A28 28 0 0 1 168 322 Z",
          fill: "#141C25",
        }),
        ReactMod.createElement("circle", { cx: "170", cy: "350", r: "16", fill: "#FFFFFF" }),
        ReactMod.createElement("circle", { cx: "170", cy: "350", r: "8", fill: "#1A9FFF" }),
        ReactMod.createElement("circle", { cx: "200", cy: "350", r: "4.5", fill: "#FFFFFF" }),
        ReactMod.createElement("circle", { cx: "342", cy: "350", r: "16", fill: "#FFFFFF" }),
        ReactMod.createElement("circle", { cx: "342", cy: "350", r: "8", fill: "#1A9FFF" }),
        ReactMod.createElement("circle", { cx: "312", cy: "350", r: "4.5", fill: "#FFFFFF" }),
        ReactMod.createElement("rect", { x: "146", y: "70", width: "220", height: "16", rx: "8", fill: "#3D4450" }),
        ReactMod.createElement("rect", { x: "146", y: "70", width: "158", height: "16", rx: "8", fill: "#1A9FFF" }),
        ReactMod.createElement("circle", { cx: "304", cy: "78", r: "20", fill: "#FFFFFF" }),
        ReactMod.createElement("rect", { x: "146", y: "122", width: "220", height: "16", rx: "8", fill: "#3D4450" }),
        ReactMod.createElement("rect", { x: "146", y: "122", width: "62", height: "16", rx: "8", fill: "#1A9FFF" }),
        ReactMod.createElement("circle", { cx: "208", cy: "130", r: "20", fill: "#FFFFFF" }),
        ReactMod.createElement("rect", { x: "146", y: "174", width: "220", height: "16", rx: "8", fill: "#3D4450" }),
        ReactMod.createElement("rect", { x: "146", y: "174", width: "128", height: "16", rx: "8", fill: "#1A9FFF" }),
        ReactMod.createElement("circle", { cx: "274", cy: "182", r: "20", fill: "#FFFFFF" })
      );
    }

    if (modId === "fresh-paint") {
      return ReactMod.createElement(
        "svg",
        { xmlns: "http://www.w3.org/2000/svg", viewBox: "44 44 424 424", fill: "none", style: svgStyle },
        ReactMod.createElement(
          "g",
          { transform: "translate(51.2, 51.2) scale(0.4)" },
          ReactMod.createElement("path", { d: FRAME_HMD_PATH, fill: "#FFFFFF" })
        ),
        ReactMod.createElement("path", {
          d: "M158 106 H226 V126 C226 138 208 138 208 126 V118 C208 111 190 111 190 118 V152 C190 165 170 165 170 152 V118 C170 111 158 111 158 118 Z",
          fill: "#1A9FFF",
        }),
        ReactMod.createElement("rect", { x: "134", y: "48", width: "204", height: "66", rx: "20", fill: "#1A9FFF" }),
        ReactMod.createElement("rect", { x: "154", y: "61", width: "136", height: "11", rx: "5.5", fill: "#6AC4FF" }),
        ReactMod.createElement("path", {
          d: "M338 81 H362 C372 81 378 87 378 97 V126 C378 136 372 142 362 142 H270 C260 142 256 146 256 156 V166",
          stroke: "#FFFFFF",
          strokeWidth: "14",
          strokeLinecap: "round",
          strokeLinejoin: "round",
        }),
        ReactMod.createElement("rect", { x: "240", y: "160", width: "32", height: "58", rx: "12", fill: "#FFFFFF" })
      );
    }

    if (modId === "laser-first") {
      const rayId = "cornice-lf-ray-" + sfx;
      const haloId = "cornice-lf-halo-" + sfx;
      return ReactMod.createElement(
        "svg",
        { xmlns: "http://www.w3.org/2000/svg", viewBox: "44 44 424 424", fill: "none", style: svgStyle },
        ReactMod.createElement(
          "defs",
          null,
          ReactMod.createElement(
            "linearGradient",
            { id: rayId, x1: "281", y1: "215", x2: "360", y2: "128", gradientUnits: "userSpaceOnUse" },
            ReactMod.createElement("stop", { offset: "0%", stopColor: "#FFFFFF", stopOpacity: "1" }),
            ReactMod.createElement("stop", { offset: "52%", stopColor: "#EBF5FA", stopOpacity: "0.88" }),
            ReactMod.createElement("stop", { offset: "100%", stopColor: "#6DBAD8", stopOpacity: "0" })
          ),
          ReactMod.createElement(
            "radialGradient",
            { id: haloId, cx: "382", cy: "103", r: "58", gradientUnits: "userSpaceOnUse" },
            ReactMod.createElement("stop", { offset: "72%", stopColor: "#FFFFFF", stopOpacity: "0.22" }),
            ReactMod.createElement("stop", { offset: "100%", stopColor: "#FFFFFF", stopOpacity: "0" })
          )
        ),
        ReactMod.createElement(
          "g",
          { transform: "translate(4, 12)" },
          ReactMod.createElement("circle", { cx: "382", cy: "103", r: "58", fill: "url(#" + haloId + ")" }),
          ReactMod.createElement("polygon", {
            points: "273.5,212.2 284.9,222.5 364.2,131.1 356.2,123.9",
            fill: "url(#" + rayId + ")",
          }),
          ReactMod.createElement("circle", {
            cx: "382",
            cy: "103",
            r: "45",
            fill: "#292D32",
            stroke: "#5A6674",
            strokeWidth: "2.5",
          }),
          ReactMod.createElement("circle", { cx: "382", cy: "103", r: "28", fill: "#6DBAD8" }),
          ReactMod.createElement(
            "g",
            { transform: "rotate(42 184 320) translate(98, 174) scale(0.75)" },
            ReactMod.createElement("path", { d: RECH_RIGHT_CTRL_PATH, fill: "#FFFFFF" })
          )
        )
      );
    }

    if (modId === "rechargeables") {
      return ReactMod.createElement(
        "svg",
        { xmlns: "http://www.w3.org/2000/svg", viewBox: "20 20 472 472", fill: "none", style: svgStyle },
        ReactMod.createElement(
          "g",
          { transform: "translate(168, 14.5) scale(4.2)" },
          ReactMod.createElement("path", { d: "M33 24V12L6 12V24H33Z", fill: "#59BF40" }),
          ReactMod.createElement("path", {
            fillRule: "evenodd",
            clipRule: "evenodd",
            d: "M0 6H39V14H42V22H39V30H0V6ZM3 9H36V27H3V9Z",
            fill: "#FFFFFF",
          }),
          ReactMod.createElement("path", {
            d: "M23.591 13.3334L18.3713 18.8147L16.0198 16.355L14.1665 18.2756L18.3713 22.6667L25.4443 15.254L23.591 13.3334Z",
            fill: "#FFFFFF",
          })
        ),
        ReactMod.createElement(
          "g",
          { transform: "translate(61, 166.5) scale(0.77)" },
          ReactMod.createElement("path", { d: RECH_LEFT_CTRL_PATH, fill: "#FFFFFF" })
        ),
        ReactMod.createElement(
          "g",
          { transform: "translate(270, 166.5) scale(0.77)" },
          ReactMod.createElement("path", { d: RECH_RIGHT_CTRL_PATH, fill: "#FFFFFF" })
        )
      );
    }

    return ReactMod.createElement(
      "svg",
      {
        xmlns: "http://www.w3.org/2000/svg",
        viewBox: "56 59 400 400",
        fill: "none",
        style: svgStyle,
      },
      ReactMod.createElement(
        "g",
        { transform: "translate(155.2, 34.4) scale(5.6)" },
        ReactMod.createElement("path", { d: "M34 6H2V11H34V6Z", fill: "#FFFFFF" }),
        ReactMod.createElement("path", { d: "M2 15H9V30H2V15Z", fill: "#1A9FFF" }),
        ReactMod.createElement("path", { d: "M34 15H13V30H34V15Z", fill: "#FFFFFF" })
      ),
      ReactMod.createElement(
        "g",
        { transform: "translate(51.2, 51.2) scale(0.4)" },
        ReactMod.createElement("path", { d: FRAME_HMD_PATH, fill: "#FFFFFF" })
      )
    );
  }

  function ModNotifTitleIcon(props) {
    return ReactMod.createElement(
      "svg",
      {
        xmlns: "http://www.w3.org/2000/svg",
        viewBox: "0 0 36 36",
        fill: "none",
        className: props && props.className ? props.className : undefined,
      },
      ReactMod.createElement("path", {
        fillRule: "evenodd",
        clipRule: "evenodd",
        d: "M18 3C9.71573 3 3 9.71573 3 18C3 26.2843 9.71573 33 18 33C26.2843 33 33 26.2843 33 18C33 9.71573 26.2843 3 18 3ZM16 10H20V20H16V10ZM16 23H20V27H16V23Z",
        fill: "currentColor",
      })
    );
  }

  function UpdateNotifTitleIcon(props) {
    return ReactMod.createElement(
      "svg",
      {
        xmlns: "http://www.w3.org/2000/svg",
        viewBox: "0 0 36 36",
        fill: "none",
        className: props && props.className ? props.className : undefined,
      },
      ReactMod.createElement("path", {
        fillRule: "evenodd",
        clipRule: "evenodd",
        d: "M29 23V27H7V23H2V32H34V23H29Z",
        fill: "currentColor",
      }),
      ReactMod.createElement("path", {
        d: "M20 14.1716L24.5858 9.58578L27.4142 12.4142L18 21.8284L8.58582 12.4142L11.4142 9.58578L16 14.1715V2H20V14.1716Z",
        fill: "currentColor",
      })
    );
  }

  /* ---- Native ConfirmModal & showModal discovery ---- */

  function isConfirmModalFn(v) {
    const src = componentSource(v);
    return (
      src.includes("strOKButtonText") &&
      src.includes("strCancelButtonText") &&
      src.includes("bAlertDialog") &&
      src.includes("bProgressDialog")
    );
  }

  function isShowModalFn(v) {
    const src = componentSource(v);
    return (
      src.includes("bForcePopOut") &&
      src.includes("bNeverPopOut") &&
      src.includes("Dialog_DefaultWindowTitle")
    );
  }

  function inspectExportsForModalApis(exp) {
    if ((ConfirmModalComp && ShowModalFn) || !exp || typeof exp !== "object") {
      return !!(ConfirmModalComp && ShowModalFn);
    }
    let keys;
    try {
      keys = Object.keys(exp);
    } catch (_) {
      return false;
    }
    for (const k of keys) {
      if (ConfirmModalComp && ShowModalFn) break;
      let v;
      try {
        v = exp[k];
      } catch (_) {
        continue;
      }
      if (!ConfirmModalComp && isConfirmModalFn(v)) {
        ConfirmModalComp = v;
        console.log(LOG, "Found native ConfirmModal");
      } else if (!ShowModalFn && isShowModalFn(v)) {
        ShowModalFn = v;
        console.log(LOG, "Found native showModal");
      }
    }
    return !!(ConfirmModalComp && ShowModalFn);
  }

  async function findModalApisAsync() {
    if (disposed) return false;
    if (ConfirmModalComp && ShowModalFn) return true;

    const req = captureWebpackRequire();
    if (req && (req.c || req.m)) {
      for (const exp of iterWebpackCachedExports(req)) {
        if (inspectExportsForModalApis(exp)) return true;
      }
      if (req.m) {
        const candidates = iterWebpackFactoryExports(req, function (src) {
          return (
            (src.includes("strOKButtonText") && src.includes("bProgressDialog")) ||
            (src.includes("bForcePopOut") && src.includes("Dialog_DefaultWindowTitle"))
          );
        });
        for (const exp of candidates) {
          if (inspectExportsForModalApis(exp)) return true;
        }
      }
    }

    const urls = collectEsmUrls();
    urls.sort(function (a, b) {
      return (a.includes("/dialogs") ? 0 : 1) - (b.includes("/dialogs") ? 0 : 1);
    });
    for (const url of urls) {
      if (disposed) return false;
      if (ConfirmModalComp && ShowModalFn) return true;
      if ((failedEsmCounts.get(url) || 0) >= 2) continue;
      let mod;
      try {
        mod = await import(url);
      } catch (_) {
        failedEsmCounts.set(url, (failedEsmCounts.get(url) || 0) + 1);
        continue;
      }
      if (disposed || !mod || typeof mod !== "object") continue;
      try {
        if (inspectExportsForModalApis(mod)) return true;
        if (mod.default && inspectExportsForModalApis(mod.default)) return true;
      } catch (_) {}
      let keys;
      try {
        keys = Object.keys(mod);
      } catch (_) {
        continue;
      }
      for (const k of keys) {
        if (ConfirmModalComp && ShowModalFn) return true;
        let exp;
        try {
          exp = mod[k];
        } catch (_) {
          continue;
        }
        if (typeof exp === "function") {
          const src = componentSource(exp);
          if (src.includes("={exports:{}}).exports,")) {
            try {
              if (inspectExportsForModalApis(exp())) return true;
            } catch (_) {}
          }
        } else if (exp && typeof exp === "object") {
          if (inspectExportsForModalApis(exp)) return true;
        }
      }
    }
    return !!(ConfirmModalComp && ShowModalFn);
  }

  // The VR settings panel lives in vrwebhelper, outside Steam's main window.
  // Exchange only labels and the two fixed navigation intents via OpenVR.
  function connectFreshPaint() {
    const vr = window.SteamClient?.OpenVR;
    const paths = vr?.PathProperties;
    const overlay = vr?.VROverlay;
    if (!paths?.RegisterForPathPropertyChange || !overlay?.SwitchToDashboardOverlay) return null;
    const base = "/cornice/fresh_paint/";
    let closed = false, lastRequest = "", searchTimer = null;
    const getSearch = () => window.SteamUIStore?.WindowStore?.VRGamepadUIMainWindowInstance
      ?.BrowserWindow?.document?.querySelector("#header input[type=search]");
    function inVRSettings() {
      const frame = window.vrFrameStore?.activeFrame;
      return !closed && frame?.isVisible && frame.actionDefinitions?.some(
        action => action.active && action.icon?.enum === 21
      );
    }
    function focusSearch(attempt) {
      if (closed) return;
      const input = getSearch();
      if (!inVRSettings() && input && input.isConnected && input.getBoundingClientRect().width) {
        input.focus();
        input.click();
      } else if (attempt < 12) {
        searchTimer = setTimeout(() => focusSearch(attempt + 1), 50);
      }
    }
    function localize(key) {
      try {
        const value = window.LocalizationManager?.LocalizeString?.(key);
        if (typeof value === "string" && value && value !== key) return value;
      } catch (_) {}
      return "";
    }
    function publish() {
      const input = getSearch();
      const labels = {
        search: input?.placeholder || localize("#SearchPlaceholder") || "",
        back: localize("#ActionButtonLabelBack") || localize("#Button_Back") || "Back",
        select: localize("#ActionButtonLabelSelect") || "Select",
      };
      paths.SetStringPathProperty(base + "labels", JSON.stringify(labels));
    }
    const sub = paths.RegisterForPathPropertyChange(base + "request", async () => {
      try {
        const value = await paths.GetStringPathProperty(base + "request");
        if (closed || !value || value === lastRequest) return;
        lastRequest = value;
        const match = /^(ready|back|search):(\d{13})$/.exec(value);
        if (!match || Math.abs(Date.now() - Number(match[2])) > 2000) return;
        if (match[1] === "ready") { publish(); return; }
        if (!inVRSettings()) return;
        overlay.SwitchToDashboardOverlay("valve.steam.gamepadui.main");
        clearTimeout(searchTimer);
        if (match[1] === "search") searchTimer = setTimeout(() => focusSearch(0), 80);
      } catch (e) { console.warn(LOG, "VR Settings navigation unavailable", e); }
    });
    publish();
    return () => {
      closed = true;
      clearTimeout(searchTimer);
      sub?.unregister?.();
      paths.SetStringPathProperty(base + "labels", "");
    };
  }

  let disconnectFreshPaint = null;
  function syncFreshPaint(state) {
    try {
      if (state.modules?.["fresh-paint"]?.loadedInVrserver) {
        if (!disconnectFreshPaint) disconnectFreshPaint = connectFreshPaint();
      } else if (disconnectFreshPaint) {
        const disconnect = disconnectFreshPaint;
        disconnectFreshPaint = null;
        disconnect();
      }
    } catch (e) { console.warn(LOG, "Could not sync Fresh Paint navigation", e); }
  }

  function getModalOwnerWindow(ev) {
    const store = window.SteamUIStore;
    return (
      (store &&
        store.WindowStore &&
        store.WindowStore.VRGamepadUIMainWindowInstance &&
        store.WindowStore.VRGamepadUIMainWindowInstance.BrowserWindow) ||
      (store && store.ActiveWindowInstance && store.ActiveWindowInstance.BrowserWindow) ||
      (store &&
        store.WindowStore &&
        store.WindowStore.GamepadUIMainWindowInstance &&
        store.WindowStore.GamepadUIMainWindowInstance.BrowserWindow) ||
      (ev &&
        ev.currentTarget &&
        ev.currentTarget.ownerDocument &&
        ev.currentTarget.ownerDocument.defaultView) ||
      window
    );
  }

  function openSimpleConfirmModal(opts, ev) {
    if (disposed || !ReactMod) return;
    const ownerWindow = getModalOwnerWindow(ev);
    findModalApisAsync().then(function (ok) {
      if (disposed || !ok || !ConfirmModalComp || !ShowModalFn) return;
      const el = ReactMod.createElement(ConfirmModalComp, {
        strTitle: opts.title,
        strDescription: opts.description,
        strOKButtonText: opts.okText || "Confirm",
        strCancelButtonText: opts.cancelText || "Cancel",
        bDestructiveWarning: !!opts.destructive,
        onOK: opts.onOK,
      });
      ShowModalFn(el, ownerWindow, {
        strTitle: opts.title,
        bNeverPopOut: true,
      });
    });
  }

  /* ---- Update confirmation modal + SteamOS Notification tray ---- */

  function describeRestartImpact(restarts) {
    if (!Array.isArray(restarts) || restarts.length === 0) {
      return "No SteamVR restart is required.";
    }
    if (restarts.includes("steamvr")) {
      return "SteamVR will briefly restart to apply driver/shader updates.";
    }
    if (restarts.includes("dsp_service") || restarts.includes("slo") || restarts.includes("cheapdac") || restarts.includes("arcturus")) {
      return "Only the updated background service(s) will restart. SteamVR will stay running.";
    }
    if (restarts.includes("ui")) {
      return "Cornice UI will refresh automatically without restarting SteamVR.";
    }
    return "No SteamVR restart is required.";
  }

  function formatOfferSummary(offer) {
    return offerDisplay(offer).summary;
  }

  function removeCorniceNotifsFromTray(predicate, previews = false) {
    try {
      const store = window.NotificationStore;
      if (
        store &&
        Array.isArray(store.m_rgNotificationTray) &&
        typeof store.RemoveGroupFromTray === "function"
      ) {
        const stale = store.m_rgNotificationTray.filter(function (g) {
          const custom = g && g.notifications && g.notifications[0] && g.notifications[0].__corniceNotif;
          return custom && (!predicate || (!!custom.preview === previews && predicate(custom)));
        });
        for (const g of stale) {
          const custom = g.notifications[0].__corniceNotif;
          store.RemoveGroupFromTray(g);
          if (custom && custom.id) {
            activeNotifIds.delete(custom.id);
          }
        }
      }
    } catch (_) {}
  }

  function removeOurUpdateFromTray(predicate) {
    removeCorniceNotifsFromTray(function (n) {
      return n.kind === "update" && (!predicate || predicate(n));
    });
  }

  function UpdateConfirmModal(props) {
    const offer = props.offer;
    const closeModal = props.closeModal;
    const modalToken = props.modalToken;
    const state = useCorniceState();
    const [stage, setStage] = ReactMod.useState(offer.previewPhase);
    const preview = !!offer.previewPhase;
    const status = preview ? previewUpdateStatus(offer, stage) : state?.update?.status;
    ReactMod.useEffect(() => {
      if (!preview || !status?.next) return;
      const timer = setTimeout(() => setStage(status.next), 2200);
      return () => clearTimeout(timer);
    }, [preview, stage]);
    const statusForTag = status && status.tag === offer.tag ? status : null;

    const requestedTuple = ReactMod.useState(false);
    const requested = requestedTuple[0];
    const setRequested = requestedTuple[1];

    ReactMod.useEffect(
      function () {
        if (statusForTag && statusForTag.phase === "complete") {
          if (!preview) removeOurUpdateFromTray();
          if (typeof closeModal === "function") closeModal();
        }
      },
      [statusForTag && statusForTag.phase, closeModal]
    );

    ReactMod.useEffect(
      function () {
        if (modalToken) window.__corniceModalToken = modalToken;
        window.__corniceModalOpen = true;
        window.__corniceModalMounted = true;
        return function () {
          if (!modalToken || window.__corniceModalToken === modalToken) {
            window.__corniceModalMounted = false;
            window.__corniceModalOpen = false;
            window.__corniceModalToken = null;
          }
        };
      },
      [modalToken]
    );

    if (!ConfirmModalComp) return null;

    const info = offerDisplay(offer);
    const phase = statusForTag ? statusForTag.phase : requested ? "verifying" : "confirm";
    if (phase === "verifying" || phase === "downloading" || phase === "installing") {
      return ReactMod.createElement(ConfirmModalComp, {
        closeModal: closeModal,
        bProgressDialog: true,
        bDisableBackgroundDismiss: true,
        strTitle: info.progressTitle,
        strDescription:
          (statusForTag && statusForTag.message) ||
          "Verifying Ed25519 signature and applying update...",
      });
    }

    if (phase === "error") {
      return ReactMod.createElement(ConfirmModalComp, {
        closeModal: closeModal,
        bAlertDialog: true,
        bDestructiveWarning: true,
        strTitle: "Cornice Update Failed",
        strDescription: (statusForTag && statusForTag.message) || "Update failed.",
        strOKButtonText: "Close",
      });
    }

    const compRows = info.visible.map(function (c) {
      return ReactMod.createElement(
        "div",
        { key: c.id, style: { marginTop: "4px" } },
        "• " + c.name + ": v" + c.fromVersion + " -> v" + c.toVersion + (c.summary ? " (" + c.summary + ")" : "")
      );
    });
    const okLabel =
      Array.isArray(offer.restarts) && offer.restarts.includes("steamvr")
        ? "Update & Restart SteamVR"
        : "Update Now";

    return ReactMod.createElement(ConfirmModalComp, {
      closeModal: closeModal,
      bCloseAfterOK: false,
      strTitle: info.modalTitle,
      strDescription: ReactMod.createElement(
        ReactMod.Fragment,
        null,
        ReactMod.createElement("div", null, "The following components have updates:"),
        compRows,
        ReactMod.createElement(
          "div",
          { style: { marginTop: "10px", opacity: 0.9 } },
          describeRestartImpact(offer.restarts)
        ),
        offer.passtruePcBumped
          ? ReactMod.createElement(
              "div",
              { style: { marginTop: "6px", color: "#ffc82c" } },
              "PassTrue PC companion also updated to v" +
                offer.passtruePcBumped +
                ". Update your Windows PC when convenient."
            )
          : null
      ),
      strOKButtonText: okLabel,
      strCancelButtonText: "Later",
      onOK: function () {
        if (requested) return;
        if (preview) {
          setStage("verifying");
          return;
        }
        setRequested(true);
        sendAction({ action: "apply_update", tag: offer.tag, token: offer.token });
      },
    });
  }

  function openUpdateModal(offer, ev) {
    if (disposed || window.__corniceModalOpen || !ReactMod || !offer) return;
    const modalToken = Symbol("cornice-modal");
    activeModalToken = modalToken;
    window.__corniceModalToken = modalToken;
    window.__corniceModalOpen = true;
    window.__corniceModalMounted = false;
    const ownerWindow = getModalOwnerWindow(ev);
    const clearModalGuard = function () {
      if (activeModalMountGuard !== null) {
        clearTimeout(activeModalMountGuard);
        activeModalMountGuard = null;
      }
    };
    const resetFlags = function () {
      if (activeModalToken === modalToken) activeModalToken = null;
      if (window.__corniceModalToken === modalToken) {
        window.__corniceModalOpen = false;
        window.__corniceModalMounted = false;
        window.__corniceModalToken = null;
      }
    };
    findModalApisAsync()
      .then(function (ok) {
        if (disposed || !ok || !ConfirmModalComp || !ShowModalFn) {
          resetFlags();
          return;
        }
        const modalEl = ReactMod.createElement(UpdateConfirmModal, {
          offer: offer,
          modalToken: modalToken,
        });
        clearModalGuard();
        activeModalMountGuard = setTimeout(function () {
          activeModalMountGuard = null;
          if (
            !disposed &&
            window.__corniceModalToken === modalToken &&
            !window.__corniceModalMounted
          ) {
            resetFlags();
          }
        }, 2000);
        return Promise.resolve(
          ShowModalFn(modalEl, ownerWindow, {
            strTitle: "Update Cornice?",
            bNeverPopOut: true,
            fnOnClose: function () {
              clearModalGuard();
              resetFlags();
            },
          })
        );
      })
      .catch(function (err) {
        clearModalGuard();
        resetFlags();
        console.error(LOG, "Failed to open update modal:", err);
      });
  }
  window.__corniceOpenUpdateModal = openUpdateModal;

  function RenderedCorniceNotification(props) {
    const ackKey = props.ackKey;
    ReactMod.useEffect(
      function () {
        if (disposed || !ackKey || renderedNotifKeys.has(ackKey)) return;
        try {
          if (typeof window.__corniceNotifDispatched === "function") {
            window.__corniceNotifDispatched(ackKey);
            renderedNotifKeys.add(ackKey);
          }
        } catch (_) {}
      },
      [ackKey]
    );
    return props.element;
  }

  function makeWrappedSystemUpdateNotif(OrigSystemUpdateNotif) {
    return function CorniceSystemUpdateWrapper(props) {
      const group = props && props.group;
      const notif = group && group.notifications && group.notifications[0];
      const custom = notif && notif.__corniceNotif;
      if (!custom) {
        return OrigSystemUpdateNotif(props);
      }
      try {
        const origResult = OrigSystemUpdateNotif(props);
        if (!origResult || !ReactMod || typeof ReactMod.cloneElement !== "function") {
          return null;
        }
        const p = origResult.props || {};
        const onActivate = function (ev) {
          if (typeof custom.onActivate === "function") {
            custom.onActivate(ev);
          }
        };
        const TitleIconComp = custom.kind === "update" ? UpdateNotifTitleIcon : ModNotifTitleIcon;
        const ackKey = !custom.preview
          ? (custom.kind === "update" ? custom.tag : custom.ackKey || null)
          : null;
        if (typeof p.title === "string" && typeof p.body === "string") {
          const toastIconClass = p.icon && p.icon.props && p.icon.props.className;
          const element = ReactMod.cloneElement(origResult, {
            logo: ReactMod.createElement(NotifLogo, { moduleId: custom.moduleId, isToast: true }),
            icon: ReactMod.createElement(TitleIconComp, { className: toastIconClass }),
            title: custom.title,
            body: custom.shortBody,
            onActivate: onActivate,
          });
          if (ackKey) {
            return ReactMod.createElement(RenderedCorniceNotification, {
              element: element,
              ackKey: ackKey,
            });
          }
          return element;
        }
        if (Array.isArray(p.children) && p.children.length >= 2) {
          const nextChildren = p.children.slice();
          if (nextChildren[0] && nextChildren[0].props) {
            const hdrIcon = nextChildren[0].props.icon;
            const hdrIconClass = hdrIcon && hdrIcon.props && hdrIcon.props.className;
            nextChildren[0] = ReactMod.cloneElement(nextChildren[0], {
              icon: ReactMod.createElement(TitleIconComp, { className: hdrIconClass }),
              title: custom.title,
            });
          }
          if (nextChildren[1] && nextChildren[1].props) {
            nextChildren[1] = ReactMod.cloneElement(nextChildren[1], {
              children: custom.body,
            });
          }
          const element = ReactMod.cloneElement(origResult, {
            logo: ReactMod.createElement(NotifLogo, { moduleId: custom.moduleId, isToast: false }),
            onActivate: onActivate,
            children: nextChildren,
          });
          if (ackKey) {
            return ReactMod.createElement(RenderedCorniceNotification, {
              element: element,
              ackKey: ackKey,
            });
          }
          return element;
        }
      } catch (err) {
        console.error(LOG, "Failed to customize native notification:", err);
      }
      return null;
    };
  }

  function resolveSystemUpdateType(store) {
    try {
      const proto = Object.getPrototypeOf(store);
      const fn = proto && proto.TestSystemUpdate;
      if (typeof fn === "function") {
        const src = Function.prototype.toString.call(fn);
        const m = /\.OnNotification\([^,]+,\s*(\d+)\s*,/.exec(src);
        if (m) {
          const n = Number(m[1]);
          if (Number.isInteger(n) && n > 0) return n;
        }
      }
    } catch (_) {}
    return 7;
  }

  function dispatchCorniceNotification(spec, retriesLeft) {
    if (disposed || !spec || !spec.id) return;
    const prevTimer = notifRetryTimers.get(spec.id);
    if (prevTimer !== undefined) {
      clearTimeout(prevTimer);
      notifRetryTimers.delete(spec.id);
    }
    const store = window.NotificationStore;
    if (!installed || !store || typeof store.ProcessNotification !== "function") {
      if (retriesLeft > 0) {
        const timer = setTimeout(function () {
          notifRetryTimers.delete(spec.id);
          dispatchCorniceNotification(spec, retriesLeft - 1);
        }, 500);
        notifRetryTimers.set(spec.id, timer);
      }
      return;
    }
    if (activeNotifIds.has(spec.id)) return;

    try {
      if (spec.replacePredicate) {
        removeCorniceNotifsFromTray(spec.replacePredicate);
      }
      const nextId =
        typeof store.m_nNextTestNotificationID === "number"
          ? store.m_nNextTestNotificationID++
          : Math.floor(Date.now() / 1000);
      const notif = {
        notificationID: nextId,
        rtCreated: Math.floor(Date.now() / 1000),
        eType: resolveSystemUpdateType(store),
        nToastDurationMS: 8000,
        eSource: 1,
        bNewIndicator: true,
        data: {
          type: function () {
            return 1;
          },
        },
        __corniceNotif: spec,
      };
      const targetInfo = {
        showToast: true,
        sound: 6,
        playSound: true,
        eFeature: 0,
        bEnableInReducedUI: true,
        toastDurationMS: 8000,
        fnTray: function (n, tray) {
          tray.unshift({ eType: n.eType, notifications: [n] });
        },
      };
      store.ProcessNotification(targetInfo, notif, 0);
      if (!spec.preview) activeNotifIds.add(spec.id);
      console.log(LOG, "Dispatched native notification:", spec.id);
    } catch (err) {
      console.error(LOG, "Failed to dispatch notification:", err);
    }
  }

  function updateNotice(offer) {
    const info = offerDisplay(offer);
    return {
      id: "update:" + offer.tag, kind: "update", moduleId: info.moduleId,
      tag: offer.tag, offer, title: info.notifTitle,
      shortBody: info.summary, body: info.summary + ". Select to review and install.",
      replacePredicate: n => n.kind === "update",
      onActivate: ev => openUpdateModal(offer, ev),
    };
  }

  function dispatchUpdateNotification(offer, retriesLeft) {
    if (offer) dispatchCorniceNotification(updateNotice(offer), retriesLeft);
  }

  /* ---- PassTrue Windows-only PC-fix detection & notification ---- */

  function ensureRemoteDevicesSubscription() {
    if (disposed || remoteDevicesSub) return;
    try {
      const rp = window.SteamClient && window.SteamClient.RemotePlay;
      if (rp && typeof rp.RegisterForDevicesChanges === "function") {
        remoteDevicesSub = rp.RegisterForDevicesChanges(function (list) {
          if (!disposed && Array.isArray(list)) {
            remoteDevices = list.slice();
          }
        });
      }
    } catch (_) {}
  }

  function pickActiveVrHostDevice() {
    if (!Array.isArray(remoteDevices) || remoteDevices.length === 0) return null;
    const streaming = remoteDevices.find(function (d) {
      return d && Number(d.unStreamingSessionID) > 0;
    });
    if (streaming) return streaming;
    const vrConnected = remoteDevices.filter(function (d) {
      return d && d.status === "Connected" && d.bCanStreamVR;
    });
    if (vrConnected.length === 1) return vrConnected[0];
    const dongleHost = vrConnected.find(function (d) {
      return d.bConnectedViaWifiAP;
    });
    return dongleHost || vrConnected[0] || null;
  }

  function readPbVarint(u8, state) {
    let shift = 0n;
    let val = 0n;
    while (state.pos < u8.length && shift < 70n) {
      const b = BigInt(u8[state.pos++]);
      val |= (b & 0x7fn) << shift;
      if ((b & 0x80n) === 0n) return val;
      shift += 7n;
    }
    return val;
  }

  function skipPbField(u8, state, wireType) {
    if (wireType === 0) {
      readPbVarint(u8, state);
    } else if (wireType === 1) {
      state.pos += 8;
    } else if (wireType === 2) {
      const len = Number(readPbVarint(u8, state));
      state.pos += Math.max(0, len);
    } else if (wireType === 5) {
      state.pos += 4;
    } else {
      state.pos = u8.length;
    }
  }

  function parseClientLogonSession(u8) {
    const state = { pos: 0 };
    const dec = new TextDecoder("utf-8", { fatal: false });
    const out = { instanceId: "", osName: "", machineName: "", osType: 0 };
    while (state.pos < u8.length) {
      const tag = Number(readPbVarint(u8, state));
      const field = tag >>> 3;
      const wire = tag & 7;
      if (field === 1 && wire === 0) {
        out.instanceId = readPbVarint(u8, state).toString();
      } else if (field === 3 && wire === 2) {
        const len = Number(readPbVarint(u8, state));
        out.osName = dec.decode(u8.subarray(state.pos, state.pos + len));
        state.pos += len;
      } else if (field === 4 && wire === 2) {
        const len = Number(readPbVarint(u8, state));
        out.machineName = dec.decode(u8.subarray(state.pos, state.pos + len));
        state.pos += len;
      } else if (field === 5 && wire === 0) {
        out.osType = Number(BigInt.asIntN(32, readPbVarint(u8, state)));
      } else {
        skipPbField(u8, state, wire);
      }
    }
    return out;
  }

  function parseAllClientLogonResponse(u8) {
    const state = { pos: 0 };
    const sessions = [];
    while (state.pos < u8.length) {
      const tag = Number(readPbVarint(u8, state));
      const field = tag >>> 3;
      const wire = tag & 7;
      if (field === 1 && wire === 2) {
        const len = Number(readPbVarint(u8, state));
        sessions.push(parseClientLogonSession(u8.subarray(state.pos, state.pos + len)));
        state.pos += len;
      } else {
        skipPbField(u8, state, wire);
      }
    }
    return sessions;
  }

  async function fetchClientLogonSessions(forceRefresh) {
    const now = Date.now();
    if (!forceRefresh && cachedLogonSessions && now - cachedLogonAt < 60000) {
      return cachedLogonSessions;
    }
    if (logonFetchInFlight) return logonFetchInFlight;
    logonFetchInFlight = (async function () {
      try {
        const cm = window.settingsStore && window.settingsStore.m_CMInterface;
        const hConn = cm && cm.m_hSharedConnection;
        const sc = window.SteamClient && window.SteamClient.SharedConnection;
        if (!hConn || !sc || typeof sc.SendMsgAndAwaitBinaryResponse !== "function") {
          return cachedLogonSessions || [];
        }
        const job = new TextEncoder().encode("ClientComm.GetAllClientLogonInfo#1");
        const hdr = new Uint8Array(2 + job.length);
        hdr[0] = 0x62;
        hdr[1] = job.length;
        hdr.set(job, 2);
        const pkt = new Uint8Array(8 + hdr.length);
        const dv = new DataView(pkt.buffer);
        dv.setUint32(0, (151 | 0x80000000) >>> 0, true);
        dv.setUint32(4, hdr.length, true);
        pkt.set(hdr, 8);
        let bin = "";
        for (let i = 0; i < pkt.length; i++) {
          bin += String.fromCharCode(pkt[i]);
        }
        const respBuf = await Promise.race([
          sc.SendMsgAndAwaitBinaryResponse(hConn, btoa(bin)),
          new Promise(function (_, rej) {
            setTimeout(function () {
              rej(new Error("timeout"));
            }, 3000);
          }),
        ]);
        const u8 = new Uint8Array(respBuf);
        if (u8.length < 8) return cachedLogonSessions || [];
        const rdv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
        const rhdrLen = rdv.getUint32(4, true);
        if (8 + rhdrLen > u8.length) return cachedLogonSessions || [];
        const sessions = parseAllClientLogonResponse(u8.subarray(8 + rhdrLen));
        cachedLogonSessions = sessions;
        cachedLogonAt = Date.now();
        return sessions;
      } catch (err) {
        console.warn(LOG, "Could not query host OS via ClientComm:", err);
        return cachedLogonSessions || [];
      } finally {
        logonFetchInFlight = null;
      }
    })();
    return logonFetchInFlight;
  }

  function isWindowsLogonSession(sess) {
    if (!sess) return false;
    if (sess.osName) return /^windows\b/i.test(sess.osName.trim());
    return sess.osType > 0 && sess.osType < 100;
  }

  async function resolveActiveWindowsHost() {
    ensureRemoteDevicesSubscription();
    const dev = pickActiveVrHostDevice();
    if (!dev || !dev.clientName) return null;
    const targetName = String(dev.clientName).trim();
    const targetLower = targetName.toLowerCase();
    const sessions = await fetchClientLogonSessions(false);
    let match = sessions.find(function (s) {
      return s && typeof s.machineName === "string" && s.machineName.trim().toLowerCase() === targetLower;
    });
    if (!match) {
      const fresh = await fetchClientLogonSessions(true);
      match = fresh.find(function (s) {
        return s && typeof s.machineName === "string" && s.machineName.trim().toLowerCase() === targetLower;
      });
    }
    /* Fail-closed for non-Windows or unconfirmed hosts so Linux/macOS users are never bothered. */
    if (!match || !isWindowsLogonSession(match)) {
      return null;
    }
    const key = dev.clientId ? String(dev.clientId) : targetLower;
    return { key: key, name: targetName, osName: match.osName || "Windows" };
  }

  function openPasstrueMissingPcModal(host, ev, preview = false) {
    if (disposed || !ReactMod || !host) return;
    const ownerWindow = getModalOwnerWindow(ev);
    findModalApisAsync().then(function (ok) {
      if (disposed || !ok || !ConfirmModalComp || !ShowModalFn) return;
      const el = ReactMod.createElement(ConfirmModalComp, {
        strTitle: "PassTrue on PC is Missing",
        strDescription: ReactMod.createElement(
          ReactMod.Fragment,
          null,
          ReactMod.createElement(
            "div",
            null,
            "PassTrue is active on your Steam Frame, but the Windows PC fix was not detected on " +
              host.name +
              "."
          ),
          ReactMod.createElement(
            "div",
            { style: { marginTop: "8px" } },
            "Check the PassTrue or Cornice repository on your PC (github.com/kekkodance/frame-passtrue) for Windows install instructions."
          )
        ),
        strOKButtonText: "OK",
        strCancelButtonText: "Don't Remind for This PC",
        onCancel: function () {
          if (preview) return;
          sendAction({ action: "dismiss_passtrue_pc_host", host: host.key });
          removeCorniceNotifsFromTray(function (n) {
            return n.id === "passtrue:missing-pc:" + host.key;
          });
        },
      });
      ShowModalFn(el, ownerWindow, {
        strTitle: "PassTrue on PC is Missing",
        bNeverPopOut: true,
      });
    });
  }

  function missingPcNotice(host, preview = false) {
    return {
      id: "passtrue:missing-pc:" + host.key,
      kind: "mod", moduleId: "passtrue", title: "PassTrue on PC is Missing",
      shortBody: "Not detected on " + host.name,
      body: "PassTrue was not detected on " + host.name +
        ". Check the repository on your PC for install instructions.",
      replacePredicate: n => n.moduleId === "passtrue",
      onActivate: ev => openPasstrueMissingPcModal(host, ev, preview),
    };
  }

  function evaluatePasstruePcStatus(nextState) {
    const pt = nextState && nextState.modules && nextState.modules.passtrue;
    if (!pt || !pt.enabled || !pt.loadedInVrcompositor) {
      removeCorniceNotifsFromTray(function (n) {
        return n.moduleId === "passtrue";
      });
      return;
    }
    ensureRemoteDevicesSubscription();
    if (pt.pcStatus === "active") {
      const dev = pickActiveVrHostDevice();
      if (dev) {
        const key = dev.clientId ? String(dev.clientId) : String(dev.clientName || "").toLowerCase();
        if (key) passtrueSeenActiveHosts.add(key);
      }
      removeCorniceNotifsFromTray(function (n) {
        return n.moduleId === "passtrue";
      });
      return;
    }
    if (pt.pcStatus !== "missing" || passtrueCheckInFlight) return;

    passtrueCheckInFlight = true;
    resolveActiveWindowsHost()
      .then(function (host) {
        passtrueCheckInFlight = false;
        if (disposed || !host) return;
        const latestPt =
          window.__corniceState &&
          window.__corniceState.modules &&
          window.__corniceState.modules.passtrue;
        if (!latestPt || !latestPt.enabled || !latestPt.loadedInVrcompositor || latestPt.pcStatus !== "missing") return;
        const dismissed = Array.isArray(latestPt.dismissedPcHosts) ? latestPt.dismissedPcHosts : [];
        if (
          passtrueSeenActiveHosts.has(host.key) ||
          passtrueNotifiedHosts.has(host.key) ||
          dismissed.includes(host.key)
        ) {
          return;
        }
        passtrueNotifiedHosts.add(host.key);
        dispatchCorniceNotification(missingPcNotice(host), 60);
      })
      .catch(function () {
        passtrueCheckInFlight = false;
      });
  }

  const NEW_MODULE_META = {
    rechargeables: {
      title: "Rechargeables",
      description: "Calibrate controller battery readings for rechargeable Ni-MH AA cells.",
    },
    "laser-first": {
      title: "Laser First",
      description: "Keeps the controller laser pointer active in SteamOS menus without clicking the grips.",
    },
    passtrue: {
      title: "PassTrue",
      description: "Fixes clipped passthrough colors when streaming from a Windows PC.",
    },
    slo: {
      title: "Single-Link Operation",
      description: "Improves Wi-Fi and dongle streaming stability.",
    },
    fixdacsleep: {
      title: "Fix DAC Sleep",
      description: "Keeps USB-C audio adapters connected after headset sleep.",
    },
    cheapdac: {
      title: "I Have a Cheap DAC",
      description: "Plays an inaudible 21 kHz tone to stop low-cost USB DACs from idling.",
    },
    "arcturus-tweaks": {
      title: "Arcturus Tweaks",
      description: "White balance controls, VR notification sizing, and live LED preview for Arcturus Camera Control.",
    },
    "fresh-paint": {
      title: "Fresh Paint",
      description: "Restyles SteamVR's legacy VR Settings overlay to match native SteamOS Settings.",
    },
  };

  function openNewModulesModal(ids, ev, preview = false) {
    if (disposed || !ReactMod || !Array.isArray(ids) || ids.length === 0) return;
    const ownerWindow = getModalOwnerWindow(ev);
    const items = ids.map(id => NEW_MODULE_META[id] || { title: id, description: "" });
    const single = items.length === 1;
    const strTitle = single ? "New Mod: " + items[0].title : "New Mods Available";
    findModalApisAsync().then(function (ok) {
      if (disposed || !ok || !ConfirmModalComp || !ShowModalFn) return;
      const body = single
        ? ReactMod.createElement(
            ReactMod.Fragment,
            null,
            ReactMod.createElement(
              "div",
              null,
              items[0].title + " was added in the latest Cornice update."
            ),
            items[0].description
              ? ReactMod.createElement("div", { style: { marginTop: "6px", opacity: 0.9 } }, items[0].description)
              : null,
            ReactMod.createElement(
              "div",
              { style: { marginTop: "8px" } },
              "Open Settings -> Cornice anytime to enable it."
            )
          )
        : ReactMod.createElement(
            ReactMod.Fragment,
            null,
            ReactMod.createElement("div", null, "New mods were added in the latest Cornice update:"),
            items.map(function (item, idx) {
              return ReactMod.createElement(
                "div",
                { key: ids[idx], style: { marginTop: "4px" } },
                "• " + item.title + (item.description ? ": " + item.description : "")
              );
            }),
            ReactMod.createElement(
              "div",
              { style: { marginTop: "8px" } },
              "Open Settings -> Cornice anytime to enable them."
            )
          );
      const modalEl = ReactMod.createElement(ConfirmModalComp, {
        bAlertDialog: true,
        strTitle: strTitle,
        strDescription: body,
        strOKButtonText: "OK",
      });
      if (!preview) {
        removeCorniceNotifsFromTray(n => n.kind === "new-modules");
      }
      ShowModalFn(modalEl, ownerWindow, {
        strTitle: strTitle,
        bNeverPopOut: true,
      });
    });
  }

  function newModulesNotice(ids, preview = false) {
    const clean = Array.isArray(ids) ? ids.filter(Boolean) : [];
    const items = clean.map(id => NEW_MODULE_META[id] || { title: id, description: "" });
    const single = items.length === 1;
    const names = single
      ? items[0].title
      : new Intl.ListFormat("en").format(items.map(i => i.title));
    const key = clean.join(",");
    return {
      id: "new-modules:" + key,
      kind: "new-modules",
      ackKey: "new-modules:" + key,
      moduleId: single ? clean[0] : "core",
      title: single ? "New Mod: " + items[0].title : "New Mods Available",
      shortBody: single ? "Now available in Cornice settings." : names + " added to Cornice.",
      body: single
        ? items[0].title + " is now available. Open Settings -> Cornice to enable it."
        : names + " are now available in Settings -> Cornice.",
      replacePredicate: n => n.kind === "new-modules",
      onActivate: ev => openNewModulesModal(clean, ev, preview),
    };
  }

  window.__corniceUpdateState = function (nextState) {
    if (disposed || !nextState || typeof nextState !== "object") return;
    window.__corniceState = nextState;
    syncFreshPaint(nextState);
    for (const fn of window.__corniceStateListeners) {
      try {
        fn(nextState);
      } catch (_) {}
    }
    const upd = nextState.update || {};
    if (upd.status && upd.status.phase === "complete") {
      removeOurUpdateFromTray(function (u) {
        return u.tag === upd.status.tag;
      });
    }
    if (!upd.offer) {
      removeOurUpdateFromTray();
    } else if (upd.showToast) {
      dispatchUpdateNotification(upd.offer, 120);
    }
    if (Array.isArray(nextState.newModules) && nextState.newModules.length > 0) {
      dispatchCorniceNotification(newModulesNotice(nextState.newModules, false), 120);
    }
    evaluatePasstruePcStatus(nextState);
  };

  /* ---- Settings → Controller inline Controller Battery Type row (live-synced) ---- */

  const CHEMISTRY_OPTIONS = [
    { data: "alkaline", label: "Alkaline (1.5 V)" },
    { data: "nimh", label: "Rechargeable Ni-MH (1.2 V)" },
  ];

  function InlineBatteryChemistryRow() {
    const state = useCorniceState();
    const controls = useNativeControls();
    const rech = state && state.modules && state.modules.rechargeables;
    if (!rech || !rech.enabled || !controls.DropdownItem) return null;

    return controllerBatteryRow(controls.DropdownItem, rech.chemistry,
      value => sendAction({ action: "set_chemistry", value }));
  }

  function controllerBatteryRow(DropdownItem, chemistry, change) {
    return ReactMod.createElement(DropdownItem, {
      key: "controller-battery",
      label: "Controller Battery Type",
      description:
        "Match the battery level indicator to the AA batteries in your controllers.",
      layout: "inline",
      bottomSeparator: "standard",
      rgOptions: CHEMISTRY_OPTIONS,
      selectedOption: chemistry === "alkaline" ? "alkaline" : "nimh",
      onChange: function (opt) {
        if (opt && (opt.data === "alkaline" || opt.data === "nimh")) {
          change(opt.data);
        }
      },
    });
  }

  function makeWrappedFrameBattery(OrigFrameBattery) {
    return function CorniceFrameBatteryWrapper(props) {
      const origResult = OrigFrameBattery(props);
      if (!origResult) return origResult;
      const Boundary = getSafeBoundary();
      const row = ReactMod.createElement(InlineBatteryChemistryRow, null);
      const safeRow = Boundary ? ReactMod.createElement(Boundary, null, row) : row;
      return ReactMod.createElement(ReactMod.Fragment, null, origResult, safeRow);
    };
  }

  /* ---- Settings → Cornice Page ---- */

  const ASPM_OPTIONS = [
    { data: 1, label: "While streaming" },
    { data: 2, label: "Always" },
    { data: 0, label: "System default" },
  ];

  const MTU_PROBE_OPTIONS = [
    { data: 1, label: "Automatic" },
    { data: 2, label: "Always" },
    { data: 0, label: "Off" },
  ];

  const REGDOM_OPTIONS = [
    { data: "", label: "System default" },
    { data: "US", label: "United States" },
    { data: "DE", label: "Germany" },
    { data: "IT", label: "Italy" },
    { data: "GB", label: "United Kingdom" },
    { data: "CA", label: "Canada" },
    { data: "JP", label: "Japan" },
    { data: "AU", label: "Australia" },
  ];

  const ARCTURUS_WB_MODE_OPTIONS = [
    { data: "auto", label: "Auto (Stock)" },
    { data: "tamed", label: "Tamed (3500 K - 5500 K)" },
    { data: "manual", label: "Manual" },
  ];

  const ARCTURUS_NOTIF_SIZE_OPTIONS = [
    { data: 35, label: "35% (Tiny)" },
    { data: 50, label: "50% (Small)" },
    { data: 75, label: "75% (Medium)" },
    { data: 100, label: "100% (Stock)" },
    { data: 120, label: "120% (Large)" },
  ];

  function renderSection(Section, title, children, style) {
    if (Section) {
      return ReactMod.createElement(Section, { key: title, label: title, style }, children);
    }
    return ReactMod.createElement(
      "div",
      { key: title, style: { marginBottom: "20px" } },
      ReactMod.createElement(
        "div",
        {
          style: {
            fontSize: "13px",
            fontWeight: 700,
            letterSpacing: "0.06em",
            textTransform: "uppercase",
            opacity: 0.7,
            marginBottom: "8px",
          },
        },
        title
      ),
      children
    );
  }

  // Steam's similarly shaped input field inserts an editable box even without a value.
  function renderStatusField(label, description, valueText) {
    if (StatusFieldComp) {
      return ReactMod.createElement(StatusFieldComp, {
        key: label, label, description, focusable: true,
        childrenLayout: "inline", bottomSeparator: "standard",
      }, valueText);
    }
    return ReactMod.createElement("div", {
      key: label, style: { background: "rgba(255,255,255,0.08)", padding: "10px 16px" },
    }, [label, valueText, description].filter(Boolean).join(" - "));
  }

  /*__PREVIEWS__*/

  function CorniceSettingsPage() {
    const live = useCorniceState();
    const [simulation, setSimulation] = ReactMod.useState(null);
    const [choices, setChoices] = ReactMod.useState({});
    const state = simulation || live;
    const dispatch = simulation
      ? action => setSimulation(current => current && previewAction(current, action))
      : sendAction;
    const controls = useNativeControls();
    const [page, setPage] = ReactMod.useState(null);
    const migration = live.migrationPreview;
    ReactMod.useEffect(() => {
      if (simulation?.legacy !== "terminal" || !migration ||
          migration.serial === simulation.previousSerial || migration.status !== "complete") return;
      setSimulation(previewState("migrated", "After migration", null, simulation.modules.rechargeables.chemistry));
    }, [migration?.serial, migration?.status, simulation?.legacy]);
    const pageRef = ReactMod.useRef(null);
    const returnTo = ReactMod.useRef(null);
    const { DropdownItem, ToggleField, ButtonItem, Section, ToggleControl, ButtonControl, Field } = controls;
    const ready = !!(DropdownItem && ToggleField && ButtonItem);
    ReactMod.useEffect(() => {
      const node = pageRef.current;
      if (!node || !ready) return;
      if (!page || page === "developer" || page === "preview") {
        if (returnTo.current) {
          const button = node.querySelector('[data-cornice-advanced="' + returnTo.current + '"]');
          button?.focus({ preventScroll: true });
          button?.scrollIntoView({ block: "nearest" });
          returnTo.current = null;
        }
        if (!page) return;
      }
      const back = (event) => {
        if (event.defaultPrevented || (event.type === "keydown" && event.key !== "Escape")) return;
        event.preventDefault();
        event.stopPropagation();
        if (page === "preview") {
          setSimulation(null);
          setPage("developer");
        } else {
          returnTo.current = page;
          setPage(simulation ? "preview" : null);
        }
      };
      const OVERLAY_SELECTOR =
        'dialog[open],[role="dialog"],[role="menu"],[role="listbox"],[role="option"],[aria-modal="true"],.FullModalOverlay,.ModalOverlayBackground,.GenericConfirmDialog';
      const isVisible = (el) => {
        if (!el || el.isConnected === false) return false;
        return typeof el.getClientRects !== "function" || el.getClientRects().length > 0;
      };
      const hasOpenOverlay = (docRef) => {
        const winRef = docRef?.defaultView;
        if ((typeof window !== "undefined" && window.__corniceModalOpen) || winRef?.__corniceModalOpen) {
          return true;
        }
        if (typeof docRef?.querySelectorAll !== "function") return false;
        const overlays = docRef.querySelectorAll(OVERLAY_SELECTOR);
        for (let i = 0; i < overlays.length; i++) {
          const ov = overlays[i];
          if (ov && ov !== node && !ov.contains?.(node) && isVisible(ov)) {
            return true;
          }
        }
        return false;
      };
      // The header dispatches a virtual Cancel to Steam's current focus tree,
      // which may be outside this page. Identify its Back control independently
      // of translated text, icon paths and generated CSS class names.
      const doc = node.ownerDocument;
      const headerBack = (event) => {
        if (!isVisible(node) || hasOpenOverlay(doc) || node.contains(event.target)) return;
        const header = event.target.closest?.(".FlexGrowUniversalSearch");
        if (!header) return;
        let control = event.target;
        while (control && control.parentElement !== header) control = control.parentElement;
        if (!control) return;
        const key = Object.keys(control).find(k => k.startsWith("__reactFiber"));
        const source = componentSource(control[key]?.return?.type);
        if (source.includes("DispatchVirtualButtonClick") && source.includes(".CANCEL")) {
          back(event);
        }
      };
      // In VR pointer mode, status-only subpages, or bottom (B) Back clicks,
      // Steam's GamepadNavTree dispatches vgp_oncancel on the Settings container,
      // sidebar, or nav-tree root outside `node`. Intercept those in capture phase
      // before SteamOS's root router exits all the way to Home, while still letting
      // child controls, dropdowns, modals, search inputs, and other tabs work first.
      const outsideCancel = (event) => {
        if (event.defaultPrevented || (event.type === "keydown" && event.key !== "Escape")) return;
        if (!isVisible(node) || hasOpenOverlay(doc)) return;
        const target = event.target;
        if (target && (target === node || node.contains?.(target))) return;
        if (target?.closest?.("input,textarea,[contenteditable]")) return;
        const settingsRoot =
          node.closest?.(".DialogContentTransition")?.parentElement ||
          node.closest?.('[role="tabpanel"]')?.parentElement?.parentElement ||
          null;
        const inScope =
          !target ||
          target === doc ||
          target === doc.defaultView ||
          !!target.contains?.(node) ||
          !!(settingsRoot && settingsRoot.contains?.(target));
        if (!inScope) return;
        back(event);
      };
      const capture = { capture: true };
      doc.addEventListener("click", headerBack, capture);
      doc.addEventListener("vgp_oncancel", outsideCancel, capture);
      doc.addEventListener("keydown", outsideCancel, capture);
      node.addEventListener("vgp_oncancel", back);
      node.addEventListener("keydown", back);
      if (!node.contains(node.ownerDocument.activeElement)) {
        (node.querySelector("[tabindex],button") || node).focus({ preventScroll: true });
        node.scrollIntoView({ block: "start" });
      }
      return () => {
        doc.removeEventListener("click", headerBack, capture);
        doc.removeEventListener("vgp_oncancel", outsideCancel, capture);
        doc.removeEventListener("keydown", outsideCancel, capture);
        node.removeEventListener("vgp_oncancel", back);
        node.removeEventListener("keydown", back);
      };
    }, [page, ready, simulation?.legacy]);

    ReactMod.useEffect(function () {
      sendAction({ action: "refresh" });
    }, []);

    if (!ready) {
      return ReactMod.createElement(
        "div",
        { style: { padding: "16px", opacity: 0.8 } },
        "Loading SteamOS Settings components..."
      );
    }

    const mods = state.modules || {};
    const rech = mods.rechargeables || {};
    const laserFirst = mods["laser-first"] || {};
    const pt = mods.passtrue || {};
    const slo = mods.slo || {};
    const sloCfg = slo.config || {};
    const fixdac = mods.fixdacsleep || {};
    const cheap = mods.cheapdac || {};
    const arcturus = mods["arcturus-tweaks"] || {};
    const arcturusActive = !!arcturus.loadedInCc;
    const freshPaint = mods["fresh-paint"] || {};
    const upd = state.update || {};
    const offer = upd.offer || null;
    const updStatus = upd.status || null;
    const rootOk = !!state.rootHelperAvailable;

    const el = ReactMod.createElement;
    const modules = [
      {
        id: "rechargeables", title: "Rechargeables", mod: rech,
        description: "Match controller battery readings to your AA battery type.",
        pending: !!rech.enabled !== !!rech.loadedInVrserver,
        active: rech.loadedInVrserver,
      },
      {
        id: "laser-first", title: "Laser First", mod: laserFirst,
        description: "Keep the controller laser pointer active in menus without clicking grips.",
        active: !!laserFirst.active,
      },
      {
        id: "passtrue", title: "PassTrue", mod: pt,
        description: "Restore washed-out greens in Steam Link desktop passthrough.",
        pending: !!pt.enabled !== !!pt.loadedInVrcompositor,
        active: pt.loadedInVrcompositor,
      },
      {
        id: "slo", title: "Single-Link Operation", mod: slo,
        description: "Reduce Wi-Fi interference by using one connection while streaming.",
        unavailable: !rootOk, pending: state.pendingSlo, active: slo.active,
      },
      {
        id: "fixdacsleep", title: "Fix DAC Sleep", mod: fixdac,
        description: "Prevent sleep crashes and reconnect USB-C audio adapters on wake.",
        unavailable: !rootOk, pending: state.pendingFixDac, active: fixdac.guardMapped,
      },
      {
        id: "cheapdac", title: "I Have a Cheap DAC", mod: cheap,
        description: "Keep USB audio awake so short sounds play without fading in.",
        active: cheap.active,
      },
      {
        id: "arcturus-tweaks", title: "Arcturus Tweaks", mod: arcturus,
        description: "White balance controls, notification size, and live Holiday Mode LED preview.",
        active: arcturusActive,
      },
      {
        id: "fresh-paint", title: "Fresh Paint", mod: freshPaint,
        description: "Restyle legacy VR Settings to match native SteamOS Settings.",
        pending: !!freshPaint.enabled !== !!freshPaint.loadedInVrserver,
        active: !!freshPaint.loadedInVrserver,
      },
    ];

    function actionRow(key, label, description, text, onClick, disabled) {
      return el(ButtonItem, {
        key, label, description, onClick, disabled: !!disabled,
        layout: "inline", bottomSeparator: "standard",
      }, text);
    }

    function status(item) {
      if (item.unavailable) return "System helper unavailable";
      if (!item.mod.installed) return "Not installed";
      if (item.pending) return item.active ? "Active" : "Inactive";
      if (!item.mod.enabled) return "Disabled";
      return item.active ? "Active" : "Not running";
    }

    function modRow(item) {
      const { id, title, mod, unavailable } = item;
      const disabled = unavailable || !mod.installed;
      const description = disabled ? status(item) : item.description;
      const onChange = (value) => dispatch({ action: "set_" + id + "_enabled", enabled: !!value });
      const advanced = {
        "data-cornice-advanced": id,
        // Steam's standalone button defaults to full width and squeezes its sibling.
        style: { width: "auto" },
        "aria-label": title + " advanced settings",
        onClick: () => setPage(id),
      };
      // Older Steam builds may only export the full-width controls.
      if (!Field || !ToggleControl || !ButtonControl) {
        return el(ReactMod.Fragment, { key: id },
          el(ToggleField, { label: title, description, checked: !!mod.enabled, disabled, onChange }),
          el(ButtonItem, { ...advanced, label: title + " settings", layout: "inline" }, "Advanced")
        );
      }
      // Reserve the same leading space on both lines. The logo spans the
      // label and description without increasing the native field height.
      const inset = { paddingInlineStart: "46px", display: "block" };
      const label = el("span", { style: { ...inset, position: "relative" } },
        el("span", {
          "aria-hidden": true,
          style: { position: "absolute", insetInlineStart: 0, top: "2px", width: "36px", height: "36px" },
        }, el(NotifLogo, { moduleId: id, settings: true })), title);
      return el(Field, {
        key: id, label, description: el("span", { style: inset }, description),
        bottomSeparator: "standard",
        childrenLayout: "inline", inlineWrap: "shift-children-below",
      }, el("div", {
        style: { display: "flex", alignItems: "center", gap: "16px" },
      },
        el(ButtonControl, advanced, "Advanced"),
        el(ToggleControl, { "aria-label": title, value: !!mod.enabled, disabled, onChange })
      ));
    }

    function updateRow() {
      const count = modules.filter(item => item.mod.enabled).length;
      const version = "Version v" + (state.corniceVersion || "0.1.0");
      const summary = count + " of " + modules.length + " mods enabled";
      const busy = updStatus && ["verifying", "downloading", "installing"].includes(updStatus.phase);
      const showOffer = offer && !busy && (offer.affectsEnabled !== false || !!offer.previewPhase);
      if (showOffer) {
        return actionRow("updates", version, summary + " \u2022 " + offerDisplay(offer).shortLabel,
          "Review & Update", ev => openUpdateModal(offer, ev));
      }
      let message = "";
      if (busy) message = updStatus.message || "Updating\u2026";
      else if (!upd.checking && upd.checkError) message = "Couldn\u2019t check for updates";
      else if (!upd.checking && (upd.checked || updStatus?.phase === "complete")) message = "Up to date";
      return actionRow("updates", version, message ? summary + " \u2022 " + message : summary,
        busy ? "Updating\u2026" : upd.checking ? "Checking\u2026" : "Check for Updates",
        () => dispatch({ action: "check_updates" }), busy || upd.checking);
    }

    function restartRow(reboot) {
      const button = reboot ? "Restart Steam Frame" : "Restart SteamVR";
      const pendingItems = modules.filter(item => item.pending && item.mod.installed);
      const pending = pendingItems.map(item => item.title);
      const description = reboot
        ? (state.pendingSlo ? "Apply Single-Link Operation and Wi-Fi driver settings." : "Apply the new Wi-Fi driver settings.")
        : pending.length ? "Apply changes to " + new Intl.ListFormat("en").format(pending) + "."
        : "Apply pending mod changes.";
      const outdated = (offer && offer.affectsEnabled !== false && Array.isArray(offer.components))
        ? offer.components.filter(c => c.enabled && (
            (reboot && c.id === "slo" && state.modules.slo.enabled) ||
            pendingItems.some(item => item.id === c.id && item.mod.enabled)
          ))
        : [];
      const baseBody = reboot ? "Save your work before restarting your headset."
        : "Your display will briefly go blank while SteamVR restarts.";
      let modalBody = baseBody;
      if (outdated.length > 0) {
        const names = new Intl.ListFormat("en").format(outdated.map(c => c.name));
        const warnText = outdated.length === 1
          ? names + " has an update available (v" + outdated[0].toVersion + "). Select Cancel and use Review & Update first, or restart anyway with the current version."
          : names + " have updates available. Select Cancel and use Review & Update first, or restart anyway with the current versions.";
        modalBody = el(ReactMod.Fragment, null,
          el("div", null, baseBody),
          el("div", { style: { marginTop: "8px", color: "#ffc82c" } }, warnText)
        );
      }
      return actionRow(reboot ? "reboot" : "restart", reboot ? "Device restart required" : "SteamVR restart required",
        description, button, ev => openSimpleConfirmModal({
          title: button + "?",
          description: modalBody,
          okText: outdated.length > 0 ? "Restart Anyway" : button,
          cancelText: outdated.length > 0 ? "Cancel" : "Later",
          onOK: () => dispatch({ action: reboot ? "reboot_system" : "restart_steamvr" }),
        }, ev), reboot && !rootOk);
    }

    function dropdown(key, label, description, options, value, change) {
      return el(DropdownItem, {
        key, label, description, layout: "inline", bottomSeparator: "standard",
        rgOptions: options, selectedOption: value,
        onChange: option => {
          if (option && options.some(entry => entry.data === option.data)) change(option.data);
        },
      });
    }

    function wifiSettings() {
      const update = (key, value) => dispatch({
        action: "set_slo_config", config: { ...sloCfg, [key]: value },
      });
      const toggle = (key, label, description) => el(ToggleField, {
        key, label, description, bottomSeparator: "standard", checked: !!sloCfg[key],
        onChange: value => update(key, !!value),
      });
      const sections = [];
      if (slo.enabled && !state.pendingSlo) {
        sections.push(renderSection(Section, "Streaming", [
          toggle("routerTeardownWlanap", "Pause the dongle when using router Wi-Fi",
            "Avoid sharing the radio between two Wi-Fi channels."),
          toggle("dongleSuppressWlan0", "Pause router Wi-Fi when using the dongle",
            "Stop background network scans while streaming."),
          toggle("tagVrlinkUplinkQos", "Prioritize outgoing Steam Link traffic",
            "Request higher priority on networks that support it."),
          dropdown("probes", "Block MTU probes",
            "Use Automatic to block probes only on standard MTU connections.",
            MTU_PROBE_OPTIONS, sloCfg.dropVrlinkMtuProbe ?? 1, value => update("dropVrlinkMtuProbe", value)),
        ]));
        sections.push(renderSection(Section, "Wi-Fi", [
          toggle("reloadAth12kOnResume", "Reload the Wi-Fi driver after sleep",
            "Reconnect Wi-Fi on wake to reduce interruptions during streaming."),
          dropdown("aspm", "Disable PCIe power saving",
            "Reduce Wi-Fi latency at the cost of higher power use.",
            ASPM_OPTIONS, sloCfg.disableAspmOnStream ?? 1, value => update("disableAspmOnStream", value)),
          dropdown("region", "Wi-Fi region",
            "Use the system default or select your current country.",
            REGDOM_OPTIONS, sloCfg.regdomTarget || "", value => update("regdomTarget", value)),
        ]));
      }
      sections.push(renderSection(Section, "Wi-Fi driver", [
        el(ToggleField, {
          key: "reorder", label: "Use the default packet reorder timeout",
          description: "Replace the 2 ms SteamOS timeout. Requires a headset restart.",
          checked: !!slo.ath12kOverrideEnabled, bottomSeparator: "standard",
          onChange: value => dispatch({ action: "set_slo_ath12k", enabled: !!value }),
        }),
        ...(state.pendingReboot ? [restartRow(true)] : []),
      ]));
      return sections;
    }

    function details(item) {
      const { id, title, mod } = item;
      const description = [];
      if (mod.version) description.push("Version " + mod.version);
      if (item.pending && mod.installed && !item.unavailable) {
        const target = id === "slo" && state.pendingReboot ? "Steam Frame" : "SteamVR";
        description.push(mod.enabled ? "Turns on after " + target + " restarts" : "Turns off after " + target + " restarts");
      }
      const rows = [renderStatusField("Status", description.join(" \u2022 "), status(item))];
      if (item.unavailable || !mod.installed) return [renderSection(Section, title, rows)];
      const extras = [];
      if (id === "rechargeables" && mod.enabled) {
        rows.push(dropdown("chemistry", "Controller Battery Type",
          "This also changes the battery type in Controller settings.",
          CHEMISTRY_OPTIONS, rech.chemistry === "alkaline" ? "alkaline" : "nimh",
          value => dispatch({ action: "set_chemistry", value })));
      } else if (id === "laser-first") {
        const prefGamepad = laserFirst.preferGamepadMode !== false;
        rows.push(renderStatusField("Default input mode",
          "Preferred controller interaction in SteamOS menus.",
          prefGamepad ? "Gamepad (stock)" : "Laser pointer"));
        rows.push(renderStatusField("SteamVR setting",
          "dashboard.preferGamepadMode",
          prefGamepad ? "true (stock default)" : "false"));
        let syncText;
        if (!laserFirst.enabled) {
          syncText = laserFirst.vrserverRunning && laserFirst.appliedLive
            ? "Reverted live" : "Stock default";
        } else if (laserFirst.vrserverRunning) {
          syncText = laserFirst.appliedLive ? "Applied live"
            : (prefGamepad ? "Pending sync" : "Loaded from steamvr.vrsettings");
        } else {
          syncText = prefGamepad ? "Not applied yet" : "Saved to steamvr.vrsettings";
        }
        rows.push(renderStatusField("Live sync",
          "Applies without restarting SteamVR.",
          syncText));
      } else if (id === "passtrue") {
        const pcStatus = !pt.enabled || !pt.loadedInVrcompositor ? "Inactive"
          : pt.pcStatus === "active" ? "Detected"
          : pt.pcStatus === "missing" ? "Not detected" : "Waiting for passthrough";
        rows.push(renderStatusField("Windows PC Fix", null, pcStatus));
        if (pt.loadedInVrcompositor) {
          rows.push(renderStatusField("Shader patches", "Distortion / sharpening",
            (pt.distortPatched || 0) + " / " + (pt.fsharpPatched || 0)));
          rows.push(renderStatusField("Fallbacks", null, String(pt.fallbackCount || 0)));
        }
      } else if (id === "slo") {
        if (slo.active) {
          const mode = slo.mode === "router" ? "Router Wi-Fi" : slo.mode === "dongle" ? "Dongle" : "Idle";
          rows.push(renderStatusField("Streaming connection", null, mode));
        }
        extras.push(...wifiSettings());
        if (slo.active) {
          const diagnostics = [renderStatusField("Packet reorder timeout", null, slo.rxReorderRuntime || "Unavailable")];
          if (slo.qosActive) diagnostics.push(renderStatusField("Traffic priority", null, "CS5"));
          if (slo.mtuProbeActive) diagnostics.push(renderStatusField("MTU probes blocked", null, String(slo.mtuProbesDropped || 0)));
          extras.push(renderSection(Section, "Diagnostics", diagnostics));
        }
      } else if (id === "fixdacsleep") {
        rows.push(renderStatusField("USB-C device", null, fixdac.partnerPresent ? "Connected" : "Not connected"));
      } else if (id === "cheapdac" && cheap.active) {
        rows.push(renderStatusField("USB audio", "A quiet 21 kHz tone keeps the adapter awake.",
          cheap.usbSink ? "Connected" : "Waiting for a USB DAC"));
      } else if (id === "arcturus-tweaks") {
        rows.push(renderStatusField("Arcturus Camera Control",
          arcturus.appInstalled ? "Detected on this Steam Frame." : "Install Arcturus Vision Camera from Steam to use these tweaks.",
          arcturus.appInstalled ? (arcturus.loadedInCc ? "Hook loaded" : "Installed") : "Not installed"));
        if (arcturus.liveCctK) {
          rows.push(renderStatusField("Live color temperature", "Current IMX616 white balance", arcturus.liveCctK + " K"));
        }
        const updateArcturus = patch => dispatch({ action: "set_arcturus_tweaks_config", ...patch });
        const wbEnabled = arcturus.wbEnabled !== false;
        const notifSizeEnabled = arcturus.notifSizeEnabled !== false;
        const wbMode = ["tamed", "manual"].includes(arcturus.wbMode) ? arcturus.wbMode : "auto";
        const wbKelvin = Number(arcturus.wbKelvin) || 4500;
        const notifPct = Number(arcturus.notifSizePct) || 100;
        const notifOpts = ARCTURUS_NOTIF_SIZE_OPTIONS.some(o => o.data === notifPct)
          ? ARCTURUS_NOTIF_SIZE_OPTIONS
          : [...ARCTURUS_NOTIF_SIZE_OPTIONS, { data: notifPct, label: notifPct + "%" }].sort((a, b) => a.data - b.data);
        const featureRows = [
          el(ToggleField, {
            key: "arcturus-wb", label: "White balance controls",
            description: "Override passthrough white balance and add Auto, Tamed, and Manual Kelvin controls inside Arcturus Camera Control.",
            checked: wbEnabled, bottomSeparator: "standard",
            onChange: value => updateArcturus({ wbEnabled: !!value }),
          }),
        ];
        if (wbEnabled) {
          featureRows.push(dropdown("arcturus-wb-mode", "White balance mode",
            wbMode === "manual"
              ? "Locked at " + wbKelvin + " K. Fine-tune temperature inside Arcturus Camera Control."
              : "Tamed keeps Auto white balance between 3500 K and 5500 K to prevent orange or blue swings.",
            ARCTURUS_WB_MODE_OPTIONS, wbMode,
            value => updateArcturus({ wbMode: value })));
        }
        featureRows.push(el(ToggleField, {
          key: "arcturus-notif-size", label: "Notification size slider",
          description: "Resize Arcturus VR notifications and add a size slider under Night Vision Toggle in Arcturus Camera Control.",
          checked: notifSizeEnabled, bottomSeparator: "standard",
          onChange: value => updateArcturus({ notifSizeEnabled: !!value }),
        }));
        if (notifSizeEnabled) {
          featureRows.push(dropdown("arcturus-notif-pct", "VR notification size",
            "Scale all Arcturus Vision Camera HUD notifications (fine-tune from 20% to 120% in Camera Control).",
            notifOpts, notifPct,
            value => updateArcturus({ notifSizePct: value })));
        }
        featureRows.push(el(ToggleField, {
          key: "arcturus-led-preview", label: "Holiday Mode live LED preview",
          description: "Shows live front-camera LEDs inside Arcturus Camera Control.",
          checked: arcturus.ledPreviewEnabled !== false, bottomSeparator: "standard",
          onChange: value => updateArcturus({ ledPreviewEnabled: !!value }),
        }));
        if (wbEnabled) {
          featureRows.push(actionRow("arcturus-reset", "Reset white balance",
            "Return to stock Auto white balance.",
            "Reset to Auto", () => updateArcturus({ wbMode: "auto", wbKelvin: 4500 }),
            wbMode === "auto" && wbKelvin === 4500));
        }
        extras.push(renderSection(Section, "Camera Control features", featureRows));
      } else if (id === "fresh-paint") {
        rows.push(renderStatusField("SteamVR server hook",
          "Preloaded into vrserver to style VR Settings.",
          freshPaint.loadedInVrserver ? "Loaded"
            : freshPaint.enabled ? "Waiting for SteamVR restart" : "Not loaded"));
        if (freshPaint.loadedInVrserver) {
          rows.push(renderStatusField("Assets injected",
            "Theme CSS / DOM tagger requests served",
            (freshPaint.cssServed || 0) + " / " + (freshPaint.jsServed || 0)));
          rows.push(renderStatusField("Scope",
            "Non-settings overlays stay untouched.",
            "VR Settings"));
        }
      }
      return [renderSection(Section, title, rows), ...extras];
    }

    const selected = modules.find(item => item.id === page);
    const sections = [];
    function preview(next) {
      setSimulation(next);
      setPage("preview");
    }
    const tools = { Section, DropdownItem, ButtonItem, actionRow, dropdown, modules,
      choices, choose: patch => setChoices(old => ({ ...old, ...patch })), preview, live };
    if (page === "developer") {
      sections.push(...developerSections(tools));
    } else if (simulation?.legacy) {
      sections.push(...legacySections(tools, simulation, dispatch));
    } else if (selected) {
      sections.push(...details(selected));
    } else {
      const info = [updateRow()];
      if (state.pendingSteamvrRestart) info.push(restartRow(false));
      if (state.pendingReboot) info.push(restartRow(true));
      sections.push(renderSection(Section, "Info", info));
      sections.push(renderSection(Section, "Mods", modules.map(modRow),
        info.length > 1 ? { marginTop: "8px" } : undefined));
      if (!simulation) {
        sections.push(renderSection(Section, "Developer", [
          el(ButtonItem, {
            key: "developer", label: "Developer menu", layout: "inline",
            "data-cornice-advanced": "developer",
            description: "Preview updates, notifications, migration and settings.",
            onClick: () => setPage("developer"),
          }, "Open"),
        ]));
      }
    }
    if (simulation) {
      sections.unshift(renderSection(Section, "Preview", [
        actionRow("exit", simulation.title, "Changes stay in this preview.", "Exit preview", () => {
          setSimulation(null);
          setPage("developer");
        }),
      ]));
    }
    if (page !== "developer" && state.lastError) {
      sections.unshift(renderSection(Section, "Error", [
        actionRow("err", "Couldn\u2019t apply change", state.lastError, "Dismiss",
          () => dispatch({ action: "clear_error" })),
      ]));
    }
    return el("div", {
      key: simulation?.legacy || page || "overview", ref: pageRef, tabIndex: page ? -1 : undefined,
    }, ...sections);
  }


  function SafeCorniceSettingsPage() {
    const Boundary = getSafeBoundary();
    const page = ReactMod.createElement(CorniceSettingsPage, null);
    return Boundary ? ReactMod.createElement(Boundary, null, page) : page;
  }

  /* ---- Settings SidebarNavigation (vB) Wrapper ---- */

  function isSteamSettingsPagesArray(pages) {
    if (!Array.isArray(pages) || pages.length < 3) return false;
    let hasSystem = false;
    let hasControllerOrAudio = false;
    for (const p of pages) {
      if (!p || typeof p !== "object") continue;
      const route = typeof p.route === "string" ? p.route : "";
      if (route.endsWith("/settings/system") || route === "/settings/system") hasSystem = true;
      if (
        route.endsWith("/settings/controller") ||
        route.endsWith("/settings/audio") ||
        route.endsWith("/settings/internet")
      ) {
        hasControllerOrAudio = true;
      }
    }
    return hasSystem && hasControllerOrAudio;
  }

  function CorniceHeader() {
    return ReactMod.createElement("div", {
      className: "DialogHeader", role: "heading", "aria-level": 2,
      style: { display: "flex", alignItems: "center", gap: "10px" },
    }, ReactMod.createElement("span", {
      "aria-hidden": true, style: { width: "28px", height: "28px" },
    }, ReactMod.createElement(NotifLogo, { moduleId: "cornice", settings: true })), "Cornice");
  }

  function makeWrappedSettingsNav(OrigNav) {
    return function CorniceSettingsNavWrapper(props) {
      const origPages = props && props.pages;
      const nextPages = ReactMod.useMemo(
        function () {
          if (!isSteamSettingsPagesArray(origPages)) return origPages;
          const alreadyHas = origPages.some(function (p) {
            return p && typeof p === "object" && p.route === "/settings/cornice";
          });
          if (alreadyHas) return origPages;
          const cloned = origPages.slice();
          if (cloned.length > 0 && cloned[cloned.length - 1] !== "separator") {
            cloned.push("separator");
          }
          cloned.push({
            visible: true,
            title: "Cornice",
            hideTitle: true,
            header: ReactMod.createElement(CorniceHeader, null),
            icon: ReactMod.createElement(CorniceSidebarIcon, null),
            route: "/settings/cornice",
            content: ReactMod.createElement(SafeCorniceSettingsPage, null),
          });
          return cloned;
        },
        [origPages]
      );
      if (nextPages === origPages) {
        return OrigNav(props);
      }
      return OrigNav(Object.assign({}, props, { pages: nextPages }));
    };
  }

  /* ---- Component hook router ---- */

  function maybeWrapType(type) {
    if (!ReactMod || typeof type !== "function" || (type.prototype && type.prototype.isReactComponent)) {
      return type;
    }
    const existing = wrappedMap.get(type);
    if (existing) return existing;
    if (checkedFns.has(type)) return type;
    checkedFns.add(type);

    let src = "";
    try {
      src = Function.prototype.toString.call(type);
    } catch (_) {
      return type;
    }

    if (
      src.includes("fnSetNavigateToPage") &&
      src.includes("disableRouteReporting") &&
      src.includes("onPageRequested")
    ) {
      const wrapped = makeWrappedSettingsNav(type);
      wrappedMap.set(type, wrapped);
      wrappedMap.set(wrapped, wrapped);
      checkedFns.add(wrapped);
      console.log(LOG, "Hooked SteamOS Settings SidebarNavigation");
      return wrapped;
    }

    if (
      src.includes("#Settings_Controller_Battery") &&
      (src.includes("bIsLeftController") || src.includes("IndividualSteamFrameController"))
    ) {
      const wrapped = makeWrappedFrameBattery(type);
      wrappedMap.set(type, wrapped);
      wrappedMap.set(wrapped, wrapped);
      checkedFns.add(wrapped);
      console.log(LOG, "Hooked Steam Frame controller Battery settings component");
      return wrapped;
    }

    if (
      src.includes("#Notification_SystemUpdateAvailable_Title") &&
      src.includes("#Notification_SystemUpdateRestart_Title")
    ) {
      const wrapped = makeWrappedSystemUpdateNotif(type);
      wrappedMap.set(type, wrapped);
      wrappedMap.set(wrapped, wrapped);
      checkedFns.add(wrapped);
      console.log(LOG, "Hooked native SystemUpdate notification component");
      return wrapped;
    }

    return type;
  }

  async function attemptInstall() {
    if (disposed) return false;
    if (installed) return true;
    if (tryWebpackHook()) {
      installed = true;
      maybeDisconnectPerfObserver();
      return true;
    }
    if (await triggerEsmScan(false)) {
      if (disposed) return false;
      installed = true;
      maybeDisconnectPerfObserver();
      return true;
    }
    return false;
  }

  let attempts = 0;
  function scheduleInstallAttempt() {
    if (disposed) return;
    attemptInstall()
      .then(function (ok) {
        if (disposed || ok) return;
        attempts++;
        if (attempts > 120) {
          dispose();
          console.warn(LOG, "Timed out waiting for SteamUI React/jsx-runtime");
          return;
        }
        installRetryTimer = setTimeout(function () {
          installRetryTimer = null;
          scheduleInstallAttempt();
        }, 500);
      })
      .catch(function (err) {
        if (disposed) return;
        console.error(LOG, "Install attempt failed:", err);
        attempts++;
        if (attempts > 120) {
          dispose();
          return;
        }
        installRetryTimer = setTimeout(function () {
          installRetryTimer = null;
          scheduleInstallAttempt();
        }, 500);
      });
  }
  scheduleInstallAttempt();
  return "ready";
})();
