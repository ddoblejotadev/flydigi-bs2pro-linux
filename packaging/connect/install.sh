#!/usr/bin/env bash
# Install the Flydigi connect prompt:
#   sudo packaging/connect/install.sh
# Installs the udev rule + notify script system-wide, and the daemon user
# service into the invoking user's ~/.config/systemd/user (when run via
# sudo, that is $SUDO_USER). Safe to re-run.
set -euo pipefail

cd "$(dirname "$0")"
install -m755 flydigi-connect-notify.sh /usr/local/bin/flydigi-connect-notify.sh
install -m644 99-flydigi-connect.rules /etc/udev/rules.d/99-flydigi-connect.rules
udevadm control --reload-rules

TARGET_USER="${SUDO_USER:-$(id -un)}"
TARGET_HOME="$(getent passwd "$TARGET_USER" | cut -d: -f6)"
if [ -n "$TARGET_HOME" ]; then
    DEST="$TARGET_HOME/.config/systemd/user/flydigi-bs2pro-linux-daemon.service"
    mkdir -p "$(dirname "$DEST")"
    if [ ! -e "$DEST" ]; then
        install -m644 flydigi-bs2pro-linux-daemon.service "$DEST"
        chown -R "$TARGET_USER" "$TARGET_HOME/.config/systemd/user" 2>/dev/null || true
        echo "installed daemon user service for $TARGET_USER (not enabled)"
        echo "enable at login with: systemctl --user enable flydigi-bs2pro-linux-daemon"
    else
        echo "daemon user service already present: $DEST (left untouched)"
    fi
fi

echo "connect prompt installed."
echo "test without replugging: FLYDIGI_CONNECT_DRY_RUN=1 FLYDIGI_CONNECT_FORCE=1 /usr/local/bin/flydigi-connect-notify.sh"
