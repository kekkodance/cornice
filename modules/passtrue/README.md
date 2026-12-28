<div align="center">
  <img src="../../assets/modules/passtrue.svg" width="96" height="96" alt="PassTrue logo" />
  <h1>PassTrue</h1>
</div>

<img width="1078" alt="Desktop colors with SteamVR's green key and with PassTrue" src="assets/comparison.svg" />

Fixes washed-out greens on your **Steam Frame** when viewing your PC desktop in **passthrough** over Steam Link VR.

- **Full-color desktop**: keeps greens in your wallpaper, games, and taskbar icons intact without making them transparent
- **Cleaner window edges**: prevents nearby icons from bleeding color into the taskbar as you move away from the desktop
- **Automatic fallback**: falls back to SteamVR's default passthrough when connecting to a PC without the companion installed
- **Non-destructive**: leaves Valve's original files untouched on both devices

> [!WARNING]
> Install PassTrue on **both** your Steam Frame and your **Windows PC**, in that order. The PC uses a special marker color for transparent areas. Without the matching headset layer enabled, you may see red instead of passthrough.

## Install

### 1. Steam Frame

Disconnect from your PC, open **Konsole** on your Steam Frame, and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable passtrue
```

### 2. Windows PC

Close **SteamVR**, open **PowerShell** on your Windows PC, and run:

```powershell
irm https://raw.githubusercontent.com/kekkodance/cornice/main/install-passtrue-pc.ps1 | iex
```

Then connect from your headset through **Steam Link**, enable passthrough, and open your desktop. You can toggle **PassTrue** or inspect shader patch status anytime in **Settings -> Cornice**.

## How it works

1. **[pc/src/d3d11_proxy.c](pc/src/d3d11_proxy.c)** + **[pc/src/shader_patch.c](pc/src/shader_patch.c)** -> `d3d11.dll`
   - SteamVR normally reserves green for passthrough and desaturates greens on your desktop so they don't turn transparent.
   - PassTrue patches the shaders in `vrcompositor.exe` and `vrserver.exe` to mark transparent areas with a value outside normal desktop colors in the video stream.
   - Adds a small `16x16` marker in the corner of each passthrough frame so the headset knows when the PC companion is active.

2. **[frame/src/layer.c](frame/src/layer.c)** + **[frame/src/spirv_patch.c](frame/src/spirv_patch.c)** -> `libVkLayer_frame_passtrue.so`
   - Loaded into `vrcompositor` through a Vulkan implicit layer in `~/.local/share/vulkan/implicit_layer.d/`.
   - Checks for the marker, reconstructs window edges using local pixels, and leaves SteamVR's default chroma key in place when the marker is absent.

More details on the [root cause and color conversion math](docs/ROOT_CAUSE.md).

## Uninstall

Close **SteamVR**, open **PowerShell** on your Windows PC, and run:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\frame-passtrue\uninstall.ps1"
```

On your Steam Frame, toggle **PassTrue** off in **Settings -> Cornice**, or remove Cornice completely from **Konsole**:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
```
