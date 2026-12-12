#!/usr/bin/env bash
set -euo pipefail

root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
installer="$root_dir/installer/flydigi-installer"
test_dir="$(mktemp -d)"
trap 'rm -rf "$test_dir"' EXIT

release_dir="$test_dir/release"
install_root="$test_dir/install"
mkdir -p "$release_dir"
printf 'first image\n' > "$release_dir/flydigi-bs2pro-linux-0.1.17-x86_64.AppImage"
printf 'second image\n' > "$release_dir/flydigi-bs2pro-linux-0.1.18-x86_64.AppImage"
sha256sum "$release_dir/flydigi-bs2pro-linux-0.1.18-x86_64.AppImage" > "$release_dir/SHA256SUMS"
hash="$(cut -d' ' -f1 "$release_dir/SHA256SUMS")"
cat > "$release_dir/release.json" <<JSON
{"tag_name":"v0.1.18","name":"flydigi-bs2pro-linux v0.1.18","body":"Fix reconnect\nImprove startup","assets":[{"name":"flydigi-bs2pro-linux-0.1.18-x86_64.AppImage","browser_download_url":"file://$release_dir/flydigi-bs2pro-linux-0.1.18-x86_64.AppImage"},{"name":"SHA256SUMS","browser_download_url":"file://$release_dir/SHA256SUMS"}]}
JSON

export FLYDIGI_RELEASE_API="file://$release_dir/release.json"
export FLYDIGI_INSTALL_ROOT="$install_root"
export FLYDIGI_DESKTOP_FILE="$install_root/installed.desktop"
export FLYDIGI_UDEV_RULES_DIR="$test_dir/udev-rules"
udev_rule="$test_dir/udev-rules/70-flydigi-bs2pro-linux.rules"

# Fake privilege tools: sudo just execs, udevadm always succeeds.
mkdir -p "$test_dir/fakebin"
printf '%s\n' '#!/bin/sh' 'exec "$@"' > "$test_dir/fakebin/fake-sudo"
printf '%s\n' '#!/bin/sh' 'exit 0' > "$test_dir/fakebin/udevadm"
chmod +x "$test_dir/fakebin/fake-sudo" "$test_dir/fakebin/udevadm"
export FLYDIGI_SUDO="$test_dir/fakebin/fake-sudo"
export PATH="$test_dir/fakebin:$PATH"

fail() { printf 'FAIL: %s\n' "$1" >&2; exit 1; }
assert_file() { [ -f "$1" ] || fail "expected file $1"; }
assert_contains() { grep -Fq -- "$2" "$1" || fail "expected '$2' in $1"; }

bash "$installer" --install --yes > "$test_dir/install.log"
# --yes without --udev must not install the device permission rule.
[ ! -e "$udev_rule" ] || fail "--install --yes installed the udev rule without --udev"
assert_file "$install_root/versions/0.1.18/flydigi-bs2pro-linux-0.1.18-x86_64.AppImage"
[ "$(readlink "$install_root/current")" = "versions/0.1.18/flydigi-bs2pro-linux-0.1.18-x86_64.AppImage" ] || fail "current does not point to 0.1.18"
assert_contains "$install_root/installed.desktop" "Exec=\"$install_root/current\""

# A bad checksum must fail before changing the current version.
printf 'bad\n' > "$release_dir/SHA256SUMS"
if bash "$installer" --install --yes > "$test_dir/bad.log" 2>&1; then
    fail "bad checksum was accepted"
fi
[ "$(readlink "$install_root/current")" = "versions/0.1.18/flydigi-bs2pro-linux-0.1.18-x86_64.AppImage" ] || fail "bad checksum changed current"

# Publish a second local release to test cancellation, replacement, and rollback.
printf 'third image\n' > "$release_dir/flydigi-bs2pro-linux-0.1.19-x86_64.AppImage"
sha256sum "$release_dir/flydigi-bs2pro-linux-0.1.19-x86_64.AppImage" > "$release_dir/SHA256SUMS"
cat > "$release_dir/release.json" <<JSON
{"tag_name":"v0.1.19","name":"flydigi-bs2pro-linux v0.1.19","body":"Rollback test","assets":[{"name":"flydigi-bs2pro-linux-0.1.19-x86_64.AppImage","browser_download_url":"file://$release_dir/flydigi-bs2pro-linux-0.1.19-x86_64.AppImage"},{"name":"SHA256SUMS","browser_download_url":"file://$release_dir/SHA256SUMS"}]}
JSON

printf 'n\n' | bash "$installer" --install > "$test_dir/cancel.log"
[ "$(readlink "$install_root/current")" = "versions/0.1.18/flydigi-bs2pro-linux-0.1.18-x86_64.AppImage" ] || fail "cancel changed current"
bash "$installer" --install --yes > "$test_dir/upgrade.log"
[ "$(readlink "$install_root/current")" = "versions/0.1.19/flydigi-bs2pro-linux-0.1.19-x86_64.AppImage" ] || fail "upgrade did not change current"
bash "$installer" --rollback > "$test_dir/rollback.log"
[ "$(readlink "$install_root/current")" = "versions/0.1.18/flydigi-bs2pro-linux-0.1.18-x86_64.AppImage" ] || fail "rollback did not restore previous version"

# The --udev action installs the session permission rule, byte-identical
# to the packaged rule, and is idempotent.
bash "$installer" --udev > "$test_dir/udev.log"
assert_file "$udev_rule"
cmp "$udev_rule" "$root_dir/packaging/70-flydigi-bs2pro-linux.rules" || fail "installed udev rule differs from packaging/70-flydigi-bs2pro-linux.rules"
bash "$installer" --udev > "$test_dir/udev-again.log"
assert_contains "$test_dir/udev-again.log" "already installed"

# Interactive install offers the rule after the app install; answering
# the install prompt with y and the rule prompt with n skips it, while
# y/y installs it into a fresh root.
printf 'y\nn\n' | FLYDIGI_INSTALL_ROOT="$test_dir/install-decline" FLYDIGI_DESKTOP_FILE="$test_dir/install-decline/desktop" FLYDIGI_UDEV_RULES_DIR="$test_dir/udev-decline" bash "$installer" --install > "$test_dir/decline.log"
[ ! -e "$test_dir/udev-decline/70-flydigi-bs2pro-linux.rules" ] || fail "declining the udev prompt installed the rule"
printf 'y\ny\n' | FLYDIGI_INSTALL_ROOT="$test_dir/install-accept" FLYDIGI_DESKTOP_FILE="$test_dir/install-accept/desktop" FLYDIGI_UDEV_RULES_DIR="$test_dir/udev-accept" bash "$installer" --install > "$test_dir/accept.log"
assert_file "$test_dir/udev-accept/70-flydigi-bs2pro-linux.rules"

# When the GitHub API is unavailable (rate limit), the installer falls
# back to resolving the latest tag from the release-page redirect.
real_curl="$(command -v curl)"
mkdir -p "$test_dir/fakebin2"
cat > "$test_dir/fakebin2/curl" <<EOF
#!/bin/sh
for a in "\$@"; do
    case "\$a" in *api.github.com*) exit 22 ;; esac
done
case " \$* " in
    *"%{url_effective}"*) printf '%s' "https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases/tag/v0.1.19"; exit 0 ;;
esac
exec "$real_curl" "\$@"
EOF
chmod +x "$test_dir/fakebin2/curl"
PATH="$test_dir/fakebin2:$PATH" FLYDIGI_RELEASE_API="https://api.github.com/repos/ddoblejotadev/flydigi-bs2pro-linux/releases/latest" bash "$installer" --check > "$test_dir/fallback.log" 2>&1 || fail "API fallback --check failed"
assert_contains "$test_dir/fallback.log" "falling back"
assert_contains "$test_dir/fallback.log" "Version: 0.1.19"

printf 'installer TUI tests passed\n'
