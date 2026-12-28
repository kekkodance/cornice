<div align="center">
  <img src="../../assets/modules/slo.svg" width="96" height="96" alt="Single-Link Operation logo" />
  <h1>Single-Link Operation</h1>
</div>

Enforces **Single Link Operation** on Valve Steam Frame's shared Qualcomm WCN7850 (`ath12k`) radio while SteamVR Link has a verified router or dongle connection.

- **Automatic mutual exclusion**: detects whichever interface VR Link is streaming over and temporarily silences the idle one (`wlanap` off during router streaming, `wlan0` unmanaged during dongle streaming)
- **Reduces PCIe ASPM tail-packet stalls**: temporarily disables enabled WCN7850 ASPM controls during a verified SteamVR Link connection or sustained Wi-Fi traffic (`>= 4 Mbps`), and restores them after idle
- **Marks SteamVR Link uplink for WMM**: sets `DSCP CS5` on outbound UDP port `10400` using `nftables` (`AC_VI`)
- **Stops SteamVR Link's once-per-second MTU-probe stalls**: drops the headset's outgoing UberLink MTU-probe requests on `wlan0` (never on the dongle link, skipped automatically if `wlan0` MTU `>= 3180`). See [docs/FINDINGS.md](docs/FINDINGS.md#7-steamvr-link-uberlink-mtu-probe-stalls-1000-s-clock) and the optional PC tweaks below.
- **Fixes premature packet drops**: optionally overrides stock `rx_reorder_timeout=2,2,2,2` back to upstream `ath12k` defaults (`100/100/100/40 ms`, [SteamOS#2952](https://github.com/ValveSoftware/SteamOS/issues/2952))
- **Fixes post-sleep Wi-Fi degradation**: reloads `ath12k_wifi7` after deep suspend so WCN7850 firmware, `rx_reorder_timeout`, and MSI IRQs come back fresh
- **Automatic recovery**: restores owned settings when the verified link drops, changes, or the service stops

> [!NOTE]
> Single-Link Operation does **not** touch your Wi-Fi regulatory domain by default. On EU 6 GHz routers, forcing `US` actually **reduces** hardware TX power on Steam Frame (measured `5.0 dBm` under `US` vs `18.5 dBm` under stock `IT`; see [docs/FINDINGS.md](docs/FINDINGS.md)). Only change Wi-Fi region if you have a specific reason and verify local RF regulations first.

## Install

Single-Link Operation is included in [Cornice](../../README.md). Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable slo
```

Configure options anytime in **Settings -> Cornice -> Single-Link Operation -> Advanced**.

## How it works

1. **[frame-slo.sh](frame-slo.sh)** + **[systemd/cornice-slo.service](systemd/cornice-slo.service)**
   - Runs as a lightweight systemd daemon on persistent `/var/lib/cornice/modules/slo/frame-slo.sh`.
   - Identifies the active transport from the local endpoints of established `vrlinkrunthread` UDP sockets and checks the corresponding link.
   - **Router mode (`wlan0`)**: enforces `power_save off`, saves `wlanap`'s live SSID/password, runs `softapcmd teardown` to eliminate 5/6 GHz MCC time-slicing, and keeps `cfg80211_block_scans=6` active.
   - **Dongle mode (`wlanap`)**: unmanages `wlan0` without setting NetworkManager's manual-disconnect flag, then restores management and reconnects after streaming ends.
   - **On-demand Wi-Fi PCIe ASPM**: disables WCN7850 ASPM while streaming or under sustained Wi-Fi traffic (works with SteamVR Link, Virtual Desktop, ALVR, WiVRn, and Moonlight), then restores ASPM after ~10 s of idle.
   - **Uplink QoS & MTU-probe filter**: marks UDP port `10400` as `DSCP CS5` and drops outgoing `wlan0` UberLink MTU-probe requests via `nftables`.

2. **[frame-slo-resume.sh](frame-slo-resume.sh)** + **[systemd/cornice-slo-resume.service](systemd/cornice-slo-resume.service)**
   - Triggered after `suspend.target` when enabled (`RELOAD_ATH12K_ON_RESUME=1`). Coordinates a clean `ath12k_wifi7` reload with the watcher. See [docs/FINDINGS.md](docs/FINDINGS.md).

3. **[modprobe/ath12k.conf](modprobe/ath12k.conf)**
   - Installs `/etc/modprobe.d/ath12k.conf` (`options ath12k rx_reorder_timeout=0,0,0,0`) when **Use the default packet reorder timeout** is enabled (requires a headset restart).

4. **[tools/analyze_vrlink.py](tools/analyze_vrlink.py)**
   - Cross-platform Python helper to inspect `driver_vrlink.txt` logs.

5. **[tools/experimental/test_320mhz_ram.sh](tools/experimental/test_320mhz_ram.sh)** *(experimental, RAM-only)*
   - Tests restoring upstream `320 MHz` STA strictly in RAM on a `/tmp` copy with an automatic gateway-ping rollback watchdog (reboot restores stock `ath12k.ko`).

> [!TIP]
> For companion router, switch, and Windows PC settings, see [docs/ROUTER_AND_PC_CHECKLIST.md](docs/ROUTER_AND_PC_CHECKLIST.md).

### Optional PC tweaks (eliminates the PC's `1 s` probe clock)

The headset filter removes the headset's own `1 s` probe clock (Clock B). The PC (`vrserver.exe`) runs a second `1 s` probe clock (Clock A) that cannot be removed from the headset alone. If your router hits the fragmentation stall (see [docs/FINDINGS.md](docs/FINDINGS.md#7-steamvr-link-uberlink-mtu-probe-stalls-1000-s-clock)), you have two PC-side options:

- **Option A: `Jumbo Frame = 4088 Bytes` on PC Ethernet (works with UberLink & the Valve dongle):**
  Run in an Administrator PowerShell (replace `"Ethernet"` if your wired NIC has a different name; leave the dongle at `1500`):
  ```powershell
  Set-NetAdapterAdvancedProperty -Name "Ethernet" -DisplayName "Jumbo Frame" -DisplayValue "4088 Bytes"
  ```
  Windows sends the `2212 B` and `3152 B` probes as single unfragmented Ethernet frames instead of IPv4 fragments. On routers whose `1500`-MTU Ethernet -> Wi-Fi bridge drops oversized frames cleanly, those probes stop stalling the video burst while both router Wi-Fi and the Valve dongle keep working.

- **Option B: `disableUberLink` (router Wi-Fi only, no dongle):**
  1. On the Frame, set **Block MTU probes** to **Always** in **Settings -> Cornice -> Single-Link Operation -> Advanced**.
  2. Close SteamVR, then add `"disableUberLink" : true,` inside the `"driver_vrlink"` block in `C:\Program Files (x86)\Steam\config\steamvr.vrsettings`.
  3. Start SteamVR and connect from the headset. Remove the PC setting before disabling or uninstalling the headset filter.

> [!WARNING]
> Option B (`disableUberLink`) **requires** the headset MTU-probe filter. Without it, the PC's plain UDP transport rejects the headset's first probe and kicks the headset with *"Wrong Streaming Key (Please re-launch)"* about one second after connecting.

## Uninstall

Toggle **Single-Link Operation** off in **Settings -> Cornice**, or remove Cornice completely from **Konsole**:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
```
