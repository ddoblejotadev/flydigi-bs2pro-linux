#!/usr/bin/env bash
set -euo pipefail

version="${1:-0.1.27}"
root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root_dir"
build_dir="${BUILD_DIR:-$root_dir/build}"
out_dir="${OUTPUT_DIR:-$root_dir/dist}"
appdir="$out_dir/AppDir"

command -v linuxdeploy >/dev/null || {
  echo "error: linuxdeploy is required to build the AppImage" >&2
  echo "download it in CI or install it locally; do not run an unverified binary" >&2
  exit 1
}
command -v appimagetool >/dev/null || {
  echo "error: appimagetool is required to build the AppImage" >&2
  echo "download it in CI or install it locally; do not run an unverified binary" >&2
  exit 1
}
command -v linuxdeploy-plugin-qt >/dev/null || {
  echo "error: linuxdeploy-plugin-qt is required to bundle Qt" >&2
  echo "download it in CI or install it locally; do not run an unverified binary" >&2
  exit 1
}

# Locate the Qt plugins that match the Qt used for the build. The AppImage must
# ship the Wayland platform, shell and graphics plugins; without them a Wayland
# session with fractional scaling falls back to XWayland and downscales the
# whole UI, which breaks font sizes and responsive breakpoints.
qt_plugins_dir=""
for qmake_bin in "${QMAKE:-}" qmake6 qmake; do
  [ -n "$qmake_bin" ] || continue
  command -v "$qmake_bin" >/dev/null 2>&1 || continue
  qt_plugins_dir="$("$qmake_bin" -query QT_INSTALL_PLUGINS 2>/dev/null || true)"
  [ -n "$qt_plugins_dir" ] && break
done
if [ -z "$qt_plugins_dir" ] || [ ! -d "$qt_plugins_dir/platforms" ]; then
  echo "error: could not locate Qt plugins; set QMAKE to the Qt qmake binary" >&2
  exit 1
fi

wayland_platform_plugins=""
for plugin in libqwayland-egl.so libqwayland-generic.so libqwayland.so; do
  if [ -f "$qt_plugins_dir/platforms/$plugin" ]; then
    wayland_platform_plugins="${wayland_platform_plugins:+$wayland_platform_plugins;}$plugin"
  fi
done
if [ -z "$wayland_platform_plugins" ]; then
  echo "error: the selected Qt has no Wayland platform plugin" >&2
  exit 1
fi

export EXTRA_QT_MODULES="waylandclient${EXTRA_QT_MODULES:+;$EXTRA_QT_MODULES}"
export EXTRA_PLATFORM_PLUGINS="$wayland_platform_plugins${EXTRA_PLATFORM_PLUGINS:+;$EXTRA_PLATFORM_PLUGINS}"

# Build the daemon
echo "Building daemon..."
cargo build --manifest-path daemon/Cargo.toml --locked --release

rm -rf "$appdir"
mkdir -p "$appdir/usr"
cmake --install "$build_dir" --prefix "$appdir/usr"

# Install the daemon binary
mkdir -p "$appdir/usr/bin"
install -m755 daemon/target/release/flydigi-bs2pro-linux-daemon "$appdir/usr/bin/flydigi-bs2pro-linux-daemon"

# Create a wrapper script that starts the daemon before the GUI
cat > "$appdir/usr/bin/flydigi-bs2pro-linux-wrapper" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
app_root="${APPDIR:-}"
if [ -n "$app_root" ]; then
    daemon_bin="$app_root/usr/bin/flydigi-bs2pro-linux-daemon"
    gui_bin="$app_root/usr/bin/flydigi-bs2pro-linux"
else
    daemon_bin="/usr/bin/flydigi-bs2pro-linux-daemon"
    gui_bin="/usr/bin/flydigi-bs2pro-linux"
fi
daemon_sock="${FLYDIGI_SOCKET:-${XDG_RUNTIME_DIR:-/run/user/$UID}/flydigi-bs2pro-linux.sock}"
export FLYDIGI_SOCKET="$daemon_sock"

# Start the daemon; a second instance refuses to steal a live socket and exits,
# so this is safe even when another install already serves the socket.
"$daemon_bin" >/dev/null 2>&1 &
sleep 1

exec "$gui_bin" --socket "$daemon_sock"
EOF
chmod +x "$appdir/usr/bin/flydigi-bs2pro-linux-wrapper"

# linuxdeploy expects ELF executables here; the shell wrapper remains the
# desktop entrypoint but must not be passed as an executable for ELF scanning.
linuxdeploy \
  --appdir "$appdir" \
  --desktop-file "$root_dir/packaging/flydigi-bs2pro-linux.desktop" \
  --icon-file "$root_dir/packaging/flydigi-bs2pro-linux.svg" \
  --plugin qt \
  --executable "$appdir/usr/bin/flydigi-bs2pro-linux" \
  --executable "$appdir/usr/bin/flydigi-bs2pro-linux-daemon"

# linuxdeploy only copies libqxcb and the requested platform plugins. Qt loads
# its Wayland shell and graphics integrations from separate plugin directories,
# so deploy them next to the platform plugins.
for plugin_dir in wayland-shell-integration wayland-graphics-integration-client wayland-decoration-client; do
  if [ -d "$qt_plugins_dir/$plugin_dir" ]; then
    mkdir -p "$appdir/usr/plugins/$plugin_dir"
    cp -a "$qt_plugins_dir/$plugin_dir/." "$appdir/usr/plugins/$plugin_dir/"
  fi
done

if ! compgen -G "$appdir/usr/plugins/platforms/libqwayland*.so" >/dev/null; then
  echo "error: the Wayland platform plugin was not deployed" >&2
  exit 1
fi
if ! compgen -G "$appdir/usr/plugins/wayland-shell-integration/libxdg-shell.so" >/dev/null; then
  echo "error: the Wayland xdg-shell plugin was not deployed" >&2
  exit 1
fi
if ! compgen -G "$appdir/usr/lib/libQt6WaylandClient.so*" >/dev/null; then
  echo "error: libQt6WaylandClient was not deployed" >&2
  exit 1
fi

# Directly launching an AppImage runs AppRun, not the desktop Exec field.
# Make AppRun enter the bundled wrapper so the daemon always starts before GUI.
cat > "$appdir/AppRun" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
app_root="$(dirname "$(readlink -f "$0")")"
export APPDIR="$app_root"
export PATH="$app_root/usr/bin${PATH:+:$PATH}"
export LD_LIBRARY_PATH="$app_root/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export QT_PLUGIN_PATH="$app_root/usr/plugins"
export QML2_IMPORT_PATH="$app_root/usr/qml:$app_root/usr/share/flydigi-bs2pro-linux/qml"
export QT_QPA_PLATFORM="${QT_QPA_PLATFORM:-wayland;xcb}"
export MALLOC_MMAP_THRESHOLD_="${MALLOC_MMAP_THRESHOLD_:-65536}"
exec "$app_root/usr/bin/flydigi-bs2pro-linux-wrapper" "$@"
EOF
chmod +x "$appdir/AppRun"

mkdir -p "$out_dir"
output="$out_dir/flydigi-bs2pro-linux-${version}-x86_64.AppImage"
ARCH=x86_64 appimagetool "$appdir" "$output"
echo "created $output"