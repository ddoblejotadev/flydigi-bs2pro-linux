#!/usr/bin/env bash
# Flydigi BS2 Pro connect prompt.
#
# Triggered by udev (99-flydigi-connect.rules) when the cooler appears as a
# hidraw device — over USB cable or Bluetooth, both enumerate as hidraw.
# Event-driven: nothing polls while idle. Shows a notification with a
# "Launch" action; on choose it starts the daemon (systemd user service
# when available, else the binary) and the GUI.
#
# udev runs this as root with a minimal environment, so the script finds
# the desktop user's session bus and re-executes its action half as that
# user (see --inner). Run manually as the desktop user for testing;
# FLYDIGI_CONNECT_DRY_RUN=1 prints decisions without side effects.
set -u

SOCK="${XDG_RUNTIME_DIR:-/run/user/${UID:-1000}}/flydigi-bs2pro-linux.sock"
LOCKDIR="${XDG_RUNTIME_DIR:-/tmp}/flydigi-connect-notify.lock"
DRY="${FLYDIGI_CONNECT_DRY_RUN:-0}"
FORCE="${FLYDIGI_CONNECT_FORCE:-0}"
DAEMON_BIN="${FLYDIGI_DAEMON:-flydigi-bs2pro-linux-daemon}"
GUI_BIN="${FLYDIGI_GUI:-flydigi-bs2pro-linux}"
UNIT="flydigi-bs2pro-linux-daemon.service"

log() { echo "flydigi-connect-notify: $*" >&2; }

daemon_running() {
    if systemctl --user is-active --quiet "$UNIT" 2>/dev/null; then
        return 0
    fi
    # Manually started daemon (dev builds): probe the default socket.
    [ -S "$SOCK" ] || return 1
    python3 - "$SOCK" <<'PY' 2>/dev/null
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(5)
try:
    s.connect(sys.argv[1])
    s.sendall(b'{"request":"status"}\n')
    buf = b""
    while b"\n" not in buf:
        chunk = s.recv(4096)
        if not chunk:
            break
        buf += chunk
    sys.exit(0 if b"BS2" in buf else 1)
except OSError:
    sys.exit(1)
PY
}

notify_and_maybe_launch() {
    local action=""
    if [ "$DRY" = 1 ]; then
        log "DRY-RUN: would offer Launch for socket $SOCK"
        action="${FLYDIGI_CONNECT_TEST_ACTION:-ignore}"
    elif command -v dunstify >/dev/null 2>&1; then
        action="$(dunstify -u normal -t 20000 \
            -A "launch,Launch app" -A "ignore,Ignore" \
            "Flydigi BS2 Pro connected" \
            "Launch the daemon and Space Station?" 2>/dev/null || true)"
    elif command -v notify-send >/dev/null 2>&1; then
        notify-send -u normal -t 20000 "Flydigi BS2 Pro connected" \
            "Launch the daemon and Space Station from your applications." || true
        return 0
    else
        log "no notification daemon client found; skipping prompt"
        return 0
    fi

    case "$action" in
        launch)
            if [ "$DRY" = 1 ]; then
                log "DRY-RUN: would start $UNIT (fallback: $DAEMON_BIN), then GUI: $GUI_BIN --socket $SOCK"
            else
                systemctl --user start "$UNIT" >/dev/null 2>&1 \
                    || setsid -f "$DAEMON_BIN" >/dev/null 2>&1
                sleep 1
                setsid -f "$GUI_BIN" --socket "$SOCK" >/dev/null 2>&1 || true
            fi
            ;;
        *)
            log "launch dismissed or timed out"
            ;;
    esac
}

inner_main() {
    if [ "$FORCE" != 1 ] && daemon_running; then
        log "daemon already responding on $SOCK; skipping prompt"
        return 0
    fi
    notify_and_maybe_launch
}

if [ "${1:-}" = "--inner" ]; then
    inner_main
    exit 0
fi

# Root (udev) path: find the desktop session and re-exec as that user.
if [ "$(id -u)" = 0 ]; then
    for bus in /run/user/[0-9]*/bus; do
        [ -S "$bus" ] || continue
        UIDD=$(basename "$(dirname "$bus")")
        USERNAME=$(id -un "$UIDD" 2>/dev/null) || continue
        WAYLAND_DISPLAY=""
        for sock in "/run/user/$UIDD"/wayland-*; do
            [ -S "$sock" ] && WAYLAND_DISPLAY=$(basename "$sock") && break
        done
        exec runuser -u "$USERNAME" -- env \
            XDG_RUNTIME_DIR="/run/user/$UIDD" \
            DBUS_SESSION_BUS_ADDRESS="unix:path=$bus" \
            DISPLAY="${DISPLAY:-:0}" \
            WAYLAND_DISPLAY="$WAYLAND_DISPLAY" \
            FLYDIGI_CONNECT_DRY_RUN="$DRY" \
            FLYDIGI_CONNECT_FORCE="$FORCE" \
            FLYDIGI_CONNECT_TEST_ACTION="${FLYDIGI_CONNECT_TEST_ACTION:-}" \
            "$0" --inner
    done
    log "no desktop session bus found; nothing to prompt"
    exit 0
fi

# Desktop-user path (manual runs and the --inner re-exec): single-flight lock
# so simultaneous USB+Bluetooth enumeration never double-prompts, and a
# prompt already on screen suppresses later triggers until it is answered.
if ! mkdir "$LOCKDIR" 2>/dev/null; then
    log "another connect prompt is in progress; skipping"
    exit 0
fi
trap 'rmdir "$LOCKDIR" 2>/dev/null || true' EXIT
inner_main
