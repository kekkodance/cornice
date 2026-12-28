#!/bin/sh
# Static transcript of frame-nimh/install.sh's migration launcher and install.sh.
# $1 is a fixed scenario, $2 a private completion flag owned by the UI daemon.
# No password input, network, package operations, service calls or installer code.
set -eu
printf '\033]0;Cornice migration - DRY RUN\007'
printf '\033[1;33mDRY RUN - No changes will be made. Do not enter a password.\033[0m\n\n'
log() { printf '\033[36;1m[cornice]\033[0m %s\n' "$1"; }
ok() { printf '\033[32;1m[cornice]\033[0m \033[32m%s\033[0m\n' "$1"; }
pause() {
    printf '\n\033[33mDry run: %s Press Enter to continue.\033[0m ' "$1"
    read -r _ || exit 1
}
printf '==========================================\n'
printf '  Switching frame-rechargeables to Cornice\n'
printf '==========================================\n\n'
printf 'Your battery chemistry setting will be kept.\n'
printf 'If asked for a password, type it with the on-screen keyboard and press Enter.\n'
printf '(Characters stay hidden while you type.)\n\n'
if [ "$1" = download ]; then
    printf 'Could not download the Cornice installer.\nCheck your Wi-Fi connection and try again.\n\nPress Enter to close... '
    read -r _ || exit 1
    exit 1
fi
if [ "$1" = first ]; then
    log 'No SteamOS user password is set yet (required once for sudo).'
    log 'Choose a password now (characters stay hidden as you type):'
    pause 'Simulated password setup. Do not type a password.'
fi
if [ "$1" != cached ]; then
    log 'Requesting sudo access for system helper installation...'
    pause 'Simulated authorization. Do not type a password.'
fi
if [ "$1" = auth ]; then
    printf '\033[31m[cornice] sudo authentication failed; nothing was changed.\033[0m\n'
elif [ "$1" = release ]; then
    printf '\033[31m[cornice] Could not resolve the latest release tag for kekkodance/cornice.\033[0m\n'
else
    log 'Downloading Cornice v0.1.0 from kekkodance/cornice...'
    sleep 1
    ok 'Verified Ed25519 release signature for v0.1.0.'
    log 'Removing legacy standalone frame-rechargeables...'
    log 'Installing Cornice system helper & root modules...'
    sleep 1
    ok 'Installed Cornice system helper (corniced.socket) and root modules (disabled by default).'
    log 'Restarting steamvr.service to apply driver changes...'
    pause 'SteamVR will stay running.'
    ok 'Installed Cornice v0.1.0!'
    log 'Enabled: rechargeables'
    log 'Open Settings -> Cornice on your Steam Frame to toggle and configure them.'
    log 'Terminal commands: cornice update, cornice enable <mod>, cornice status'
    log 'Uninstall all: ~/.local/share/cornice/uninstall.sh'
    printf '\nDone! Rechargeables is now managed in Settings -> Cornice.\nClosing in a few seconds...\n'
    : > "$2"
    sleep 4
    exit 0
fi
printf '\nCornice setup did not finish (exit code 1).\n'
printf 'You can retry anytime from Settings -> Controller -> Steam Frame Controllers.\n\nPress Enter to close... '
read -r _ || exit 1
exit 1
