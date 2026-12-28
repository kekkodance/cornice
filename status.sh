#!/bin/sh
# Cornice status check across Core and all 5 Steam Frame mods.
set -u

USER_SHARE="${XDG_DATA_HOME:-${HOME}/.local/share}/cornice"
USER_CONFIG="${XDG_CONFIG_HOME:-${HOME}/.config}/cornice"
SYSTEMD_USER_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"

svc_state() {
    out="$("$@" 2>/dev/null | head -n 1 || true)"
    printf '%s' "${out:-unknown}"
}

printf '=== Cornice Status (%s) ===\n' "$(date '+%Y-%m-%d %H:%M:%S')"
printf 'Kernel       : %s\n' "$(uname -r)"
if [ -x /var/lib/cornice/bin/cornice ]; then
    printf 'Core binary  : %s (%s)\n' "/var/lib/cornice/bin/cornice" "$(/var/lib/cornice/bin/cornice version 2>/dev/null || echo unknown)"
else
    printf 'Core binary  : NOT INSTALLED\n'
fi
printf 'cornice-ui   : enabled=%s active=%s\n' \
    "$(svc_state systemctl --user is-enabled cornice-ui.service)" \
    "$(svc_state systemctl --user is-active cornice-ui.service)"
printf 'corniced.sock: enabled=%s active=%s socket=%s\n' \
    "$(svc_state systemctl is-enabled corniced.socket)" \
    "$(svc_state systemctl is-active corniced.socket)" \
    "$([ -S /run/cornice/control.sock ] && echo present || echo missing)"

printf '\n--- 1. Rechargeables ---\n'
RECH_DROPIN="${SYSTEMD_USER_DIR}/steamvr.service.d/zz-cornice-rechargeables.conf"
printf 'Enabled      : %s\n' "$([ -f "$RECH_DROPIN" ] && echo yes || echo no)"
printf 'Chemistry    : %s\n' "$(cat "${USER_CONFIG}/rechargeables/chemistry" 2>/dev/null || echo 'nimh (default)')"
VR_PID="$(pgrep -x vrserver | head -n1 || true)"
if [ -n "$VR_PID" ] && grep -q 'libframe_rechargeables\.so' "/proc/${VR_PID}/maps" 2>/dev/null; then
    printf 'vrserver     : RUNNING (PID %s) - LOADED\n' "$VR_PID"
else
    printf 'vrserver     : %s\n' "$([ -n "$VR_PID" ] && echo "RUNNING (PID $VR_PID) - not loaded" || echo 'not running')"
fi

printf '\n--- 2. PassTrue ---\n'
PT_JSON="${HOME}/.local/share/vulkan/implicit_layer.d/VkLayer_frame_passtrue.json"
printf 'Enabled      : %s\n' "$([ -f "$PT_JSON" ] && echo yes || echo no)"
VRC_PID="$(pgrep -x vrcompositor | head -n1 || true)"
if [ -n "$VRC_PID" ] && grep -q 'libVkLayer_frame_passtrue\.so' "/proc/${VRC_PID}/maps" 2>/dev/null; then
    printf 'vrcompositor : RUNNING (PID %s) - LOADED\n' "$VRC_PID"
else
    printf 'vrcompositor : %s\n' "$([ -n "$VRC_PID" ] && echo "RUNNING (PID $VRC_PID) - not loaded" || echo 'not running')"
fi
PT_STATE="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/frame-passtrue/state"
if [ -n "$VRC_PID" ] && grep -qx "pid=$VRC_PID" "$PT_STATE" 2>/dev/null; then
    sed 's/^/  /' "$PT_STATE"
fi

printf '\n--- 3. Single-Link Operation ---\n'
printf 'Service      : enabled=%s active=%s\n' \
    "$(svc_state systemctl is-enabled cornice-slo.service)" \
    "$(svc_state systemctl is-active cornice-slo.service)"
printf 'Resume hook  : enabled=%s\n' "$(svc_state systemctl is-enabled cornice-slo-resume.service)"
printf 'rx_reorder   : %s\n' "$(cat /sys/module/ath12k/parameters/rx_reorder_timeout 2>/dev/null || echo unavailable)"
printf 'ath12k.conf  : %s\n' "$([ -f /etc/modprobe.d/ath12k.conf ] && tr '\n' ' ' </etc/modprobe.d/ath12k.conf || echo 'stock (absent)')"
[ -f /etc/default/cornice-slo ] && grep -v '^#' /etc/default/cornice-slo | grep -v '^$' | sed 's/^/  /' || true

printf '\n--- 4. Fix DAC Sleep ---\n'
printf 'Enabled      : %s\n' "$([ -f /etc/systemd/system/dsp_service.service.d/10-cornice-fixdacsleep.conf ] && echo yes || echo no)"
DSP_PID="$(systemctl show -p MainPID --value dsp_service.service 2>/dev/null || echo 0)"
if [ "${DSP_PID:-0}" -gt 0 ] && [ -r "/proc/${DSP_PID}/maps" ]; then
    if grep -q 'libtypec_unbind_guard\.so' "/proc/${DSP_PID}/maps" 2>/dev/null; then
        printf 'dsp_service  : RUNNING (PID %s) - guard MAPPED\n' "$DSP_PID"
    elif ! head -c 1 "/proc/${DSP_PID}/maps" >/dev/null 2>&1; then
        printf 'dsp_service  : PID %s (run with sudo to inspect its mappings)\n' "$DSP_PID"
    else
        printf 'dsp_service  : RUNNING (PID %s) - guard NOT mapped\n' "$DSP_PID"
    fi
else
    printf 'dsp_service  : PID %s (run with sudo to inspect /proc/%s/maps)\n' "${DSP_PID:-0}" "${DSP_PID:-0}"
fi

printf '\n--- 5. I Have a Cheap DAC ---\n'
printf 'Service      : enabled=%s active=%s\n' \
    "$(svc_state systemctl --user is-enabled cornice-cheapdac.service)" \
    "$(svc_state systemctl --user is-active cornice-cheapdac.service)"
printf 'Tone PCM     : %s\n' "$([ -f "${USER_SHARE}/cheapdac/tone_21khz_m48db.raw" ] && echo present || echo 'not generated yet')"
