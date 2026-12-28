<div align="center">
  <img src="../../assets/modules/cheapdac.svg" width="96" height="96" alt="I Have a Cheap DAC logo" />
  <h1>I Have a Cheap DAC</h1>
</div>

Prevents budget USB-C audio DACs from auto-muting and fading back in between sounds on Steam Frame.

- **Inaudible keep-alive**: plays a continuous `21 kHz` (`-48 dBFS`) stereo ultrasonic PipeWire stream to your USB DAC
- **Zero interference with headset speakers**: uses `node.dont-fallback` and `node.dont-move` so the tone only links to your USB DAC and stops automatically when disconnected
- **Instant toggle**: runs as a lightweight user service (`cornice-cheapdac.service`) with no SteamVR restart required

## Install

I Have a Cheap DAC is included in [Cornice](../../README.md). Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable cheapdac
```

Or enable it alongside **[Fix DAC Sleep](../fixdacsleep/README.md)**:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable fixdacsleep,cheapdac
```

## How it works

**[usb-dac-keepalive.sh](usb-dac-keepalive.sh)** + **[cornice-cheapdac.service](cornice-cheapdac.service)**

- Generates a loopable 10-second `21 kHz -48 dBFS` stereo PCM file (`48 kHz`, `s16`, integer cycle count).
- Targets the default USB loopback sink (or the only USB loopback sink when the default is elsewhere) and verifies both playback channels are linked.

## Uninstall

Toggle **I Have a Cheap DAC** off in **Settings -> Cornice**, or remove Cornice completely from **Konsole**:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
```
