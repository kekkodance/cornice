<div align="center">
  <img src="../../assets/modules/fresh-paint.svg" width="96" height="96" alt="Fresh Paint logo" />
  <h1>Fresh Paint</h1>
</div>

Restyles SteamVR's legacy in-headset **VR Settings** overlay to match Steam Frame's native SteamOS Settings.

- **Steam navigation**: adds SteamOS's **Back** and **Search** bar above VR Settings and **A Select / B Back** hints below it. Back (in both header and footer) returns to the main Steam overlay; Search jumps straight to Steam's games and profiles search field.
- **SteamOS surface palette & card layout**: matches SteamOS Settings (`#2b2d33` sidebar, `#1a1c21` canvas, `#23262e` uniform stacked cards, `#1a9fff` accent, inset separators, and `364px` right-hand dropdowns).
- **Authentic sidebar icons & focus state**: adds SteamOS's 36x36 section icons, inset group dividers, and focused vs. unfocused active-row highlight behavior.
- **Native SteamOS pill toggles**: converts true `Off / On` and `Enable / Disable` controls (including inverted-polarity `Chaperone System`) into sliding `#1a9fff` pill switches while preserving multi-label segmented controls (`Auto / Custom`, `Auto / Limit`, `Hide / Show`, etc.).
- **Clean sliders & modals**: adds SteamOS value-in-handle pill readouts for `Frame Limit` and `Field of View`, dead-centers refresh rate circles, aligns Per-Application Video Settings modal columns, and cleans up navigation rows and status badges.

## Install

Fresh Paint is included in [Cornice](../../README.md). Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable fresh-paint
```

You can toggle Fresh Paint or inspect live injection diagnostics anytime in **Settings -> Cornice -> Fresh Paint -> Advanced**.

## How it works

**[fresh_paint_hook.c](fresh_paint_hook.c)** + **[vrsettings-theme.css](vrsettings-theme.css)** + **[vrsettings-tagger.js](vrsettings-tagger.js)** -> `libcornice_fresh_paint.so`

- Loaded into `steamvr.service` (`scope: user`, no root required) via `~/.config/systemd/user/steamvr.service.d/zz-cornice-steamvr.conf` and activates only inside `vrserver` (stripping itself from `LD_PRELOAD` at init so child processes do not inherit it).
- When `vrserver`'s local HTTP server stats or opens `/dashboard/css/systemui.css` or `/dashboard/systemui.js`, the hook appends the embedded stylesheet or additive `data-*` attribute tagger via `memfd_create` and adjusts `st_size` and `st_mtime` for cache-coherent serving.
- All CSS rules are strictly scoped under `.SettingsMain`, leaving non-settings `systemui.html` overlays (Room Setup, loading prompts, framerate overlay) untouched.
- Uses OpenVR path properties (`/cornice/fresh_paint/*`) to bridge localized labels and Back / Search intents between `vrwebhelper` and SteamUI, hiding the header and footer automatically when the bridge is inactive or a modal is open.
- Uses solid colors sampled from SteamOS System Settings bars (`#0d0e11` / `#111317`) to avoid GPU backdrop-blur cost and text bleed in SteamVR.

## Uninstall

Toggle **Fresh Paint** off in **Settings -> Cornice** and restart SteamVR, or remove Cornice completely from **Konsole**:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
```
