<div align="center">
  <img src="assets/icon.svg" width="128" height="128" alt="Cornice logo" />
  <h1>Cornice</h1>
</div>

Mod manager and SteamOS Settings panel for Valve Steam Frame.

Cornice combines `frame-rechargeables`, `frame-SLO`, `frame-fixDACsleep`, and `frame-passtrue` into one installable package with a native **Settings -> Cornice** section, per-component signed updates, and native SteamOS update notifications.

- **All 5 mods in one place**: toggle each mod and change its settings directly inside SteamOS Settings. Every module starts **off** by default.
- **Per-component updates**: Ed25519-signed releases track each component on its own, so updating Single-Link Operation only restarts the Wi-Fi watcher without touching SteamVR.
- **Native update alerts**: checks GitHub Releases daily (or on demand) and lets you update from a SteamOS notification or from Konsole with `cornice update`.
- **Clean migration**: installing Cornice automatically uninstalls any previous standalone copies of `frame-rechargeables`, `frame-SLO`, `frame-fixDACsleep`, or `frame-passtrue`.

## Included Mods

| | Mod | What it does |
|:---:|---|---|
| <img src="assets/modules/rechargeables.svg" width="36" height="36" alt="Rechargeables" /> | **[Rechargeables](https://github.com/kekkodance/frame-rechargeables)** | Remaps Steam Frame controller battery reporting for 1.2V Ni-MH AA cells. Live `Alkaline` / `Ni-MH` switching in both **Settings -> Cornice** and **Settings -> Controller -> Steam Frame Controllers**. |
| <img src="assets/modules/passtrue.svg" width="36" height="36" alt="PassTrue" /> | **[PassTrue](https://github.com/kekkodance/frame-passtrue)** | Vulkan implicit layer fixing washed-out greens in Steam Link VR desktop passthrough *(pair with the Windows PC companion below)*. |
| <img src="assets/modules/slo.svg" width="36" height="36" alt="Single-Link Operation" /> | **[Single-Link Operation](https://github.com/kekkodance/frame-SLO)** | Keeps the shared WCN7850 radio on one link during VR Link streaming, disables PCIe ASPM stalls on stream, filters UberLink MTU probes on `wlan0`, marks UDP 10400 uplink QoS (`DSCP CS5`), reloads `ath12k` after deep suspend, and overrides stock `rx_reorder_timeout=2,2,2,2`. |
| <img src="assets/modules/fixdacsleep.svg" width="36" height="36" alt="Fix DAC Sleep" /> | **[Fix DAC Sleep](https://github.com/kekkodance/frame-fixDACsleep)** | Guards `dsp_service` Type-C unbind on battery sleep to avoid the SteamOS 0.5.12 kernel Oops and recovers passive USB-C splitters/DACs on wake. |
| <img src="assets/modules/cheapdac.svg" width="36" height="36" alt="I Have a Cheap DAC" /> | **[I Have a Cheap DAC](https://github.com/kekkodance/frame-fixDACsleep)** | Plays an inaudible `21 kHz` (`-48 dBFS`) ultrasonic PipeWire keep-alive tone so USB DACs do not auto-mute between sounds. |

## Install

### Steam Frame

Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh
```

Then open **Settings -> Cornice** in the headset to turn on and configure the mods you want.

### Reviewing the interface

Scroll to **Settings -> Cornice -> Developer menu**. Choose an update package to preview the toast, tray entry, Settings row, confirmation and progress dialogs. **Clear previews** removes only test notifications. The Windows fix alert uses the PassTrue notification template. Entries marked **sample** use example messages to show each mod's branding.

**Interactive settings** lets you try switches, Advanced pages, restarts and error states with temporary data. Use **Exit preview** to discard changes.

**Start dry run** shows the old frame-rechargeables migration prompt. Choose **Later** to try the old Controller settings or **Open Installer** to launch real Konsole. Press Enter at the dry-run prompts. Never enter a password. The terminal prints a simulation and reports completion to Cornice. It does not run the installer, download packages, authenticate or restart services. After a successful rehearsal, open Rechargeables under Advanced to check the sample battery selection.


### PassTrue Windows PC Companion *(only if using PassTrue)*

The installer verifies the release signature using `ssh-keygen -Y verify`. If your Windows OpenSSH Client lacks that command, update OpenSSH. The installer also checks for Git for Windows when OpenSSH is missing.

Close **SteamVR**, open **PowerShell** on your Windows PC, and run the following command.

```powershell
irm https://raw.githubusercontent.com/kekkodance/cornice/main/install-passtrue-pc.ps1 | iex
```

## Terminal Commands

If SteamUI is broken or you prefer Konsole:

```sh
cornice update          # check and install signed component updates
cornice update v0.2.0   # install a specific signed release tag
cornice enable <mod>    # enable one or more mods (rechargeables, passtrue, slo, fixdacsleep, cheapdac)
cornice disable <mod>   # disable one or more mods
cornice status          # show status across all 5 mods
cornice version         # print installed Cornice version
```

## Uninstall

Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
```

Or offline from the headset:

```sh
~/.local/share/cornice/uninstall.sh
```

## License

**All Rights Reserved.**

Copyright © 2026 [kekkodance](https://github.com/kekkodance)

The source code in this repository is made publicly available for **viewing purposes only**. No license is granted to copy, modify, distribute, sublicense, or use this code in any project, commercial or non-commercial, _without explicit written permission from the author._

Per [GitHub's Terms of Service](https://docs.github.com/en/site-policy/github-terms/github-terms-of-service#5-license-grant-to-other-users), you are permitted to view and fork this repository solely for the purpose of submitting Pull Requests or contributing back to **this** upstream project.
