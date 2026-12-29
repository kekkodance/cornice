#!/bin/sh
# Cornice: Steam Frame mod manager installer.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/kekkodance/cornice/main/install.sh | sh
#   sh install.sh [--enable mod[,mod...]] [--no-restart]
#
# Installs Cornice (Settings -> Cornice UI, notifications, cornice CLI, and all 8
# modules). New modules start OFF by default unless passed to --enable; any
# previously installed standalone frame-rechargeables, frame-SLO, frame-fixDACsleep,
# or frame-passtrue copies are cleanly migrated and enabled automatically.
set -eu

DEFAULT_REPO=kekkodance/cornice
REPO="${CORNICE_REPO:-$DEFAULT_REPO}"
VERSION="${CORNICE_VERSION:-latest}"
EXPLICIT_VERSION="${CORNICE_VERSION:-}"

NO_RESTART=0
ROOT_PHASE=0
STAGE_DIR_ARG=""
ENABLE_MODS=""
MIGRATED_MODS=""

append_enable_mod() {
    old_ifs="$IFS"
    set -f
    IFS=','
    for raw in $1; do
        IFS="$old_ifs"
        norm="$(printf '%s' "$raw" | tr '[:upper:]' '[:lower:]')"
        case "$norm" in
            "") continue ;;
            rechargeables|frame-rechargeables) mod="rechargeables" ;;
            laser-first|laserfirst|laser_first|laser) mod="laser-first" ;;
            passtrue|frame-passtrue) mod="passtrue" ;;
            slo|frame-slo|single-link-operation) mod="slo" ;;
            fixdacsleep|frame-fixdacsleep|fix-dac-sleep) mod="fixdacsleep" ;;
            cheapdac|cheap-dac|i-have-a-cheap-dac) mod="cheapdac" ;;
            arcturus-tweaks|arcturustweaks|arcturus_tweaks|arcturus) mod="arcturus-tweaks" ;;
            fresh-paint|freshpaint|fresh_paint|vrsettings|vr-settings) mod="fresh-paint" ;;
            *)
                set +f
                echo "Unknown module for --enable: '$raw' (expected rechargeables, laser-first, passtrue, slo, fixdacsleep, cheapdac, arcturus-tweaks, fresh-paint)" >&2
                exit 1
                ;;
        esac
        case " $ENABLE_MODS " in
            *" $mod "*) ;;
            *) ENABLE_MODS="${ENABLE_MODS:+${ENABLE_MODS} }${mod}" ;;
        esac
    done
    IFS="$old_ifs"
    set +f
}

append_migrated_mod() {
    append_enable_mod "$1"
    case " $MIGRATED_MODS " in
        *" $1 "*) ;;
        *) MIGRATED_MODS="${MIGRATED_MODS:+${MIGRATED_MODS} }${1}" ;;
    esac
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --no-restart) NO_RESTART=1 ;;
        --enable)
            shift
            [ "$#" -gt 0 ] || { echo "--enable requires a module name" >&2; exit 1; }
            append_enable_mod "$1"
            ;;
        --enable=*)
            append_enable_mod "${1#--enable=}"
            ;;
        --root-phase)
            ROOT_PHASE=1
            shift
            STAGE_DIR_ARG="${1:-}"
            ;;
        -h|--help)
            sed -n '2,10p' "$0" 2>/dev/null || echo "Usage: sh install.sh [--enable mod[,mod...]] [--no-restart]"
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
    shift
done

if [ -z "${NO_COLOR:-}" ] && [ -t 1 ]; then
    C_RESET="$(printf '\033[0m')"
    C_BOLD="$(printf '\033[1m')"
    C_DIM="$(printf '\033[2m')"
    C_RED="$(printf '\033[31m')"
    C_GREEN="$(printf '\033[32m')"
    C_YELLOW="$(printf '\033[33m')"
    C_CYAN="$(printf '\033[36m')"
else
    C_RESET=""; C_BOLD=""; C_DIM=""; C_RED=""; C_GREEN=""; C_YELLOW=""; C_CYAN=""
fi

log()  { printf '%s[cornice]%s %s\n' "${C_CYAN}${C_BOLD}" "$C_RESET" "$1"; }
ok()   { printf '%s[cornice]%s %s%s%s\n' "${C_GREEN}${C_BOLD}" "$C_RESET" "$C_GREEN" "$1" "$C_RESET"; }
warn() { printf '%s[cornice]%s %s%s%s\n' "${C_YELLOW}${C_BOLD}" "$C_RESET" "$C_YELLOW" "$1" "$C_RESET"; }
die()  { printf '%s[cornice] ERROR:%s %s\n' "${C_RED}${C_BOLD}" "$C_RESET" "$1" >&2; exit 1; }

atomic_install() {
    src="$1"; dst="$2"; mode="$3"
    # Preserve live mappings of identical drivers on a reinstall.
    if [ ! -L "$dst" ] && [ -f "$dst" ] && [ "$(stat -c '%u:%a' "$dst")" = "$(id -u):${mode#0}" ] && cmp -s "$src" "$dst"; then
        return 0
    fi
    mkdir -p "$(dirname "$dst")"
    tmp="$(mktemp "$dst.tmp.XXXXXX")"
    cp -- "$src" "$tmp"
    chmod "$mode" "$tmp"
    mv -fT -- "$tmp" "$dst"
}

# ==============================================================================
# ROOT PHASE (invoked internally via sudo by the user phase)
# ==============================================================================
run_root_phase() {
    [ "$(id -u)" -eq 0 ] || die "Internal --root-phase must run as root."
    [ -n "$STAGE_DIR_ARG" ] && [ -d "$STAGE_DIR_ARG" ] || die "Missing staging directory."
    TARGET_USER="${CORNICE_TARGET_USER:-steamos}"
    TARGET_UID="${CORNICE_TARGET_UID:-$(id -u "$TARGET_USER")}"
    TARGET_GROUP="${CORNICE_TARGET_GROUP:-$(id -gn "$TARGET_USER")}"

    exec 8>/run/lock/cornice-root-install.lock
    flock -w 15 8 || die "Another Cornice system operation is in progress."

    SYS_LIB=/var/lib/cornice
    SYS_BIN="$SYS_LIB/bin/cornice"
    SYS_SLO="$SYS_LIB/modules/slo"
    SYS_FIXDAC="$SYS_LIB/modules/fixdacsleep"

    # 1. Uninstall any previous standalone root-level mods (frame-SLO, frame-wifi-fix, frame-fixDACsleep)
    legacy_root_found=0

    # --- Legacy frame-SLO & frame-wifi-fix ---
    if [ -d /var/lib/frame-slo ] || [ -f /etc/systemd/system/frame-slo.service ] || \
       [ -f /etc/systemd/system/frame-wifi-fix.service ] || [ -f /etc/default/frame-slo ]; then
        legacy_root_found=1
        log "Removing legacy standalone frame-SLO / Wi-Fi watcher..."
        # Preserve previous SLO settings for when the user enables SLO in Cornice (module still starts OFF).
        if [ -f /etc/default/frame-slo ] && [ ! -f /etc/default/cornice-slo ]; then
            atomic_install /etc/default/frame-slo /etc/default/cornice-slo 0644
        fi
        for unit in frame-slo-resume.service frame-slo.service frame-wifi-fix.service \
            steam-frame-regdom-watch.service wlan0-stream-watch.service; do
            if [ "$(systemctl show -p LoadState --value "$unit" 2>/dev/null || echo not-found)" = loaded ]; then
                systemctl disable --now "$unit" >/dev/null 2>&1 || true
            fi
        done
        if [ -f /run/frame-slo/resume-pending ] && [ -x /var/lib/frame-slo/frame-slo-resume.sh ]; then
            bash /var/lib/frame-slo/frame-slo-resume.sh --recover || true
        fi
        if [ -f /run/frame-slo/wifi.lock ] && [ -x /var/lib/frame-slo/frame-slo.sh ]; then
            bash /var/lib/frame-slo/frame-slo.sh --recover || true
        fi
        if command -v nft >/dev/null 2>&1; then
            for tbl in frame_slo_qos frame_slo_mtuprobe; do
                if nft list table inet "$tbl" >/dev/null 2>&1; then
                    nft delete table inet "$tbl" >/dev/null 2>&1 || true
                fi
            done
        fi
        # Restore stock /etc/modprobe.d/ath12k.conf if owned by legacy frame-SLO (since all modules start OFF).
        if [ -f /var/lib/frame-slo/ath12k-override/applied ]; then
            if [ ! -L /etc/modprobe.d/ath12k.conf ] && \
               cmp -s /var/lib/frame-slo/ath12k-override/applied /etc/modprobe.d/ath12k.conf; then
                if [ -e /var/lib/frame-slo/ath12k-override/prior ] || [ -L /var/lib/frame-slo/ath12k-override/prior ]; then
                    tmp_mp="$(mktemp /etc/modprobe.d/.cornice-ath12k.XXXXXX)"
                    cp -aTf -- /var/lib/frame-slo/ath12k-override/prior "$tmp_mp"
                    mv -Tf -- "$tmp_mp" /etc/modprobe.d/ath12k.conf
                else
                    rm -f -- /etc/modprobe.d/ath12k.conf
                fi
            fi
        elif [ -f /etc/modprobe.d/ath12k.conf ] && grep -Fq "SteamOS#2952" /etc/modprobe.d/ath12k.conf; then
            rm -f -- /etc/modprobe.d/ath12k.conf
        fi
        rm -f /etc/systemd/system/frame-slo.service \
              /etc/systemd/system/multi-user.target.wants/frame-slo.service \
              /etc/systemd/system/frame-slo-resume.service \
              /etc/systemd/system/suspend.target.wants/frame-slo-resume.service \
              /etc/systemd/system/hibernate.target.wants/frame-slo-resume.service \
              /etc/systemd/system/hybrid-sleep.target.wants/frame-slo-resume.service \
              /etc/systemd/system/suspend-then-hibernate.target.wants/frame-slo-resume.service \
              /etc/systemd/system/frame-wifi-fix.service \
              /etc/systemd/system/multi-user.target.wants/frame-wifi-fix.service \
              /etc/default/frame-slo \
              /etc/atomic-update.conf.d/frame-slo.conf \
              /etc/atomic-update.conf.d/frame-wifi-fix.conf \
              /run/frame-slo.log \
              /run/frame-slo.softap-laststate
        rm -rf -- /var/lib/frame-slo /var/lib/frame-wifi-fix /run/frame-slo
    fi

    # --- Legacy frame-fixDACsleep & frame-typec-guard ---
    dsp_needs_restart=0
    if [ -d /var/lib/frame-fixdacsleep ] || [ -d /var/lib/frame-typec-guard ] || \
       [ -e /etc/systemd/system/dsp_service.service.d/10-frame-fixdacsleep.conf ] || \
       [ -e /etc/systemd/system/dsp_service.service.d/10-typec-vbus-guard.conf ]; then
        legacy_root_found=1
        log "Removing legacy standalone frame-fixDACsleep..."
        if [ -e /etc/systemd/system/dsp_service.service.d/10-frame-fixdacsleep.conf ] || \
           [ -e /etc/systemd/system/dsp_service.service.d/10-typec-vbus-guard.conf ]; then
            rm -f -- /etc/systemd/system/dsp_service.service.d/10-frame-fixdacsleep.conf \
                     /etc/systemd/system/dsp_service.service.d/10-typec-vbus-guard.conf
            rmdir /etc/systemd/system/dsp_service.service.d 2>/dev/null || true
            dsp_needs_restart=1
        fi
        rm -rf -- /var/lib/frame-fixdacsleep /var/lib/frame-typec-guard
    fi

    if [ "$legacy_root_found" -eq 1 ]; then
        systemctl daemon-reload
        if [ "$dsp_needs_restart" -eq 1 ] && systemctl is-active --quiet dsp_service.service 2>/dev/null; then
            systemctl restart dsp_service.service || warn "Could not restart dsp_service after removing legacy guard."
        fi
    fi

    # 2. Install Cornice system binary, PATH profile drop-in, SLO & Fix DAC Sleep payloads (all disabled by default)
    install -d -m 0755 "$SYS_LIB/bin" "$SYS_SLO" "$SYS_FIXDAC" /etc/atomic-update.conf.d /etc/default /etc/systemd/system /etc/profile.d

    atomic_install "$STAGE_DIR_ARG/cornice" "$SYS_BIN" 0755
    cat > "$STAGE_DIR_ARG/cornice-profile.sh" <<'EOF'
case ":${PATH}:" in
    *:/var/lib/cornice/bin:*) ;;
    *) export PATH="/var/lib/cornice/bin:${PATH}" ;;
esac
EOF
    atomic_install "$STAGE_DIR_ARG/cornice-profile.sh" /etc/profile.d/cornice.sh 0644
    atomic_install "$STAGE_DIR_ARG/uninstall.sh" "$SYS_LIB/uninstall.sh" 0755
    atomic_install "$STAGE_DIR_ARG/status.sh" "$SYS_LIB/status.sh" 0755

    atomic_install "$STAGE_DIR_ARG/slo/frame-slo.sh" "$SYS_SLO/frame-slo.sh" 0755
    atomic_install "$STAGE_DIR_ARG/slo/frame-slo-resume.sh" "$SYS_SLO/frame-slo-resume.sh" 0755
    atomic_install "$STAGE_DIR_ARG/slo/cornice-slo.service" /etc/systemd/system/cornice-slo.service 0644
    atomic_install "$STAGE_DIR_ARG/slo/cornice-slo-resume.service" /etc/systemd/system/cornice-slo-resume.service 0644

    atomic_install "$STAGE_DIR_ARG/libtypec_unbind_guard.so" "$SYS_FIXDAC/libtypec_unbind_guard.so" 0755

    # Default SLO config (only if not already present / migrated)
    if [ ! -f /etc/default/cornice-slo ]; then
        cat > "$STAGE_DIR_ARG/cornice-slo.env" <<'EOF'
# Cornice Single-Link Operation runtime configuration
ROUTER_TEARDOWN_WLANAP=1
DONGLE_SUPPRESS_WLAN0=1
RELOAD_ATH12K_ON_RESUME=1
DISABLE_ASPM_ON_STREAM=1
TAG_VRLINK_UPLINK_QOS=1
DROP_VRLINK_MTU_PROBE=1
REGDOM_TARGET=""
EOF
        atomic_install "$STAGE_DIR_ARG/cornice-slo.env" /etc/default/cornice-slo 0644
    fi

    # Record owner UID, repo, signing key, and installed component versions
    printf '%s\n' "$TARGET_UID" > "$STAGE_DIR_ARG/owner-uid"
    atomic_install "$STAGE_DIR_ARG/owner-uid" "$SYS_LIB/owner-uid" 0644
    printf '%s\n' "$TARGET_USER" > "$STAGE_DIR_ARG/owner-user"
    atomic_install "$STAGE_DIR_ARG/owner-user" "$SYS_LIB/owner-user" 0644
    printf '%s\n' "$REPO" > "$STAGE_DIR_ARG/release-repo"
    atomic_install "$STAGE_DIR_ARG/release-repo" "$SYS_LIB/release-repo" 0644
    if [ -s "$STAGE_DIR_ARG/release-signing.pub" ]; then
        atomic_install "$STAGE_DIR_ARG/release-signing.pub" "$SYS_LIB/release-signing.pub" 0644
    fi
    if [ -s "$STAGE_DIR_ARG/installed-root.json" ]; then
        atomic_install "$STAGE_DIR_ARG/installed-root.json" "$SYS_LIB/installed.json" 0644
    fi

    # Install socket-activated corniced helper
    cat > "$STAGE_DIR_ARG/corniced.socket" <<EOF
[Unit]
Description=Cornice privileged system helper socket

[Socket]
ListenStream=/run/cornice/control.sock
DirectoryMode=0755
SocketUser=root
SocketGroup=${TARGET_GROUP}
SocketMode=0660
RemoveOnStop=yes

[Install]
WantedBy=sockets.target
EOF

    cat > "$STAGE_DIR_ARG/corniced.service" <<EOF
[Unit]
Description=Cornice privileged system helper daemon
Requires=corniced.socket

[Service]
Type=simple
ExecStart=${SYS_BIN} daemon
RuntimeDirectory=cornice
RuntimeDirectoryPreserve=yes
EOF

    atomic_install "$STAGE_DIR_ARG/corniced.socket" /etc/systemd/system/corniced.socket 0644
    atomic_install "$STAGE_DIR_ARG/corniced.service" /etc/systemd/system/corniced.service 0644

    # SteamOS atomic-update preservation list
    cat > "$STAGE_DIR_ARG/cornice-atomic.conf" <<'EOF'
# Preserve Cornice configuration, PATH profile, and units across SteamOS atomic updates.
/etc/profile.d/cornice.sh
/etc/modprobe.d/ath12k.conf
/etc/default/cornice-slo
/etc/systemd/system/corniced.socket
/etc/systemd/system/corniced.service
/etc/systemd/system/cornice-slo.service
/etc/systemd/system/cornice-slo-resume.service
/etc/systemd/system/dsp_service.service.d/10-cornice-fixdacsleep.conf
EOF
    atomic_install "$STAGE_DIR_ARG/cornice-atomic.conf" /etc/atomic-update.conf.d/cornice.conf 0644

    systemctl daemon-reload
    systemctl enable corniced.socket >/dev/null
    systemctl restart corniced.socket
    # Stop any running corniced instance so next connection picks up the new binary.
    systemctl stop corniced.service 2>/dev/null || true

    ok "Installed Cornice system helper (corniced.socket) and root modules."
    exit 0
}

if [ "$ROOT_PHASE" -eq 1 ]; then
    run_root_phase
fi

# ==============================================================================
# USER PHASE
# ==============================================================================
if [ "$(id -u)" -eq 0 ]; then
    die "Do not run install.sh directly with sudo; run as your regular user (it will invoke sudo when needed)."
fi

ARCH="$(uname -m)"
if [ "$ARCH" != "aarch64" ] && [ "${CORNICE_ALLOW_NON_AARCH64:-0}" != "1" ]; then
    die "Steam Frame is aarch64, detected '${ARCH}'. Set CORNICE_ALLOW_NON_AARCH64=1 to override."
fi

command -v flock >/dev/null 2>&1 || die "flock is required."

USER_SHARE="${XDG_DATA_HOME:-${HOME}/.local/share}/cornice"
USER_CONFIG="${XDG_CONFIG_HOME:-${HOME}/.config}/cornice"
USER_STATE="${XDG_STATE_HOME:-${HOME}/.local/state}/cornice"
SYSTEMD_USER_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"
LOCK_PATH="${USER_STATE}/operation.lock"

(umask 077; mkdir -p "$USER_STATE")
exec 9>>"$LOCK_PATH"
flock -n 9 || die "Another Cornice install, update, or uninstall is in progress."

# Validate REPO & VERSION
case "$REPO" in
    */*)
        case "$REPO" in
            */*/*|*..*|*[!A-Za-z0-9._/-]*|/*|*/|./*|*/.) die "Invalid CORNICE_REPO: '$REPO'." ;;
        esac
        ;;
    *) die "Invalid CORNICE_REPO: '$REPO'." ;;
esac
REPO="$(printf '%s' "$REPO" | tr '[:upper:]' '[:lower:]')"
if [ "$VERSION" != "latest" ]; then
    case "$VERSION" in
        v*[!A-Za-z0-9._-]*|*..*|v) die "Invalid CORNICE_VERSION: '$VERSION'." ;;
        v*) ;;
        *) die "Invalid CORNICE_VERSION: '$VERSION'." ;;
    esac
fi

# Verify sudo access up front before making any changes to the headset.
if ! sudo -n true 2>/dev/null; then
    if ! ( : </dev/tty ) 2>/dev/null; then
        die "sudo requires a terminal; run this installer from Konsole."
    fi
    pw_status="$(passwd -S "$(id -un)" 2>/dev/null | awk '{print $2}' || true)"
    case "$pw_status" in
        L|NP)
            warn "No SteamOS user password is set yet (required once for sudo)."
            log "Choose a password now (characters stay hidden as you type):"
            passwd </dev/tty || die "Password setup cancelled; nothing was changed."
            ;;
    esac
    log "Requesting sudo access for system helper installation..."
    sudo -v </dev/tty || die "sudo authentication failed; nothing was changed."
fi

systemctl_user() {
    USER_RUNTIME_DIR="/run/user/$(id -u)"
    USER_BUS_ADDR="unix:path=${USER_RUNTIME_DIR}/bus"
    if [ -S "${USER_RUNTIME_DIR}/bus" ] && { [ "${XDG_RUNTIME_DIR:-}" != "$USER_RUNTIME_DIR" ] || [ "${DBUS_SESSION_BUS_ADDRESS:-}" != "$USER_BUS_ADDR" ]; }; then
        XDG_RUNTIME_DIR="$USER_RUNTIME_DIR" DBUS_SESSION_BUS_ADDRESS="$USER_BUS_ADDR" systemctl --user "$@"
    else
        systemctl --user "$@"
    fi
}

wait_for_steamvr_health_window() {
    tracker="/run/user/$(id -u)/steamvr-short-session-tracker"
    if [ ! -f "$tracker" ] && [ -n "${XDG_RUNTIME_DIR:-}" ]; then
        tracker="${XDG_RUNTIME_DIR}/steamvr-short-session-tracker"
    fi
    if [ -f "$tracker" ]; then
        now="$(date +%s 2>/dev/null || printf '0')"
        mtime="$(date +%s -r "$tracker" 2>/dev/null || printf '0')"
        if [ "$now" -gt 0 ] && [ "$mtime" -gt 0 ]; then
            age=$((now - mtime))
            if [ "$age" -ge 0 ] && [ "$age" -lt 11 ]; then
                wait_sec=$((11 - age))
                log "Waiting ${wait_sec}s before restarting SteamVR (health-check guard)..."
                sleep "$wait_sec"
            fi
        fi
    fi
}

SCRIPT_DIR=""
case "$0" in
    *install.sh)
        if [ -f "$0" ]; then
            SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
        fi
        ;;
esac
if [ -n "$EXPLICIT_VERSION" ]; then
    SCRIPT_DIR=""
fi

TMP_DIR="$(mktemp -d)"
cleanup() {
    rm -rf -- "$TMP_DIR" || true
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

download_file() {
    curl -fsSL --proto '=https' --tlsv1.2 --connect-timeout 15 --max-time 60 "$1" -o "$2"
}

resolve_latest_version() {
    eff="$(curl -fsSLI --proto '=https' --tlsv1.2 --connect-timeout 10 --max-time 20 \
        -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest" 2>/dev/null || true)"
    eff_lc="$(printf '%s' "$eff" | tr '[:upper:]' '[:lower:]')"
    prefix_lc="$(printf 'https://github.com/%s/releases/tag/' "$REPO" | tr '[:upper:]' '[:lower:]')"
    case "$eff_lc" in
        "${prefix_lc}"*)
            cand="${eff#*/releases/tag/}"
            case "$cand" in
                *[!A-Za-z0-9._-]*|*..*|v) ;;
                v*) printf '%s' "$cand" ;;
            esac
            ;;
    esac
}

# Stage all artifacts (either from local checkout or signed GitHub Release)
STAGE="$TMP_DIR/stage"
mkdir -p "$STAGE/laser-first" "$STAGE/slo" "$STAGE/cheapdac" "$STAGE/arcturus-tweaks" "$STAGE/fresh-paint"

LOCAL_MODE=0
if [ "${0##*/}" = install.sh ] && [ -n "$SCRIPT_DIR" ] && [ -f "$SCRIPT_DIR/components.json" ] && [ -d "$SCRIPT_DIR/modules" ]; then
    LOCAL_MODE=1
    log "Installing Cornice from local checkout: $SCRIPT_DIR"

    # 1) cornice binary
    if [ -f "$SCRIPT_DIR/dist/cornice" ]; then
        cp -- "$SCRIPT_DIR/dist/cornice" "$STAGE/cornice"
    elif [ -f "$SCRIPT_DIR/core/target/aarch64-unknown-linux-musl/release/cornice" ]; then
        cp -- "$SCRIPT_DIR/core/target/aarch64-unknown-linux-musl/release/cornice" "$STAGE/cornice"
    else
        die "Missing built cornice binary in dist/cornice. Run 'make aarch64' first."
    fi

    # 2) libframe_rechargeables.so
    if [ -f "$SCRIPT_DIR/dist/libframe_rechargeables.so" ]; then
        cp -- "$SCRIPT_DIR/dist/libframe_rechargeables.so" "$STAGE/libframe_rechargeables.so"
    elif command -v gcc >/dev/null 2>&1; then
        log "Compiling libframe_rechargeables.so locally..."
        gcc -Os -flto -Wall -Wextra -Werror -fPIC -fvisibility=hidden -ffunction-sections -fdata-sections \
            -shared "-Wl,--version-script=$SCRIPT_DIR/modules/rechargeables/driver/dlsym.map" \
            -Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,-z,max-page-size=4096 -Wl,--strip-all \
            -o "$STAGE/libframe_rechargeables.so" \
            "$SCRIPT_DIR/modules/rechargeables/driver/frame_rechargeables.c" -lpthread -ldl -lm
    else
        die "Missing dist/libframe_rechargeables.so and gcc is unavailable."
    fi

    # 2b) cornice-laser-first
    if [ -f "$SCRIPT_DIR/dist/cornice-laser-first" ]; then
        cp -- "$SCRIPT_DIR/dist/cornice-laser-first" "$STAGE/laser-first/cornice-laser-first"
    elif command -v gcc >/dev/null 2>&1; then
        log "Compiling cornice-laser-first locally..."
        gcc -std=gnu11 -Os -flto -Wall -Wextra -Werror -ffunction-sections -fdata-sections \
            -Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,--strip-all \
            -o "$STAGE/laser-first/cornice-laser-first" \
            "$SCRIPT_DIR/modules/laser-first/laser_first.c" -ldl
    else
        die "Missing dist/cornice-laser-first and gcc is unavailable."
    fi

    # 3) libVkLayer_frame_passtrue.so
    if [ -f "$SCRIPT_DIR/dist/libVkLayer_frame_passtrue.so" ]; then
        cp -- "$SCRIPT_DIR/dist/libVkLayer_frame_passtrue.so" "$STAGE/libVkLayer_frame_passtrue.so"
    elif command -v gcc >/dev/null 2>&1; then
        log "Compiling libVkLayer_frame_passtrue.so locally..."
        gcc -std=c11 -Os -flto -Wall -Wextra -Werror -fPIC -fvisibility=hidden -ffunction-sections -fdata-sections \
            -shared "-Wl,--version-script=$SCRIPT_DIR/modules/passtrue/frame/src/layer.map" \
            -Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,-z,max-page-size=4096 -Wl,--strip-all \
            -DPASSTRUE_COMMIT=local \
            -o "$STAGE/libVkLayer_frame_passtrue.so" \
            "$SCRIPT_DIR/modules/passtrue/frame/src/layer.c" \
            "$SCRIPT_DIR/modules/passtrue/frame/src/spirv_patch.c" -lpthread -lm
    else
        die "Missing dist/libVkLayer_frame_passtrue.so and gcc is unavailable."
    fi

    # 4) libtypec_unbind_guard.so
    if [ -f "$SCRIPT_DIR/dist/libtypec_unbind_guard.so" ]; then
        cp -- "$SCRIPT_DIR/dist/libtypec_unbind_guard.so" "$STAGE/libtypec_unbind_guard.so"
    elif command -v gcc >/dev/null 2>&1; then
        log "Compiling libtypec_unbind_guard.so locally..."
        gcc -std=gnu11 -Os -Wall -Wextra -Werror -shared -fPIC -Wl,--strip-all \
            -o "$STAGE/libtypec_unbind_guard.so" \
            "$SCRIPT_DIR/modules/fixdacsleep/guard/typec_unbind_guard.c" -ldl -pthread
    else
        die "Missing dist/libtypec_unbind_guard.so and gcc is unavailable."
    fi

    # 5) libcornice_arcturus_ui.so
    if [ -f "$SCRIPT_DIR/dist/libcornice_arcturus_ui.so" ]; then
        cp -- "$SCRIPT_DIR/dist/libcornice_arcturus_ui.so" "$STAGE/arcturus-tweaks/libcornice_arcturus_ui.so"
    elif command -v gcc >/dev/null 2>&1; then
        log "Compiling libcornice_arcturus_ui.so locally..."
        gcc -std=gnu11 -Os -flto -Wall -Wextra -Werror -fPIC -fvisibility=hidden -ffunction-sections -fdata-sections \
            -shared "-Wl,--version-script=$SCRIPT_DIR/modules/arcturus-tweaks/ui_hook.map" \
            -Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,-z,max-page-size=4096 -Wl,--strip-all \
            -o "$STAGE/arcturus-tweaks/libcornice_arcturus_ui.so" \
            "$SCRIPT_DIR/modules/arcturus-tweaks/camera_control_hook.c" -ldl -lm
    else
        die "Missing dist/libcornice_arcturus_ui.so and gcc is unavailable."
    fi

    # 6) libcornice_fresh_paint.so
    if [ -f "$SCRIPT_DIR/dist/libcornice_fresh_paint.so" ]; then
        cp -- "$SCRIPT_DIR/dist/libcornice_fresh_paint.so" "$STAGE/fresh-paint/libcornice_fresh_paint.so"
    elif command -v gcc >/dev/null 2>&1 && command -v python3 >/dev/null 2>&1; then
        log "Compiling libcornice_fresh_paint.so locally..."
        mkdir -p "$TMP_DIR/fresh-paint-gen"
        python3 "$SCRIPT_DIR/modules/fresh-paint/embed_assets.py" "$TMP_DIR/fresh-paint-gen/embedded_assets.h"
        gcc -std=gnu11 -Os -flto -Wall -Wextra -Werror -fPIC -fvisibility=hidden -ffunction-sections -fdata-sections \
            "-I$TMP_DIR/fresh-paint-gen" "-I$SCRIPT_DIR/modules/fresh-paint" \
            -shared "-Wl,--version-script=$SCRIPT_DIR/modules/fresh-paint/fresh_paint.map" \
            -Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,-z,max-page-size=4096 -Wl,--strip-all \
            -o "$STAGE/fresh-paint/libcornice_fresh_paint.so" \
            "$SCRIPT_DIR/modules/fresh-paint/fresh_paint_hook.c" -ldl -lpthread
    else
        die "Missing dist/libcornice_fresh_paint.so and gcc/python3 is unavailable."
    fi

    # 7) SLO & Cheap DAC scripts + maintenance scripts
    cp -- "$SCRIPT_DIR/modules/slo/frame-slo.sh" "$STAGE/slo/"
    cp -- "$SCRIPT_DIR/modules/slo/frame-slo-resume.sh" "$STAGE/slo/"
    cp -- "$SCRIPT_DIR/modules/slo/systemd/cornice-slo.service" "$STAGE/slo/"
    cp -- "$SCRIPT_DIR/modules/slo/systemd/cornice-slo-resume.service" "$STAGE/slo/"
    cp -- "$SCRIPT_DIR/modules/cheapdac/usb-dac-keepalive.sh" "$STAGE/cheapdac/"
    cp -- "$SCRIPT_DIR/uninstall.sh" "$STAGE/uninstall.sh"
    cp -- "$SCRIPT_DIR/status.sh" "$STAGE/status.sh"
    if [ -f "$SCRIPT_DIR/.github/release-signing.pub" ]; then
        cp -- "$SCRIPT_DIR/.github/release-signing.pub" "$STAGE/release-signing.pub"
    fi
    cp -- "$SCRIPT_DIR/components.json" "$STAGE/manifest.json"
    VERSION="local"
else
    # Signed GitHub Release installation
    command -v curl >/dev/null 2>&1 || die "curl is required."
    command -v sha256sum >/dev/null 2>&1 || die "sha256sum is required."
    command -v ssh-keygen >/dev/null 2>&1 || die "ssh-keygen is required to verify release signatures."

    # Load trusted Ed25519 signing key
    KEY_SRC="${CORNICE_RELEASE_KEY:-}"
    if [ -z "$KEY_SRC" ] && [ -f /var/lib/cornice/release-signing.pub ]; then
        KEY_SRC=/var/lib/cornice/release-signing.pub
    elif [ -z "$KEY_SRC" ] && [ -f "$USER_CONFIG/release-signing.pub" ]; then
        KEY_SRC="$USER_CONFIG/release-signing.pub"
    elif [ -z "$KEY_SRC" ] && [ "$REPO" = "$DEFAULT_REPO" ]; then
        download_file "https://raw.githubusercontent.com/${DEFAULT_REPO}/main/.github/release-signing.pub" \
            "$TMP_DIR/fetched-key.pub"
        KEY_SRC="$TMP_DIR/fetched-key.pub"
    fi
    [ -n "$KEY_SRC" ] && [ -s "$KEY_SRC" ] || die "No trusted Ed25519 release key available. Set CORNICE_RELEASE_KEY."
    LC_ALL=C awk '
        NF && ++lines == 1 && $1 == "ssh-ed25519" && $2 ~ /^[A-Za-z0-9+\/=]+$/ { pub = $1 " " $2 }
        END { if (lines != 1 || pub == "") exit 1; print pub }
    ' "$KEY_SRC" > "$STAGE/release-signing.pub" || die "Invalid Ed25519 public key."
    printf 'cornice %s\n' "$(cat "$STAGE/release-signing.pub")" > "$TMP_DIR/allowed_signers"

    read_top_json_field() {
        awk -v key="\"$2\"" '
            $0 ~ "^  " key "[[:space:]]*:" {
                sub(/^[^:]*:[[:space:]]*/, "")
                sub(/,[[:space:]]*$/, "")
                gsub(/^"|"$/, "")
                print; exit
            }
        ' "$1"
    }

    read_comp_json_field() {
        awk -v id="\"$2\"" -v key="\"$3\"" '
            $0 ~ "^[[:space:]]*" id "[[:space:]]*:[[:space:]]*[{]" { in_blk=1; next }
            in_blk && /^[[:space:]]*}/ { exit }
            in_blk && $0 ~ "^[[:space:]]*" key "[[:space:]]*:" {
                sub(/^[^:]*:[[:space:]]*/, "")
                sub(/,[[:space:]]*$/, "")
                gsub(/^"|"$/, "")
                print; exit
            }
        ' "$1"
    }

    verify_tag_sums() {
        t_tag="$1"
        t_dir="$TMP_DIR/tags/$t_tag"
        if [ -f "$t_dir/verified" ]; then
            return 0
        fi
        case "$t_tag" in
            ""|*..*|*[!A-Za-z0-9._-]*) die "Invalid release tag in catalog: '$t_tag'." ;;
        esac
        mkdir -p "$t_dir"
        t_base="https://github.com/${REPO}/releases/download/${t_tag}"
        download_file "${t_base}/SHA256SUMS.txt" "$t_dir/SHA256SUMS.txt"
        download_file "${t_base}/SHA256SUMS.txt.sig" "$t_dir/SHA256SUMS.txt.sig"
        [ "$(head -n 1 "$t_dir/SHA256SUMS.txt")" = "# cornice $REPO $t_tag" ] || \
            die "Release manifest for ${t_tag} identifies a different repository or version."
        ssh-keygen -Y verify -f "$TMP_DIR/allowed_signers" -I cornice -n cornice-release \
            -s "$t_dir/SHA256SUMS.txt.sig" < "$t_dir/SHA256SUMS.txt" >/dev/null || \
            die "Ed25519 release signature verification failed for ${t_tag}."
        : > "$t_dir/verified"
    }

    download_verified_asset() {
        a_tag="$1"; a_asset="$2"; a_expected="${3:-}"
        a_sums="$TMP_DIR/tags/${a_tag}/SHA256SUMS.txt"
        a_hash="$(awk -v asset="$a_asset" 'length($1)==64 && $1 ~ /^[0-9a-fA-F]+$/ && NF==2 && ($2==asset || $2=="*" asset) {
            print tolower($1); n++
        } END { exit n != 1 }' "$a_sums")" || die "Missing checksum for ${a_asset} in ${a_tag}/SHA256SUMS.txt."
        if [ -n "$a_expected" ]; then
            a_exp_lc="$(printf '%s' "$a_expected" | tr '[:upper:]' '[:lower:]')"
            [ "$a_hash" = "$a_exp_lc" ] || die "Catalog SHA-256 mismatch for ${a_asset} (${a_tag})."
        fi
        download_file "https://github.com/${REPO}/releases/download/${a_tag}/${a_asset}" "$TMP_DIR/${a_asset}"
        printf '%s  %s\n' "$a_hash" "$a_asset" > "$TMP_DIR/check-one.sha256"
        (cd "$TMP_DIR" && sha256sum -c check-one.sha256 >/dev/null) || \
            die "SHA-256 verification failed for ${a_asset}."
    }

    USE_CATALOG=0
    if [ "$VERSION" = "latest" ]; then
        CHANNEL="${CORNICE_CHANNEL:-stable}"
        case "$CHANNEL" in
            stable) CATALOG_FILE="catalog.json" ;;
            prerelease) CATALOG_FILE="catalog-prerelease.json" ;;
            *) die "Invalid CORNICE_CHANNEL: '$CHANNEL' (expected stable or prerelease)." ;;
        esac
        CATALOG_BASE="https://raw.githubusercontent.com/${REPO}/main"
        cat_code="$(curl -sSL --proto '=https' --tlsv1.2 --connect-timeout 15 --max-time 60 \
            -w '%{http_code}' "${CATALOG_BASE}/${CATALOG_FILE}" -o "$TMP_DIR/catalog.json")" || \
            die "Failed to fetch ${CATALOG_FILE} from ${REPO}."
        if [ "$cat_code" = "200" ]; then
            USE_CATALOG=1
            download_file "${CATALOG_BASE}/${CATALOG_FILE}.sig" "$TMP_DIR/catalog.json.sig"
            ssh-keygen -Y verify -f "$TMP_DIR/allowed_signers" -I cornice -n cornice-catalog \
                -s "$TMP_DIR/catalog.json.sig" < "$TMP_DIR/catalog.json" >/dev/null || \
                die "Ed25519 catalog signature verification failed."
            [ "$(read_top_json_field "$TMP_DIR/catalog.json" schema)" = "2" ] || \
                die "Unsupported catalog schema version."
            cat_repo="$(read_top_json_field "$TMP_DIR/catalog.json" repo | tr '[:upper:]' '[:lower:]')"
            [ "$cat_repo" = "$REPO" ] || die "Signed catalog identifies a different repository."
            [ "$(read_top_json_field "$TMP_DIR/catalog.json" channel)" = "$CHANNEL" ] || \
                die "Signed catalog identifies a different release channel."
            ok "Verified Ed25519 signed component catalog (${CHANNEL})."

            CORE_TAG="$(read_comp_json_field "$TMP_DIR/catalog.json" core tag)"
            [ -n "$CORE_TAG" ] || die "Signed catalog missing core tag."
            VERSION="$CORE_TAG"
            log "Downloading Cornice (${CORE_TAG}) and latest signed modules from ${REPO}..."

            for cid in core rechargeables laser-first passtrue slo fixdacsleep cheapdac arcturus-tweaks fresh-paint; do
                c_tag="$(read_comp_json_field "$TMP_DIR/catalog.json" "$cid" tag)"
                c_art="$(read_comp_json_field "$TMP_DIR/catalog.json" "$cid" artifact)"
                c_sha="$(read_comp_json_field "$TMP_DIR/catalog.json" "$cid" sha256)"
                if [ -z "$c_tag" ] && { [ "$cid" = "fresh-paint" ] || [ "$cid" = "laser-first" ]; }; then
                    continue
                fi
                [ -n "$c_tag" ] && [ -n "$c_art" ] && [ -n "$c_sha" ] || \
                    die "Signed catalog incomplete for component '${cid}'."
                verify_tag_sums "$c_tag"
                download_verified_asset "$c_tag" "$c_art" "$c_sha"
            done
            for script_asset in install.sh uninstall.sh status.sh; do
                download_verified_asset "$CORE_TAG" "$script_asset"
            done
            cp -- "$TMP_DIR/catalog.json" "$STAGE/manifest.json"
        elif [ "$cat_code" != "404" ]; then
            die "Failed to fetch ${CATALOG_FILE} from ${REPO} (HTTP ${cat_code})."
        fi
    fi

    if [ "$USE_CATALOG" = 0 ]; then
        if [ "$VERSION" = "latest" ]; then
            VERSION="$(resolve_latest_version)"
            [ -n "$VERSION" ] || die "Could not resolve latest release tag for $REPO."
        fi
        log "Downloading Cornice ${VERSION} from ${REPO}..."
        verify_tag_sums "$VERSION"
        ok "Verified Ed25519 release signature for ${VERSION}."
        for asset in manifest.json cornice libframe_rechargeables.so libVkLayer_frame_passtrue.so libtypec_unbind_guard.so cornice-slo.tar.gz cornice-cheapdac.tar.gz install.sh uninstall.sh status.sh; do
            download_verified_asset "$VERSION" "$asset"
        done
        if awk '$2=="libcornice_arcturus_ui.so" || $2=="*libcornice_arcturus_ui.so" { f=1 } END { exit !f }' "$TMP_DIR/tags/${VERSION}/SHA256SUMS.txt"; then
            download_verified_asset "$VERSION" "libcornice_arcturus_ui.so"
        fi
        if awk '$2=="libcornice_fresh_paint.so" || $2=="*libcornice_fresh_paint.so" { f=1 } END { exit !f }' "$TMP_DIR/tags/${VERSION}/SHA256SUMS.txt"; then
            download_verified_asset "$VERSION" "libcornice_fresh_paint.so"
        fi
        if awk '$2=="cornice-laser-first" || $2=="*cornice-laser-first" { f=1 } END { exit !f }' "$TMP_DIR/tags/${VERSION}/SHA256SUMS.txt"; then
            download_verified_asset "$VERSION" "cornice-laser-first"
        fi
        cp -- "$TMP_DIR/manifest.json" "$STAGE/manifest.json"
    fi

    cp -- "$TMP_DIR/cornice" "$STAGE/cornice"
    cp -- "$TMP_DIR/libframe_rechargeables.so" "$STAGE/libframe_rechargeables.so"
    cp -- "$TMP_DIR/libVkLayer_frame_passtrue.so" "$STAGE/libVkLayer_frame_passtrue.so"
    cp -- "$TMP_DIR/libtypec_unbind_guard.so" "$STAGE/libtypec_unbind_guard.so"
    cp -- "$TMP_DIR/uninstall.sh" "$STAGE/uninstall.sh"
    cp -- "$TMP_DIR/status.sh" "$STAGE/status.sh"
    tar -xzf "$TMP_DIR/cornice-cheapdac.tar.gz" -C "$STAGE/cheapdac"
    tar -xzf "$TMP_DIR/cornice-slo.tar.gz" -C "$STAGE/slo"
    if [ -f "$TMP_DIR/libcornice_arcturus_ui.so" ]; then
        cp -- "$TMP_DIR/libcornice_arcturus_ui.so" "$STAGE/arcturus-tweaks/libcornice_arcturus_ui.so"
    fi
    if [ -f "$TMP_DIR/libcornice_fresh_paint.so" ]; then
        cp -- "$TMP_DIR/libcornice_fresh_paint.so" "$STAGE/fresh-paint/libcornice_fresh_paint.so"
    fi
    if [ -f "$TMP_DIR/cornice-laser-first" ]; then
        cp -- "$TMP_DIR/cornice-laser-first" "$STAGE/laser-first/cornice-laser-first"
    fi
fi

# Generate installed component ledgers (root & user) with exact versions & SHA-256s
sha_of() {
    if [ -f "$1" ] && command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    fi
}
CORNICE_VER="0.1.0"
if [ -f "$STAGE/manifest.json" ]; then
    # Extract component fields from manifest.json / catalog.json / components.json
    read_manifest_field() {
        awk -v id="\"$1\"" -v key="\"$2\"" '
            $0 ~ "^[[:space:]]*" id "[[:space:]]*:[[:space:]]*[{]" { in_blk=1; next }
            in_blk && /^[[:space:]]*}/ { exit }
            in_blk && $0 ~ "^[[:space:]]*" key "[[:space:]]*:" {
                sub(/^[^:]*:[[:space:]]*/, "")
                sub(/,[[:space:]]*$/, "")
                gsub(/^"|"$/, "")
                print; exit
            }
        ' "$STAGE/manifest.json"
    }
    V_CORE="$(read_manifest_field core version)"; V_CORE="${V_CORE:-$CORNICE_VER}"
    V_RECH="$(read_manifest_field rechargeables version)"; V_RECH="${V_RECH:-0.2.2}"
    V_LASER_FIRST="$(read_manifest_field laser-first version)"
    V_PT="$(read_manifest_field passtrue version)"; V_PT="${V_PT:-0.1.2}"
    V_PT_PC="$(read_manifest_field passtrue pc_companion_version)"; V_PT_PC="${V_PT_PC:-$V_PT}"
    V_SLO="$(read_manifest_field slo version)"; V_SLO="${V_SLO:-0.1.0}"
    V_FIXDAC="$(read_manifest_field fixdacsleep version)"; V_FIXDAC="${V_FIXDAC:-0.1.0}"
    V_CHEAP="$(read_manifest_field cheapdac version)"; V_CHEAP="${V_CHEAP:-0.1.0}"
    V_ARCTURUS="$(read_manifest_field arcturus-tweaks version)"
    V_FRESH_PAINT="$(read_manifest_field fresh-paint version)"
else
    V_CORE="0.1.0"; V_RECH="0.2.2"; V_LASER_FIRST="0.1.0"; V_PT="0.1.2"; V_PT_PC="0.1.2"; V_SLO="0.1.0"; V_FIXDAC="0.1.0"; V_CHEAP="0.1.0"; V_ARCTURUS="0.1.0"; V_FRESH_PAINT="0.1.0"
fi

LASER_FIRST_JSON_ENTRY=""
if [ -f "$STAGE/laser-first/cornice-laser-first" ]; then
    V_LASER_FIRST="${V_LASER_FIRST:-0.1.0}"
    LASER_FIRST_JSON_ENTRY=",
    \"laser-first\": {\"version\": \"${V_LASER_FIRST}\", \"sha256\": \"$(sha_of "$STAGE/laser-first/cornice-laser-first")\"}"
fi

ARCTURUS_JSON_ENTRY=""
if [ -f "$STAGE/arcturus-tweaks/libcornice_arcturus_ui.so" ]; then
    V_ARCTURUS="${V_ARCTURUS:-0.1.0}"
    ARCTURUS_JSON_ENTRY=",
    \"arcturus-tweaks\": {\"version\": \"${V_ARCTURUS}\", \"sha256\": \"$(sha_of "$STAGE/arcturus-tweaks/libcornice_arcturus_ui.so")\"}"
fi

FRESH_PAINT_JSON_ENTRY=""
if [ -f "$STAGE/fresh-paint/libcornice_fresh_paint.so" ]; then
    V_FRESH_PAINT="${V_FRESH_PAINT:-0.1.0}"
    FRESH_PAINT_JSON_ENTRY=",
    \"fresh-paint\": {\"version\": \"${V_FRESH_PAINT}\", \"sha256\": \"$(sha_of "$STAGE/fresh-paint/libcornice_fresh_paint.so")\"}"
fi

cat > "$STAGE/installed-user.json" <<EOF
{
  "schema": 1,
  "components": {
    "rechargeables": {"version": "${V_RECH}", "sha256": "$(sha_of "$STAGE/libframe_rechargeables.so")"}${LASER_FIRST_JSON_ENTRY},
    "passtrue": {"version": "${V_PT}", "sha256": "$(sha_of "$STAGE/libVkLayer_frame_passtrue.so")", "pc_companion_version": "${V_PT_PC}"},
    "cheapdac": {"version": "${V_CHEAP}", "sha256": "$(sha_of "$TMP_DIR/cornice-cheapdac.tar.gz")"}${ARCTURUS_JSON_ENTRY}${FRESH_PAINT_JSON_ENTRY}
  }
}
EOF
cat > "$STAGE/installed-root.json" <<EOF
{
  "schema": 1,
  "components": {
    "core": {"version": "${V_CORE}", "sha256": "$(sha_of "$STAGE/cornice")"},
    "slo": {"version": "${V_SLO}", "sha256": "$(sha_of "$TMP_DIR/cornice-slo.tar.gz")"},
    "fixdacsleep": {"version": "${V_FIXDAC}", "sha256": "$(sha_of "$STAGE/libtypec_unbind_guard.so")"}
  }
}
EOF

# Detect legacy standalone root mods before --root-phase removes them so they stay enabled in Cornice.
if [ -d /var/lib/frame-slo ] || [ -f /etc/systemd/system/frame-slo.service ]; then
    append_migrated_mod slo
fi
if [ -d /var/lib/frame-fixdacsleep ] || [ -d /var/lib/frame-typec-guard ] || \
   [ -e /etc/systemd/system/dsp_service.service.d/10-frame-fixdacsleep.conf ] || \
   [ -e /etc/systemd/system/dsp_service.service.d/10-typec-vbus-guard.conf ]; then
    append_migrated_mod fixdacsleep
fi

# ==============================================================================
# INSTALL CORNICE (ROOT HELPER + USER SPACE)
# ==============================================================================
if [ "$LOCAL_MODE" = 1 ]; then
    ROOT_SCRIPT="$SCRIPT_DIR/install.sh"
elif [ -f "$TMP_DIR/install.sh" ]; then
    ROOT_SCRIPT="$TMP_DIR/install.sh"
else
    die "Verified install.sh is missing for system helper setup."
fi
log "Installing Cornice system helper & root modules..."
sudo env \
    "CORNICE_REPO=${REPO}" \
    "CORNICE_TARGET_USER=$(id -un)" \
    "CORNICE_TARGET_UID=$(id -u)" \
    "CORNICE_TARGET_GROUP=$(id -gn)" \
    "NO_COLOR=${NO_COLOR:-}" \
    sh "$ROOT_SCRIPT" --root-phase "$STAGE"
CORNICE_EXEC="/var/lib/cornice/bin/cornice"

# Also place a user-local CLI symlink in ~/.local/bin/cornice
mkdir -p "${HOME}/.local/bin"
ln -sfT "$CORNICE_EXEC" "${HOME}/.local/bin/cornice"

# Install user-space modules (all OFF by default!)
mkdir -p "$USER_SHARE/modules/rechargeables" "$USER_SHARE/modules/passtrue" \
         "$USER_SHARE/modules/cheapdac" "$USER_CONFIG" "$USER_STATE" "$SYSTEMD_USER_DIR"

atomic_install "$STAGE/libframe_rechargeables.so" "$USER_SHARE/modules/rechargeables/libframe_rechargeables.so" 0755
if [ -f "$STAGE/laser-first/cornice-laser-first" ]; then
    mkdir -p "$USER_SHARE/modules/laser-first"
    atomic_install "$STAGE/laser-first/cornice-laser-first" "$USER_SHARE/modules/laser-first/cornice-laser-first" 0755
fi
atomic_install "$STAGE/libVkLayer_frame_passtrue.so" "$USER_SHARE/modules/passtrue/libVkLayer_frame_passtrue.so" 0755
atomic_install "$STAGE/cheapdac/usb-dac-keepalive.sh" "$USER_SHARE/modules/cheapdac/usb-dac-keepalive.sh" 0755
if [ -f "$STAGE/arcturus-tweaks/libcornice_arcturus_ui.so" ]; then
    mkdir -p "$USER_SHARE/modules/arcturus-tweaks"
    rm -f -- "$USER_SHARE/modules/arcturus-tweaks/libcornice_arcturus_xr.so"
    atomic_install "$STAGE/arcturus-tweaks/libcornice_arcturus_ui.so" "$USER_SHARE/modules/arcturus-tweaks/libcornice_arcturus_ui.so" 0755
fi
if [ -f "$STAGE/fresh-paint/libcornice_fresh_paint.so" ]; then
    mkdir -p "$USER_SHARE/modules/fresh-paint"
    atomic_install "$STAGE/fresh-paint/libcornice_fresh_paint.so" "$USER_SHARE/modules/fresh-paint/libcornice_fresh_paint.so" 0755
fi
atomic_install "$STAGE/uninstall.sh" "$USER_SHARE/uninstall.sh" 0755
atomic_install "$STAGE/status.sh" "$USER_SHARE/status.sh" 0755
if [ ! -f "$USER_STATE/known-modules" ] && [ ! -f "$USER_STATE/installed.json" ]; then
    {
        printf 'rechargeables\n'
        if [ -f "$USER_SHARE/modules/laser-first/cornice-laser-first" ]; then
            printf 'laser-first\n'
        fi
        printf 'passtrue\nslo\nfixdacsleep\ncheapdac\n'
        if [ -f "$USER_SHARE/modules/arcturus-tweaks/libcornice_arcturus_ui.so" ]; then
            printf 'arcturus-tweaks\n'
        fi
        if [ -f "$USER_SHARE/modules/fresh-paint/libcornice_fresh_paint.so" ]; then
            printf 'fresh-paint\n'
        fi
    } > "$TMP_DIR/known-modules"
    atomic_install "$TMP_DIR/known-modules" "$USER_STATE/known-modules" 0644
fi
atomic_install "$STAGE/installed-user.json" "$USER_STATE/installed.json" 0644

printf '%s\n' "$REPO" > "$TMP_DIR/release-repo"
atomic_install "$TMP_DIR/release-repo" "$USER_CONFIG/release-repo" 0600
if [ -s "$STAGE/release-signing.pub" ]; then
    atomic_install "$STAGE/release-signing.pub" "$USER_CONFIG/release-signing.pub" 0644
fi

# ==============================================================================
# UNINSTALL ANY PREVIOUS STANDALONE USER-SPACE MODS
# ==============================================================================
STEAMVR_NEEDS_RESTART=0

# 1. Legacy frame-rechargeables
LEGACY_RECH_DIR="${HOME}/.local/share/frame-rechargeables"
LEGACY_RECH_CFG="${XDG_CONFIG_HOME:-${HOME}/.config}/frame-rechargeables"
LEGACY_RECH_DROPIN="${SYSTEMD_USER_DIR}/steamvr.service.d/zz-frame-rechargeables.conf"
LEGACY_RECH_DROPIN_OLD="${SYSTEMD_USER_DIR}/steamvr.service.d/frame-rechargeables.conf"
if [ -d "$LEGACY_RECH_DIR" ] || [ -d "$LEGACY_RECH_CFG" ] || \
   [ -e "$LEGACY_RECH_DROPIN" ] || [ -e "$LEGACY_RECH_DROPIN_OLD" ] || \
   [ -e "${SYSTEMD_USER_DIR}/frame-rechargeables-ui.service" ]; then
    log "Removing legacy standalone frame-rechargeables..."
    if [ -d "$LEGACY_RECH_DIR" ] || [ -e "$LEGACY_RECH_DROPIN" ] || \
       [ -e "$LEGACY_RECH_DROPIN_OLD" ] || [ -e "${SYSTEMD_USER_DIR}/frame-rechargeables-ui.service" ]; then
        append_migrated_mod rechargeables
    fi
    # Preserve chemistry preference
    if [ -f "$LEGACY_RECH_CFG/chemistry" ] && [ ! -f "$USER_CONFIG/rechargeables/chemistry" ]; then
        atomic_install "$LEGACY_RECH_CFG/chemistry" "$USER_CONFIG/rechargeables/chemistry" 0600
    fi
    systemctl_user stop frame-rechargeables-updater.service 2>/dev/null || true
    systemctl_user disable --now frame-rechargeables-ui.service 2>/dev/null || true
    if [ -e "$LEGACY_RECH_DROPIN" ] || [ -e "$LEGACY_RECH_DROPIN_OLD" ]; then
        STEAMVR_NEEDS_RESTART=1
    fi
    rm -f -- "${SYSTEMD_USER_DIR}/frame-rechargeables-ui.service" \
             "${SYSTEMD_USER_DIR}/graphical-session.target.wants/frame-rechargeables-ui.service" \
             "${HOME}/.local/share/applications/cornice-migrate.desktop" \
             "${XDG_DATA_HOME:-${HOME}/.local/share}/applications/cornice-migrate.desktop" \
             "${HOME}/upgrade-to-cornice.sh" \
             "$LEGACY_RECH_DROPIN" "$LEGACY_RECH_DROPIN_OLD"
    rmdir "${SYSTEMD_USER_DIR}/steamvr.service.d" 2>/dev/null || true
    rm -rf -- "$LEGACY_RECH_DIR" "$LEGACY_RECH_CFG" "${HOME}/.local/state/frame-rechargeables"
    systemctl_user reset-failed frame-rechargeables-ui.service 2>/dev/null || true
fi

# 2. Legacy frame-passtrue (Frame side)
LEGACY_PT_DIR="${HOME}/.local/share/frame-passtrue"
LEGACY_PT_JSON="${HOME}/.local/share/vulkan/implicit_layer.d/VkLayer_frame_passtrue.json"
# The two installers use the same manifest name. Preserve Cornice's own layer.
if [ -d "$LEGACY_PT_DIR" ] || grep -Fq '/frame-passtrue/' "$LEGACY_PT_JSON" 2>/dev/null; then
    log "Removing legacy standalone frame-passtrue..."
    append_migrated_mod passtrue
    if grep -Fq '/frame-passtrue/' "$LEGACY_PT_JSON" 2>/dev/null &&
       grep -Fq "VK_LAYER_FRAME_passtrue" "$LEGACY_PT_JSON"; then
        rm -f -- "$LEGACY_PT_JSON"
        STEAMVR_NEEDS_RESTART=1
    fi
    rm -rf -- "$LEGACY_PT_DIR" "${HOME}/.local/state/frame-passtrue" \
              "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/frame-passtrue"
fi

# 3. Legacy usb-dac-keepalive (from standalone frame-fixDACsleep)
LEGACY_KA_UNIT="${SYSTEMD_USER_DIR}/usb-dac-keepalive.service"
if [ -f "$LEGACY_KA_UNIT" ] || [ -f "${HOME}/.local/bin/usb-dac-keepalive.sh" ] || \
   [ -d "${HOME}/.local/share/usb-dac-keepalive" ]; then
    log "Removing legacy standalone usb-dac-keepalive..."
    append_migrated_mod cheapdac
    systemctl_user disable --now usb-dac-keepalive.service 2>/dev/null || true
    rm -f -- "$LEGACY_KA_UNIT" \
             "${SYSTEMD_USER_DIR}/default.target.wants/usb-dac-keepalive.service" \
             "${HOME}/.local/bin/usb-dac-keepalive.sh"
    rm -rf -- "${HOME}/.local/share/usb-dac-keepalive"
fi

# Install and start cornice-ui.service
ESCAPED_EXEC="$(printf '%s' "$CORNICE_EXEC" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' -e 's/%/%%/g' -e 's/\$/\$\$/g')"
cat > "$TMP_DIR/cornice-ui.service" <<EOF
[Unit]
Description=Cornice Steam Frame Settings UI and Notification Injector
PartOf=graphical-session.target
After=steam.service

[Service]
Type=exec
ExecStart="${ESCAPED_EXEC}" ui
Environment=CORNICE_REPO=${REPO}
Restart=always
RestartSec=3

[Install]
WantedBy=graphical-session.target
EOF
atomic_install "$TMP_DIR/cornice-ui.service" "${SYSTEMD_USER_DIR}/cornice-ui.service" 0644

systemctl_user daemon-reload
systemctl_user enable cornice-ui.service >/dev/null
systemctl_user restart cornice-ui.service
systemctl_user is-active --quiet cornice-ui.service || die "cornice-ui.service did not stay active."

# Enable any modules explicitly requested via --enable
SLO_REBOOT_HINT=0
ARCTURUS_NEEDS_RESTART=0
if [ -n "$ENABLE_MODS" ]; then
    for mod in $ENABLE_MODS; do
        "$CORNICE_EXEC" enable --no-restart "$mod"
        case "$mod" in
            rechargeables|passtrue|fresh-paint) STEAMVR_NEEDS_RESTART=1 ;;
            arcturus-tweaks)
                ARCTURUS_NEEDS_RESTART=1
                ;;
            slo)
                rx_now="$(cat /sys/module/ath12k/parameters/rx_reorder_timeout 2>/dev/null || true)"
                if [ -n "$rx_now" ] && [ "$rx_now" != "0,0,0,0" ]; then
                    SLO_REBOOT_HINT=1
                fi
                ;;
        esac
    done
fi

# If legacy SteamVR mods were removed or SteamVR mods were enabled, perform one clean SteamVR restart
if [ "$STEAMVR_NEEDS_RESTART" -eq 1 ] && [ "$NO_RESTART" -eq 0 ] && \
   systemctl_user is-active --quiet steamvr.service 2>/dev/null; then
    wait_for_steamvr_health_window
    log "Restarting steamvr.service to apply driver changes..."
    trap '' HUP
    systemctl_user restart steamvr.service || warn "Could not restart steamvr.service automatically; restart SteamVR manually."
    trap 'exit 129' HUP
fi

if [ "$ARCTURUS_NEEDS_RESTART" -eq 1 ] && [ "$NO_RESTART" -eq 0 ] && \
   systemctl_user is-active --quiet arcturus-camera-control.service 2>/dev/null; then
    log "Restarting arcturus-camera-control.service to apply Arcturus Tweaks..."
    systemctl_user restart arcturus-camera-control.service || warn "Could not restart arcturus-camera-control.service automatically."
fi

ok "Installed Cornice ${VERSION}!"
if [ -n "$MIGRATED_MODS" ]; then
    log "Migrated from standalone installs: ${C_BOLD}${MIGRATED_MODS}${C_RESET}"
fi
if [ -n "$ENABLE_MODS" ]; then
    log "Enabled: ${C_BOLD}${ENABLE_MODS}${C_RESET}"
else
    log "All mods are installed. Existing toggles are preserved. New mods start off."
fi
if [ "$SLO_REBOOT_HINT" -eq 1 ]; then
    warn "Reboot once to apply the ath12k rx_reorder_timeout=0,0,0,0 override for Single-Link Operation."
fi
log "Open ${C_BOLD}Settings -> Cornice${C_RESET} on your Steam Frame to toggle and configure them."
log "Terminal commands: ${C_DIM}cornice update${C_RESET}, ${C_DIM}cornice enable <mod>${C_RESET}, ${C_DIM}cornice status${C_RESET}"
log "Uninstall all: ${C_DIM}${USER_SHARE}/uninstall.sh${C_RESET}"
