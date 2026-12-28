<div align="center">
  <img src="../../assets/modules/arcturus-tweaks.svg" width="96" height="96" alt="Arcturus Tweaks logo" />
  <h1>Arcturus Tweaks</h1>
</div>

Adds native white balance controls, VR notification sizing, and a live front-camera LED preview directly inside the **Arcturus Vision Camera** app on Steam Frame. *(Not affiliated with Arcturus Vision.)*

- **White balance controls (Passthrough tab)**: adds `Temperature (K)` (`2800 K - 7000 K`) and `White balance` (`Auto`, `Tamed`, `Manual`) controls right below `Vertical framing`, using Arcturus's own factory-calibrated IMX616 color matrix and gains. **Tamed** keeps Auto white balance running smoothly between `3500 K` and `5500 K` to stop extreme orange or blue swings; **Manual** locks color temperature to your chosen Kelvin value. All controls grey out automatically in IR mode.
- **VR notification size slider (Night Vision Toggle tab)**: scales all Arcturus Vision Camera VR HUD notifications from `20%` to `120%` (default `100%`) live via OpenVR overlay sizing.
- **Holiday Mode live LED preview (Holiday Mode tab)**: renders a live preview of the front camera LEDs inside the app so you can see LED patterns without taking the headset off.
- **Auto-sized window**: expands the Camera Control window height automatically so all settings stay visible without scrolling.
- **Zero SteamVR restarts**: only loads into `arcturus-camera-control.service`, so toggling or updating restarts Camera Control in ~2 seconds without touching SteamVR.

## Install

Arcturus Tweaks is included in [Cornice](../../README.md). Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable arcturus-tweaks
```

You can toggle individual features or adjust presets anytime in **Settings -> Cornice -> Arcturus Tweaks -> Advanced**, or directly inside Arcturus Camera Control in VR.

## How it works

**[camera_control_hook.c](camera_control_hook.c)** + **[arcturus_math.h](arcturus_math.h)** -> `libcornice_arcturus_ui.so`

- Loaded only into `arcturus-camera-control.service` via `~/.config/systemd/user/arcturus-camera-control.service.d/zz-cornice-arcturus.conf`.
- Resolves GTK3, GLib, Cairo, and OpenVR symbols dynamically at runtime with no extra system dependencies.
- Interposes the 92-byte ISP configuration load from `libAV1ExternalCameraProvider.so` to apply `Tamed` bounds or `Manual` Kelvin overrides cleanly without modifying any installed app files.
- Scales `com.arcturusvision.CameraPreview.ir-countdown.0` and `.1` via `IVROverlay_028` and reads `/sys/bus/i2c/drivers/arcimx616/0-001a/led_status` only while the Holiday Mode preview widget is visible.

## Uninstall

Toggle **Arcturus Tweaks** off in **Settings -> Cornice**, or remove Cornice completely from **Konsole**:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
```
