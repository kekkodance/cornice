#!/bin/sh
# Cornice uninstaller: removes all Cornice modules, helper daemon, UI, CLI links,
# drop-ins, and restores stock defaults.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/uninstall.sh | sh
#   ~/.local/share/cornice/uninstall.sh
set -eu

NO_RESTART=0
ROOT_PHASE=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --no-restart) NO_RESTART=1 ;;
        --root-phase) ROOT_PHASE=1 ;;
        -h|--help)
            echo "Usage: sh uninstall.sh [--no-restart]"
            exit 0
            ;;
        *) echo "Unknown option: $1" >&2; exit 1 ;;
    esac
    shift
done

log()  { printf '[cornice] %s\n' "$1"; }
warn() { printf '[cornice] WARNING: %s\n' "$1" >&2; }
die()  { printf '[cornice] ERROR: %s\n' "$1" >&2; exit 1; }

if [ "$ROOT_PHASE" -eq 1 ]; then
    [ "$(id -u)" -eq 0 ] || die "--root-phase must run as root."
    exec 8>/run/lock/cornice-root-install.lock
    flock -w 15 8 || die "Another Cornice system operation is in progress."

    log "Stopping Cornice system services..."
    for unit in cornice-slo-resume.service cornice-slo.service corniced.service corniced.socket; do
        if [ "$(systemctl show -p LoadState --value "$unit" 2>/dev/null || echo not-found)" = loaded ]; then
            systemctl disable --now "$unit" >/dev/null 2>&1 || true
        fi
    done

    if [ -f /run/cornice-slo/resume-pending ] && [ -x /var/lib/cornice/modules/slo/frame-slo-resume.sh ]; then
        bash /var/lib/cornice/modules/slo/frame-slo-resume.sh --recover || true
    fi
    if [ -f /run/cornice-slo/wifi.lock ] && [ -x /var/lib/cornice/modules/slo/frame-slo.sh ]; then
        bash /var/lib/cornice/modules/slo/frame-slo.sh --recover || true
    fi

    if command -v nft >/dev/null 2>&1; then
        for tbl in cornice_slo_qos cornice_slo_mtuprobe; do
            if nft list table inet "$tbl" >/dev/null 2>&1; then
                nft delete table inet "$tbl" >/dev/null 2>&1 || true
            fi
        done
    fi

    # Restore /etc/modprobe.d/ath12k.conf if owned by Cornice
    REBOOT_NOTE=0
    MODPROBE=/etc/modprobe.d/ath12k.conf
    MODPROBE_STATE=/var/lib/cornice/modules/slo/ath12k-override
    if [ -f "$MODPROBE_STATE/applied" ]; then
        if [ ! -L "$MODPROBE" ] && cmp -s "$MODPROBE_STATE/applied" "$MODPROBE"; then
            if [ -e "$MODPROBE_STATE/prior" ] || [ -L "$MODPROBE_STATE/prior" ]; then
                tmp_mp="$(mktemp /etc/modprobe.d/.cornice-ath12k.XXXXXX)"
                cp -aTf -- "$MODPROBE_STATE/prior" "$tmp_mp"
                mv -Tf -- "$tmp_mp" "$MODPROBE"
            else
                rm -f -- "$MODPROBE"
            fi
            REBOOT_NOTE=1
        else
            warn "$MODPROBE was changed outside Cornice; leaving it untouched."
        fi
    fi

    # Remove Fix DAC Sleep dsp_service drop-in and restart dsp_service
    DSP_DROPIN=/etc/systemd/system/dsp_service.service.d/10-cornice-fixdacsleep.conf
    DSP_RESTART=0
    if [ -e "$DSP_DROPIN" ] || [ -L "$DSP_DROPIN" ]; then
        rm -f -- "$DSP_DROPIN"
        rmdir /etc/systemd/system/dsp_service.service.d 2>/dev/null || true
        DSP_RESTART=1
    fi

    rm -f -- /etc/profile.d/cornice.sh \
             /etc/bashrc.d/cornice.sh \
             /etc/systemd/system/corniced.socket \
             /etc/systemd/system/sockets.target.wants/corniced.socket \
             /etc/systemd/system/corniced.service \
             /etc/systemd/system/cornice-slo.service \
             /etc/systemd/system/multi-user.target.wants/cornice-slo.service \
             /etc/systemd/system/cornice-slo-resume.service \
             /etc/systemd/system/suspend.target.wants/cornice-slo-resume.service \
             /etc/default/cornice-slo \
             /etc/atomic-update.conf.d/cornice.conf \
             /run/cornice-slo.log
    rm -rf -- /var/lib/cornice /run/cornice /run/cornice-slo

    systemctl daemon-reload
    if [ "$DSP_RESTART" -eq 1 ] && systemctl is-active --quiet dsp_service.service 2>/dev/null; then
        systemctl restart dsp_service.service || warn "dsp_service restart failed; reboot recommended."
    fi
    log "Removed Cornice system helper and root modules."
    if [ "$REBOOT_NOTE" -eq 1 ]; then
        log "Reboot to apply the restored ath12k module configuration."
    fi
    exit 0
fi

if [ "$(id -u)" -eq 0 ]; then
    die "Do not run uninstall.sh directly with sudo; run as your regular user."
fi

USER_SHARE="${XDG_DATA_HOME:-${HOME}/.local/share}/cornice"
USER_CONFIG="${XDG_CONFIG_HOME:-${HOME}/.config}/cornice"
USER_STATE="${XDG_STATE_HOME:-${HOME}/.local/state}/cornice"
SYSTEMD_USER_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"
STEAMVR_DROPIN="${SYSTEMD_USER_DIR}/steamvr.service.d/zz-cornice-steamvr.conf"
STEAMVR_DROPIN_LEGACY="${SYSTEMD_USER_DIR}/steamvr.service.d/zz-cornice-rechargeables.conf"
ARCTURUS_DROPIN="${SYSTEMD_USER_DIR}/arcturus-camera-control.service.d/zz-cornice-arcturus.conf"
PASSTRUE_JSON="${HOME}/.local/share/vulkan/implicit_layer.d/VkLayer_frame_passtrue.json"

systemctl_user() {
    USER_RUNTIME_DIR="/run/user/$(id -u)"
    USER_BUS_ADDR="unix:path=${USER_RUNTIME_DIR}/bus"
    if [ -S "${USER_RUNTIME_DIR}/bus" ] && { [ "${XDG_RUNTIME_DIR:-}" != "$USER_RUNTIME_DIR" ] || [ "${DBUS_SESSION_BUS_ADDRESS:-}" != "$USER_BUS_ADDR" ]; }; then
        XDG_RUNTIME_DIR="$USER_RUNTIME_DIR" DBUS_SESSION_BUS_ADDRESS="$USER_BUS_ADDR" systemctl --user "$@"
    else
        systemctl --user "$@"
    fi
}

# Authenticate before changing any user files. Otherwise a cancelled sudo
# prompt leaves a running system helper with no UI or CLI.
if [ -d /var/lib/cornice ] || [ -f /etc/systemd/system/corniced.socket ]; then
    sudo -v || die "Could not obtain sudo access; nothing was removed."
fi

STEAMVR_RESTART=0
ARCTURUS_RESTART=0
log "Stopping Cornice user services..."
systemctl_user stop cornice-updater.service 2>/dev/null || true
systemctl_user disable --now cornice-ui.service 2>/dev/null || true
systemctl_user disable --now cornice-cheapdac.service 2>/dev/null || true

if [ -f "${USER_CONFIG}/laser-first/enabled" ]; then
    log "Restoring stock SteamVR dashboard gamepad-first default..."
    if [ -x /var/lib/cornice/bin/cornice ]; then
        /var/lib/cornice/bin/cornice disable --no-restart laser-first >/dev/null 2>&1 || true
    elif [ -x "${USER_SHARE}/modules/laser-first/cornice-laser-first" ]; then
        "${USER_SHARE}/modules/laser-first/cornice-laser-first" set remove >/dev/null 2>&1 || true
    fi
fi

if [ -e "$STEAMVR_DROPIN" ] || [ -L "$STEAMVR_DROPIN" ] || \
   [ -e "$STEAMVR_DROPIN_LEGACY" ] || [ -L "$STEAMVR_DROPIN_LEGACY" ]; then
    rm -f -- "$STEAMVR_DROPIN" "$STEAMVR_DROPIN_LEGACY"
    rmdir "${SYSTEMD_USER_DIR}/steamvr.service.d" 2>/dev/null || true
    STEAMVR_RESTART=1
fi

if [ -e "$ARCTURUS_DROPIN" ] || [ -L "$ARCTURUS_DROPIN" ]; then
    rm -f -- "$ARCTURUS_DROPIN"
    rmdir "${SYSTEMD_USER_DIR}/arcturus-camera-control.service.d" 2>/dev/null || true
    ARCTURUS_RESTART=1
fi

if [ -f "$PASSTRUE_JSON" ] && grep -Fq "VK_LAYER_FRAME_passtrue" "$PASSTRUE_JSON"; then
    rm -f -- "$PASSTRUE_JSON"
    STEAMVR_RESTART=1
fi

rm -f -- "${HOME}/.local/bin/cornice" \
         "${SYSTEMD_USER_DIR}/cornice-ui.service" \
         "${SYSTEMD_USER_DIR}/graphical-session.target.wants/cornice-ui.service" \
         "${SYSTEMD_USER_DIR}/cornice-cheapdac.service" \
         "${SYSTEMD_USER_DIR}/default.target.wants/cornice-cheapdac.service"

# Remove root components if installed
if [ -d /var/lib/cornice ] || [ -f /etc/systemd/system/corniced.socket ]; then
    SELF_PATH=""
    if [ -f "$0" ]; then
        SELF_PATH="$0"
    elif [ -f "$USER_SHARE/uninstall.sh" ]; then
        SELF_PATH="$USER_SHARE/uninstall.sh"
    elif [ -f /var/lib/cornice/uninstall.sh ]; then
        SELF_PATH=/var/lib/cornice/uninstall.sh
    fi
    if [ -n "$SELF_PATH" ]; then
        log "Removing Cornice system helper & root modules (sudo required)..."
        sudo sh "$SELF_PATH" --root-phase
    fi
fi

rm -rf -- "$USER_SHARE" "$USER_CONFIG" "$USER_STATE" \
          "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/frame-passtrue" \
          "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/cornice-laser-first" \
          "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/cornice-arcturus-wb" \
          "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/cornice-fresh-paint"

systemctl_user daemon-reload
systemctl_user reset-failed cornice-ui.service cornice-cheapdac.service 2>/dev/null || true

if [ "$STEAMVR_RESTART" -eq 1 ] && [ "$NO_RESTART" -eq 0 ] && \
   systemctl_user is-active --quiet steamvr.service 2>/dev/null; then
    log "Restarting steamvr.service to unload drivers..."
    systemctl_user restart steamvr.service || warn "Restart SteamVR manually to unload drivers."
fi

if [ "$ARCTURUS_RESTART" -eq 1 ] && [ "$NO_RESTART" -eq 0 ] && \
   systemctl_user is-active --quiet arcturus-camera-control.service 2>/dev/null; then
    log "Restarting arcturus-camera-control.service to unload hooks..."
    systemctl_user restart arcturus-camera-control.service || warn "Restart Arcturus CameraControl manually to unload hooks."
fi

log "Cornice has been completely removed. Restart Steam (or reboot) to clear the injected Settings tab from memory."
