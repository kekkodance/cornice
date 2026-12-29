<div align="center">
  <img src="../../assets/modules/laser-first.svg" width="96" height="96" alt="Laser First logo" />
  <h1>Laser First</h1>
</div>

Keeps SteamVR's controller laser pointer active in SteamOS and SteamVR dashboard menus so you do not have to squeeze the grips every time to wake the cursor.

- **Always-ready laser pointer**: overrides Steam Frame's stock `dashboard.preferGamepadMode` setting so controller pointing stays active immediately in menus and stays active after using buttons or switching panels.
- **Instant live toggle**: changes apply immediately through OpenVR `IVRSettings` with zero SteamVR restart and zero `LD_PRELOAD` hooks.
- **Full Steam Frame controller controls preserved**: trigger and bumper clicks, thumbstick scrolling, D-pad navigation, off-hand laser switching, and in-game gamepad input continue working normally.

## Install

Laser First is included in [Cornice](../../README.md). Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable laser-first
```

You can toggle Laser First or check the live `dashboard.preferGamepadMode` status anytime in **Settings -> Cornice -> Laser First -> Advanced**.

## How it works

**[laser_first.c](laser_first.c)** -> `cornice-laser-first`

- Stock Steam Frame firmware sets `"dashboard": { "preferGamepadMode": true }` inside `/opt/steamvr/drivers/frame_hmd/resources/frame_hmd_additional.vrsettings`, which makes `vrcompositor` default dashboard overlays to gamepad navigation until a grip click activates the laser pointer.
- When **Laser First** is toggled on while SteamVR is running, `cornice-laser-first` attaches briefly as an OpenVR `VRApplication_Background` client (never auto-launching SteamVR) and calls `IVRSettings_003::SetBool("dashboard", "preferGamepadMode", false)`. `vrcompositor` and `systemlayer` react live and persist the setting to `~/.config/openvr/config/steamvr.vrsettings`.
- When toggled off, it calls `IVRSettings_003::RemoveKeyInSection("dashboard", "preferGamepadMode")`, immediately restoring Steam Frame's stock gamepad-first default.
- If SteamVR is not running when toggled (or when called from Konsole), Cornice updates `~/.config/openvr/config/steamvr.vrsettings` directly while preserving all other settings verbatim.

## Uninstall

Toggle **Laser First** off in **Settings -> Cornice** (takes effect immediately), or remove Cornice completely from **Konsole**:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
```
