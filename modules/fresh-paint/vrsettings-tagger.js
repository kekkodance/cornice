/*
 * vrsettings-tagger.js - Tiny additive DOM attribute tagger for SteamVR VR Settings.
 *
 * Adds isolated Steam navigation controls and tags native controls for styling:
 *  - Locale-independent SteamOS sidebar icons (data-vr-section)
 *  - SteamOS page header icon + title on .SettingsPageContainer
 *  - Native SteamOS pill toggle switches on true Off/On DualValue controls (data-vr-pill)
 */
;(function () {
  "use strict";
  if (window.__corniceVrSettingsTagger) return;
  window.__corniceVrSettingsTagger = true;

  var KEY_MAP = {
    "#Settings_SectionTitle_General": "general",
    "#Settings_SectionTitle_Internet": "internet",
    "#Settings_SectionTitle_PlayArea": "playarea",
    "#Settings_SectionTitle_Dashboard": "dashboard",
    "#Settings_SectionTitle_Controller": "controller",
    "#Settings_SectionTitle_Video": "video",
    "#Settings_SectionTitle_Audio": "audio",
    "#Settings_SectionTitle_Camera": "camera",
    "#Settings_SectionTitle_StartupShutdown": "startup",
    "#Settings_SectionTitle_OpenXR": "openxr",
    "#Settings_SectionTitle_Developer": "developer",
    "Valve Internal": "internal"
  };

  function getFiber(el) {
    if (!el) return null;
    for (var k in el) {
      if (k.indexOf("__reactFiber$") === 0 || k.indexOf("__reactInternalInstance$") === 0) {
        return el[k];
      }
    }
    return null;
  }

  function resolveSectionFromFiber(el) {
    try {
      var f = getFiber(el);
      for (var i = 0; i < 6 && f; i++, f = f.return) {
        if (typeof f.key === "string" && KEY_MAP[f.key]) {
          return KEY_MAP[f.key];
        }
        if (typeof f.key === "string" && f.key.indexOf("VRLink") !== -1) {
          return "vrlink";
        }
      }
    } catch (_) {}
    return null;
  }

  function resolveSectionFromText(text) {
    var t = (text || "").trim().toLowerCase();
    if (!t) return "general";
    if (t.indexOf("general") !== -1) return "general";
    if (t.indexOf("internet") !== -1 || t.indexOf("wi-fi") !== -1 || t.indexOf("wifi") !== -1 || t.indexOf("network") !== -1) return "internet";
    if (t.indexOf("play") !== -1 || t.indexOf("chaperone") !== -1 || t.indexOf("boundary") !== -1) return "playarea";
    if (t.indexOf("dashboard") !== -1) return "dashboard";
    if (t.indexOf("controller") !== -1) return "controller";
    if (t.indexOf("video") !== -1 || t.indexOf("display") !== -1) return "video";
    if (t.indexOf("audio") !== -1 || t.indexOf("sound") !== -1) return "audio";
    if (t.indexOf("camera") !== -1 || t.indexOf("passthrough") !== -1) return "camera";
    if (t.indexOf("startup") !== -1 || t.indexOf("shutdown") !== -1 || t.indexOf("power") !== -1) return "startup";
    if (t.indexOf("openxr") !== -1) return "openxr";
    if (t.indexOf("developer") !== -1) return "developer";
    if (t.indexOf("steam link") !== -1 || t.indexOf("vrlink") !== -1) return "vrlink";
    if (t.indexOf("internal") !== -1) return "internal";
    return "other";
  }

  function getPillMode(groupEl) {
    /* First check visible labels for standard Off/On and Enable/Disable toggles (including inverted polarity) */
    var opts = groupEl.querySelectorAll(".SegmentedControlGroupOption > span");
    if (opts.length === 2) {
      var a = (opts[0].textContent || "").trim().toLowerCase();
      var b = (opts[1].textContent || "").trim().toLowerCase();
      if ((a === "off" && b === "on") ||
          (a === "disable" && b === "enable") ||
          (a === "disabled" && b === "enabled")) {
        return "1";
      }
      if ((a === "on" && b === "off") ||
          (a === "enable" && b === "disable") ||
          (a === "enabled" && b === "disabled")) {
        return "inv";
      }
    }

    try {
      /* Locale-independent React fiber check for SettingsToggle (boolean items without custom offLabel/onLabel) */
      var f = getFiber(groupEl);
      var boolMode = null;
      for (var i = 0; i < 10 && f; i++, f = f.return) {
        var p = f.memoizedProps;
        if (!p) continue;
        if (p.offLabel || p.onLabel) {
          return "0";
        }
        if (boolMode === null && Array.isArray(p.items) && p.items.length === 2) {
          var v0 = p.items[0] && p.items[0].value;
          var v1 = p.items[1] && p.items[1].value;
          if (v0 === false && v1 === true) {
            boolMode = "1";
          } else if (v0 === true && v1 === false) {
            boolMode = "inv";
          } else {
            return "0";
          }
        }
      }
      if (boolMode !== null) return boolMode;
    } catch (_) {}

    return "0";
  }

  var sidebarFocusInitialized = false;

  function setSidebarFocus(focused) {
    var sb = document.querySelector(".SettingsMain .SettingsSidebar");
    if (!sb) return;
    if (focused) {
      sb.setAttribute("data-vr-sidebar-focus", "1");
    } else {
      sb.removeAttribute("data-vr-sidebar-focus");
    }
  }

  // SteamVR hosts this page in a different renderer from Steam's native header.
  // Keep the new controls outside React's sidebar, scroll view and modal contents.
  var navBase = "/cornice/fresh_paint/";
  var labels = null;
  var navPaths = null;
  var navSubscription = null;

  function requestNavigation(action) {
    if (!navPaths) return;
    try {
      navPaths.SetStringPathProperty(navBase + "request", action + ":" + Date.now());
    } catch (_) {}
  }

  function setNavigationLabels(value) {
    try { labels = value ? JSON.parse(value) : null; } catch (_) { labels = null; }
    scheduleScan();
  }

  function navigationButton(action, text) {
    var button = document.createElement("button");
    button.type = "button";
    button.className = "FreshPaintNavButton FreshPaint-" + action;
    button.textContent = text;
    button.addEventListener("click", function () { requestNavigation(action); });
    return button;
  }

  function syncNavigation(root) {
    if (!root.classList.contains("Overlay")) return;
    var panel = root.querySelector(".SettingsMainPanel");
    if (!panel) return;
    if (!navPaths) {
      var paths = window.VRHTML && window.VRHTML.VRPathProperties;
      if (!paths || !paths.RegisterForStringPathPropertyChangedEvents) return;
      navSubscription = paths.RegisterForStringPathPropertyChangedEvents(navBase + "labels", setNavigationLabels);
      navPaths = paths;
      try { setNavigationLabels(paths.GetStringPathProperty(navBase + "labels")); } catch (_) {}
      requestNavigation("ready");
    }
    var header = panel.querySelector(".FreshPaintHeader");
    var footer = panel.querySelector(".FreshPaintFooter");
    if (!labels || typeof labels.back !== "string" || !labels.back) {
      if (header) header.remove();
      if (footer) footer.remove();
      panel.removeAttribute("data-vr-navigation");
      return;
    }
    var selectLabel = typeof labels.select === "string" && labels.select ? labels.select : "Select";
    if (!header || !footer) {
      if (header) header.remove();
      if (footer) footer.remove();
      header = document.createElement("header");
      header.className = "FreshPaintHeader";
      header.appendChild(navigationButton("back", labels.back));
      header.appendChild(navigationButton("search", labels.search));
      footer = document.createElement("footer");
      footer.className = "FreshPaintFooter";
      var selectHint = document.createElement("span");
      selectHint.setAttribute("data-vr-button", "A");
      selectHint.textContent = selectLabel;
      footer.appendChild(selectHint);
      var backHint = document.createElement("button");
      backHint.type = "button";
      backHint.setAttribute("data-vr-button", "B");
      backHint.textContent = labels.back;
      backHint.addEventListener("click", function () { requestNavigation("back"); });
      footer.appendChild(backHint);
      panel.appendChild(header);
      panel.appendChild(footer);
      panel.setAttribute("data-vr-navigation", "1");
    }
    var back = header.firstElementChild, search = header.lastElementChild;
    if (back.textContent !== labels.back) back.textContent = labels.back;
    if (footer.firstElementChild.textContent !== selectLabel) footer.firstElementChild.textContent = selectLabel;
    if (footer.lastElementChild.textContent !== labels.back) footer.lastElementChild.textContent = labels.back;
    var placeholder = typeof labels.search === "string" ? labels.search : "";
    if (search.textContent !== placeholder) search.textContent = placeholder;
    search.hidden = !placeholder;
  }

  var settingsRoot = null;

  function scan() {
    try {
      var root = document.querySelector(".SettingsMain");
      settingsRoot = root;
      if (!root) {
        sidebarFocusInitialized = false;
        return;
      }

      try { syncNavigation(root); } catch (_) {}

      if (!sidebarFocusInitialized) {
        var sbInit = root.querySelector(".SettingsSidebar");
        if (sbInit) {
          sbInit.setAttribute("data-vr-sidebar-focus", "1");
          sidebarFocusInitialized = true;
        }
      }

      var activeSection = null;
      var activeTitle = null;

      var buttons = root.querySelectorAll(".SettingsSidebarButton");
      for (var i = 0; i < buttons.length; i++) {
        var btn = buttons[i];
        var lbl = btn.querySelector(".Label");
        var txt = lbl ? lbl.textContent.trim() : "";
        var sec = btn.getAttribute("data-vr-section");
        if (!sec) {
          sec = resolveSectionFromFiber(btn) || resolveSectionFromText(txt);
          btn.setAttribute("data-vr-section", sec);
        }
        if (btn.classList.contains("Active")) {
          activeSection = sec;
          activeTitle = txt;
        }
      }

      var page = root.querySelector(".SettingsPageContainer");
      if (page && activeSection && activeTitle) {
        if (page.getAttribute("data-vr-active-section") !== activeSection) {
          page.setAttribute("data-vr-active-section", activeSection);
        }
        if (page.getAttribute("data-vr-active-title") !== activeTitle) {
          page.setAttribute("data-vr-active-title", activeTitle);
        }
      }

      // React may reuse controls when the selected page or its options change.
      var groups = root.querySelectorAll(".SettingsPageContainer .SegmentedControlGroup.DualValue, .Modal .SegmentedControlGroup.DualValue");
      for (var j = 0; j < groups.length; j++) {
        var g = groups[j];
        var nextPill = getPillMode(g);
        if (g.getAttribute("data-vr-pill") !== nextPill) {
          g.setAttribute("data-vr-pill", nextPill);
        }
      }

      /* Sync Frame Limit FPS value (e.g. "72 FPS") and FOV/Resolution/WorldScale % into slider handle pills */
      var rows = root.querySelectorAll(".SettingsPageContainer .SettingsItem:has(.SliderControl), .Modal.AppVideoModal .Subsection.Body .SettingsItem:has(.SliderControl), [data-vr-fps-pill], [data-vr-pct-pill]");
      for (var r = 0; r < rows.length; r++) {
        var row = rows[r];

        /* 1) Frame Limit row (in Video page and AppVideoModal): .Label > div:first-child > span:nth-child(2) + .Label.Right.Resolution .SliderControl */
        var fpsSpan = row.querySelector(":scope > .Label > div:first-child > span:nth-child(2)");
        var fpsSlider = row.querySelector(":scope > .Label.Resolution .SliderControl");
        var fpsApplied = false;
        if (fpsSpan && fpsSlider) {
          var rawFps = (fpsSpan.textContent || "").trim();
          var shortFps = rawFps.replace(/\s*\([^)]*\)\s*$/, "").trim();
          var fpsHandle = fpsSlider.querySelector(".Handle");
          if (shortFps && fpsHandle) {
            fpsApplied = true;
            if (row.getAttribute("data-vr-fps-pill") !== "1") {
              row.setAttribute("data-vr-fps-pill", "1");
            }
            if (fpsSlider.getAttribute("data-vr-has-pill-val") !== "fps") {
              fpsSlider.setAttribute("data-vr-has-pill-val", "fps");
            }
            if (fpsHandle.getAttribute("data-vr-pill-val") !== shortFps) {
              fpsHandle.setAttribute("data-vr-pill-val", shortFps);
            }
          }
        }
        if (!fpsApplied && row.hasAttribute("data-vr-fps-pill")) {
          row.removeAttribute("data-vr-fps-pill");
          var staleFpsSliders = row.querySelectorAll(".SliderControl[data-vr-has-pill-val='fps']");
          for (var sf = 0; sf < staleFpsSliders.length; sf++) {
            staleFpsSliders[sf].removeAttribute("data-vr-has-pill-val");
            var staleFpsH = staleFpsSliders[sf].querySelector(".Handle[data-vr-pill-val]");
            if (staleFpsH) staleFpsH.removeAttribute("data-vr-pill-val");
          }
        }

        /* 2) Percentage-readout slider rows (Field of View, Resolution Per Eye %, World Scale) */
        var pctEl = row.querySelector(":scope > .SubsectionStem.Label.Resolution .Percentage");
        var fovSlider = row.querySelector(":scope > .Subsection.WithStem > .SettingsItem.Slider .SliderControl:not(.ValueOnHandle)");
        if (pctEl && fovSlider) {
          var pctTxt = (pctEl.textContent || "").trim();
          var fovHandle = fovSlider.querySelector(".Handle");
          if (pctTxt && fovHandle) {
            var dimEl = row.querySelector(":scope > .SubsectionStem.Label.Resolution .Dimensions");
            var dimTxt = dimEl ? (dimEl.textContent || "").trim() : "";
            var pctMode = /\d/.test(dimTxt) ? "hide-pct" : "hide-stem";
            if (row.getAttribute("data-vr-pct-pill") !== pctMode) {
              row.setAttribute("data-vr-pct-pill", pctMode);
            }
            if (fovSlider.getAttribute("data-vr-has-pill-val") !== "pct") {
              fovSlider.setAttribute("data-vr-has-pill-val", "pct");
            }
            if (fovHandle.getAttribute("data-vr-pill-val") !== pctTxt) {
              fovHandle.setAttribute("data-vr-pill-val", pctTxt);
            }
          }
        } else if (row.hasAttribute("data-vr-pct-pill")) {
          /* Clean up if switched to Advanced 4-slider FOV mode */
          row.removeAttribute("data-vr-pct-pill");
          var staleSliders = row.querySelectorAll(".SliderControl[data-vr-has-pill-val='pct']");
          for (var s = 0; s < staleSliders.length; s++) {
            staleSliders[s].removeAttribute("data-vr-has-pill-val");
            var staleH = staleSliders[s].querySelector(".Handle[data-vr-pill-val]");
            if (staleH) staleH.removeAttribute("data-vr-pill-val");
          }
        }
      }
    } catch (_) {}
  }

  var scheduled = false;
  function scheduleScan() {
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(function () {
      scheduled = false;
      scan();
    });
  }

  function onMutations(records) {
    if (scheduled) return;
    if (settingsRoot && !settingsRoot.isConnected) {
      sidebarFocusInitialized = false;
      scheduleScan();
      return;
    }
    for (var i = 0; i < records.length; i++) {
      var record = records[i];
      var node = record.target;
      if (!settingsRoot) {
        // Other dashboard panels can animate even with VR Settings closed.
        for (var j = 0; j < record.addedNodes.length; j++) {
          var child = record.addedNodes[j];
          if (child.nodeType === 1 && (child.matches(".SettingsMain") || child.querySelector(".SettingsMain"))) {
            scheduleScan();
            return;
          }
        }
        continue;
      }
      if (!settingsRoot.contains(node)) continue;
      if (record.type === "attributes") {
        // Hover, focus, scrollbar and animation classes need no retagging.
        if (!node.matches(".SettingsSidebarButton, .SegmentedControlGroup, .SliderControl, .Modal")) continue;
      } else if (record.type === "characterData") {
        if (!node.parentElement || !node.parentElement.closest(".SettingsSidebarButton, .SegmentedControlGroup, .Label, .Percentage, .Dimensions")) continue;
      } else if (node.closest(".FreshPaintHeader, .FreshPaintFooter")) {
        continue;
      }
      scheduleScan();
      return;
    }
  }

  function handlePointerDown(e) {
    try {
      var target = e && e.target;
      if (!target || typeof target.closest !== "function") return;
      if (!target.closest(".SettingsMain")) return;
      if (target.closest(".SettingsSidebarButton")) {
        setSidebarFocus(true);
      } else {
        setSidebarFocus(false);
      }
    } catch (_) {}
  }

  function start() {
    scan();
    try {
      document.addEventListener("pointerdown", handlePointerDown, true);
      document.addEventListener("mousedown", handlePointerDown, true);
      document.addEventListener("click", handlePointerDown, true);
      document.addEventListener("focusin", handlePointerDown, true);
      var obs = new MutationObserver(onMutations);
      obs.observe(document.body || document.documentElement, {
        childList: true,
        subtree: true,
        characterData: true,
        attributes: true,
        attributeFilter: ["class"]
      });
    } catch (_) {}
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", start);
  } else {
    start();
  }
})();
