<div align="center">
  <img src="../../assets/modules/fixdacsleep.svg" width="96" height="96" alt="Fix DAC Sleep logo" />
  <h1>Fix DAC Sleep</h1>
</div>

Workaround for Valve Steam Frame's USB-C DAC sleep bugs: stops the kernel Oops that hard-powers off the headset during battery suspend and recovers passive USB-C splitters/DACs on wake.

- **Zero kernel patches**: systemd configures an `LD_PRELOAD` guard for `dsp_service`
- **Guards battery-sleep unbind**: pins the Type-C port to sink and confirms the Qualcomm PMIC source regulator is off before allowing `dsp_service` to unbind the Type-C driver
- **Reliable wake recovery**: automatically nudges USB-C DRP (`preferred_role=none`, `sink -> dual`) if `Try.SNK` stalls your DAC/splitter in `TOGGLING` on resume
- **Survives SteamOS updates**: lives under `/etc/systemd/system/dsp_service.service.d/` and `/var/lib/cornice/`

> [!NOTE]
> This is a temporary userspace workaround until Valve fixes the upstream `tcpm_unregister_port()` -> `qcom_pmic_typec_set_vbus()` -> `tcpm_vbus_change()` NULL pointer dereference in the Steam Frame kernel. Once Valve ships a kernel fix, toggle Fix DAC Sleep off in **Settings -> Cornice**.

## Install

Fix DAC Sleep is included in [Cornice](../../README.md) (no build tools required). Open **Konsole** on your Steam Frame and run:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable fixdacsleep
```

If your USB DAC also auto-mutes and fades back in between sounds, enable **[I Have a Cheap DAC](../cheapdac/README.md)** as well:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh -s -- --enable fixdacsleep,cheapdac
```

## How it works

**[guard/typec_unbind_guard.c](guard/typec_unbind_guard.c)** -> `libtypec_unbind_guard.so`

- Loaded into `dsp_service` via `/etc/systemd/system/dsp_service.service.d/10-cornice-fixdacsleep.conf`.
- Intercepts `dsp_service`'s `system("echo \"c400000.spmi:pmic@7:typec@2b00\" > /sys/bus/platform/drivers/qcom,pmic-typec/unbind")` call during `PrepareForSleep`.
- Locates the Type-C port and its VBUS source regulator by their platform devices, allowing unbind only after confirming sink-only mode and sampling the regulator as disabled for at least `160 ms`.
- After a successful bind on wake, checks for a partner if the port was sourcing in dual-role mode before suspend; if missing, temporarily clears `preferred_role` and cycles `sink -> dual`, then restores `preferred_role`.
- Full kernel stack trace and TCPM logs are documented in [docs/ROOT_CAUSE.md](docs/ROOT_CAUSE.md).

## Uninstall

Toggle **Fix DAC Sleep** off in **Settings -> Cornice**, or remove Cornice completely from **Konsole**:

```sh
curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
```
