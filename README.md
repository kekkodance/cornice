<div align="center">
  <img src="assets/icon.svg" width="128" height="128" alt="Cornice logo" />
  <h1>Cornice<br /><sup><sup><sub><sub><i>(cor-NEE-cheh)</i></sub></sub></sup></sup></h1>
</div>

Unified Mod Manager that brings many Quality-of-Life improvements and fixes to Steam Frame.

<img src="assets/cornice-settings.png" width="1078" alt="Cornice in SteamOS Settings" />

Cornice combines my previously independent modifications into one installable package with a native **Settings -> Cornice** section, per-component signed updates, and native SteamOS update notifications.

- **All mods in one place**: toggle each mod and change its settings directly at the bottom of the SteamOS Settings. 
- **Per-component updates**: Ed25519-signed releases track each component on its own, so updating Single-Link Operation (for example) only restarts the Wi-Fi watcher without touching SteamVR.
- **Native update alerts**: checks GitHub Releases daily (or on demand) and lets you update from a SteamOS notification or with `cornice update`.
- **Clean migration**: installing Cornice automatically migrates any previous standalone copies of `frame-rechargeables`, `frame-SLO`, `frame-fixDACsleep`, or `frame-passtrue`.

## Included Mods

<table>
  <thead>
    <tr>
      <th align="center">Mod</th>
      <th>What it does</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td align="center" nowrap><a href="modules/rechargeables/README.md"><img src="assets/modules/rechargeables.svg" width="56" height="56" alt="Rechargeables" /></a><br /><strong><a href="modules/rechargeables/README.md">Rechargeables</a></strong></td>
      <td>Remaps Steam Frame controller battery reporting for 1.2V Ni-MH AA cells. Live <code>Alkaline</code> / <code>Ni-MH</code> switching in both <strong>Settings -&gt; Cornice</strong> and <strong>Settings -&gt; Controller -&gt; Steam Frame Controllers</strong>.</td>
    </tr>
    <tr>
      <td align="center" nowrap><a href="modules/laser-first/README.md"><img src="assets/modules/laser-first.svg" width="56" height="56" alt="Laser First" /></a><br /><strong><a href="modules/laser-first/README.md">Laser First</a></strong></td>
      <td>Keeps the controller laser pointer active in SteamOS and SteamVR menus without squeezing the grips, toggling <code>dashboard.preferGamepadMode</code> live with zero SteamVR restart.</td>
    </tr>
    <tr>
      <td align="center" nowrap><a href="modules/passtrue/README.md"><img src="assets/modules/passtrue.svg" width="56" height="56" alt="PassTrue" /></a><br /><strong><a href="modules/passtrue/README.md">PassTrue</a></strong></td>
      <td>Vulkan implicit layer fixing washed-out greens in Steam Link VR desktop passthrough <em>(pair with the Windows PC companion below)</em>.</td>
    </tr>
    <tr>
      <td align="center" nowrap><a href="modules/slo/README.md"><img src="assets/modules/slo.svg" width="56" height="56" alt="Single-Link Operation" /></a><br /><strong><a href="modules/slo/README.md">Single-Link Operation</a></strong></td>
      <td>Keeps the shared WCN7850 radio on one link during VR Link streaming, disables PCIe ASPM stalls on stream, filters UberLink MTU probes on <code>wlan0</code>, marks UDP 10400 uplink QoS (<code>DSCP CS5</code>), reloads <code>ath12k</code> after deep suspend, and overrides stock <code>rx_reorder_timeout=2,2,2,2</code>.</td>
    </tr>
    <tr>
      <td align="center" nowrap><a href="modules/fixdacsleep/README.md"><img src="assets/modules/fixdacsleep.svg" width="56" height="56" alt="Fix DAC Sleep" /></a><br /><strong><a href="modules/fixdacsleep/README.md">Fix DAC Sleep</a></strong></td>
      <td>Guards <code>dsp_service</code> Type-C unbind on battery sleep to avoid the USB-C DAC kernel crash and recovers passive USB-C splitters/DACs on wake.</td>
    </tr>
    <tr>
      <td align="center" nowrap><a href="modules/cheapdac/README.md"><img src="assets/modules/cheapdac.svg" width="56" height="56" alt="I Have a Cheap DAC" /></a><br /><strong><a href="modules/cheapdac/README.md">I Have a Cheap DAC</a></strong></td>
      <td>Plays an inaudible <code>21 kHz</code> (<code>-48 dBFS</code>) ultrasonic PipeWire keep-alive tone so USB DACs do not auto-mute between sounds.</td>
    </tr>
    <tr>
      <td align="center" nowrap><a href="modules/arcturus-tweaks/README.md"><img src="assets/modules/arcturus-tweaks.svg" width="56" height="56" alt="Arcturus Tweaks" /></a><br /><strong><a href="modules/arcturus-tweaks/README.md">Arcturus Tweaks</a></strong></td>
      <td>Adds white balance controls (Auto, Tamed, and Manual Kelvin lock), a VR notification size slider, and a live Holiday Mode front LED preview directly inside the Arcturus Vision Camera app. <em>(Not affiliated with Arcturus Vision.)</em></td>
    </tr>
    <tr>
      <td align="center" nowrap><a href="modules/fresh-paint/README.md"><img src="assets/modules/fresh-paint.svg" width="56" height="56" alt="Fresh Paint" /></a><br /><strong><a href="modules/fresh-paint/README.md">Fresh Paint</a></strong></td>
      <td>Restyles SteamVR's legacy <strong>VR Settings</strong> overlay to match SteamOS Settings, with authentic SteamOS sidebar icons, pill toggle switches, uniform cards, slider handle readouts, and Steam Back / Search / footer navigation bars.</td>
    </tr>
  </tbody>
</table>

## Install

### Steam Frame

Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh
```

Then open **Settings -> Cornice** in the headset to turn on and configure the mods you want.


### PassTrue PC Companion

Close **SteamVR**, open **PowerShell** on Windows and run:

```powershell
irm https://raw.githubusercontent.com/kekkodance/cornice/main/install-passtrue-pc.ps1 | iex
```

## Terminal Commands

If SteamUI is broken or you prefer Konsole:

```sh
cornice update          # check and install component updates
cornice update v0.2.0   # install a specific release tag
cornice enable <mod>    # enable one or more mods (rechargeables, laser-first, passtrue, slo, fixdacsleep, cheapdac, arcturus-tweaks, fresh-paint)
cornice disable <mod>   # disable one or more mods
cornice status          # show status across all mods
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
