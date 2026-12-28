<div align="center">
  <img src="../../assets/modules/rechargeables.svg" width="96" height="96" alt="Rechargeables logo" />
  <h1>Rechargeables</h1>
</div>

Fixes Steam Frame's controller battery percentage reporting for rechargeable 1.2V Ni-MH AA batteries and adds a native **Controller Battery Type** (`Alkaline` / `Ni-MH`) dropdown in both **Settings -> Cornice** and **Settings -> Controller -> Steam Frame Controllers**.

- **Tiny native footprint**: small `LD_PRELOAD` library loaded into `vrserver`
- **Resistant to updates**: hooks only the frozen OpenVR `IVRProperties_001` ABI
- **Instant switching**: flipping Alkaline / Ni-MH updates battery percentages immediately without restarting SteamVR

> [!WARNING]
> This mod does ***not*** fix reporting for **Li-Ion 1.5V** rechargeable batteries, as their flat discharge curves vary too much between brands.

## Install

Rechargeables is included in [Cornice](../../README.md). Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable rechargeables
```

Switch between **Alkaline (1.5 V)** and **Rechargeable Ni-MH (1.2 V)** anytime in **Settings -> Cornice** or **Settings -> Controller -> Steam Frame Controllers**.

## How it works

1. **[driver/frame_rechargeables.c](driver/frame_rechargeables.c)** -> `libframe_rechargeables.so`
   - Loaded into `vrserver` via `~/.config/systemd/user/steamvr.service.d/zz-cornice-rechargeables.conf`.
   - Intercepts `driver_cv.so`'s `IVRProperties_001::WritePropertyBatch` calls for Steam Frame controller containers only.
   - Valve's `driver_cv.so` maps controller voltage linearly from `1100 mV` (0%) to `1500 mV` (100%). In `nimh` mode, `libframe_rechargeables.so` recovers `mV = 1100 + pct * 400` and applies a Ni-MH discharge curve (`1100 mV -> 1%`, `1250 mV -> 50%`, `1350 mV -> 100%`).
   - Watches `~/.config/cornice/rechargeables/chemistry` with `inotify` and immediately replays cached readings on change.

## Uninstall

Toggle **Rechargeables** off in **Settings -> Cornice**, or remove Cornice completely from **Konsole**:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
```
