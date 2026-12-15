#!/bin/bash
# Runs setup.sh against a simulated machine in a temp dir. No root, keyd or systemd.
set -euo pipefail
S=$(cd "$(dirname "$0")/.." && pwd)/setup.sh
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
mkdir -p "$T"/dmi "$T"/hypr "$T"/keyd "$T"/bin "$T"/sysbin "$T"/systemd "$T"/udev "$T"/mock
echo HUAWEI > "$T/dmi/sys_vendor"; echo HKD-WXX > "$T/dmi/product_name"; echo HKD-WXX-PCB > "$T/dmi/board_name"
printf -- '-- user binds\no.bind("SUPER + X", "x", "true")\n' > "$T/hypr/bindings.lua"
cp "$T/hypr/bindings.lua" "$T/hypr/bindings.orig"
export HUAWEI_DMI_DIR=$T/dmi HUAWEI_KEYD_DIR=$T/keyd HUAWEI_HYPR_DIR=$T/hypr
export HUAWEI_BIN_DIR=$T/bin HUAWEI_SYS_BIN_DIR=$T/sysbin HUAWEI_SYSTEMD_DIR=$T/systemd HUAWEI_UDEV_DIR=$T/udev
export HUAWEI_SUDO="" HUAWEI_NO_RELOAD=1
fail() { echo "FAIL: $*"; exit 1; }

# Dry-run writes nothing
"$S" --dry-run --recommended >/dev/null
[ ! -e "$T/keyd/huawei-matebook.conf" ] && [ ! -e "$T/systemd/huawei-soundcard-headphones-monitor.service" ] && [ ! -e "$T/udev/50-fingerprint-autosuspend.rules" ] || fail "dry-run wrote files"

# Recommended installs keys + audio + fingerprint, skips opt-in fans + brightness
"$S" --recommended >/dev/null
"$S" --verify --recommended >/dev/null || fail "verify after --recommended"
[ -x "$T/sysbin/huawei-soundcard-headphones-monitor.sh" ] || fail "audio script missing"
[ -f "$T/systemd/huawei-soundcard-headphones-monitor.service" ] || fail "audio unit missing"
[ -f "$T/udev/50-fingerprint-autosuspend.rules" ] || fail "fingerprint rule missing"
[ ! -e "$T/sysbin/huawei-fan-export" ] || fail "fans should be opt-in"
[ ! -e "$T/bin/huawei-brightness" ] || fail "brightness should be opt-in"
[ "$(grep -c 'BEGIN huawei-matebook-14' "$T/hypr/bindings.lua")" = 1 ] || fail "block count"

# Idempotent reinstall
"$S" --recommended >/dev/null
[ "$(grep -c 'BEGIN huawei-matebook-14' "$T/hypr/bindings.lua")" = 1 ] || fail "install not idempotent"
grep -q '^0001:0001' "$T/keyd/huawei-matebook.conf" || fail "ids not scoped"
! grep -qx '\*' "$T/keyd/huawei-matebook.conf" || fail "wildcard id present"

# Opt-in fans + brightness (Rust build when cargo is available, plus Python fallback check)
"$S" --install fans brightness >/dev/null
"$S" --verify fans brightness >/dev/null || fail "verify after opt-in install"
[ -x "$T/sysbin/huawei-fan-export" ] && [ -f "$T/systemd/huawei-fan-export.service" ] || fail "fans missing"
if command -v cargo >/dev/null 2>&1; then
  file "$T/sysbin/huawei-fan-export" | grep -q ELF || fail "expected compiled Rust binary for fans"
fi
HUAWEI_NO_CARGO=1 "$S" --install fans >/dev/null
head -n 1 "$T/sysbin/huawei-fan-export" | grep -q python3 || fail "expected Python fallback when HUAWEI_NO_CARGO=1"
if ! [ -x "$T/bin/huawei-brightness" ] || ! grep -qF -- "-- BEGIN huawei-matebook-14-brightness" "$T/hypr/bindings.lua"; then fail "brightness missing"; fi

# Selective uninstall leaves other components intact
"$S" --uninstall brightness >/dev/null
if [ -e "$T/bin/huawei-brightness" ] || grep -qF -- "-- BEGIN huawei-matebook-14-brightness" "$T/hypr/bindings.lua"; then fail "brightness not removed"; fi
grep -qF -- "-- BEGIN huawei-matebook-14" "$T/hypr/bindings.lua" || fail "selective uninstall broke keys"

# Full uninstall restores clean state
"$S" --uninstall >/dev/null
[ ! -e "$T/keyd/huawei-matebook.conf" ] && [ ! -e "$T/bin/huawei-screensaver" ] && [ ! -e "$T/sysbin/huawei-soundcard-headphones-monitor.sh" ] && [ ! -e "$T/sysbin/huawei-fan-export" ] && [ ! -e "$T/udev/50-fingerprint-autosuspend.rules" ] || fail "uninstall left files"
! grep -q huawei "$T/hypr/bindings.lua" || fail "binds left"
cmp -s "$T/hypr/bindings.lua" "$T/hypr/bindings.orig" || fail "uninstall altered original bindings.lua"

# Fresh install when bindings.lua does not exist yet
rm -f "$T/hypr/bindings.lua"
"$S" --install keys >/dev/null || fail "install with missing bindings.lua"
grep -qF -- "-- BEGIN huawei-matebook-14" "$T/hypr/bindings.lua" || fail "binds missing after fresh install"
"$S" --uninstall keys >/dev/null

# Failed keyd check restores a pre-existing keyd config instead of deleting it
printf '# pre-existing\n' > "$T/keyd/huawei-matebook.conf"
cat > "$T/mock/keyd" <<'MOCK'
#!/bin/bash
exit 1
MOCK
chmod +x "$T/mock/keyd"
if PATH="$T/mock:$PATH" HUAWEI_NO_RELOAD="" "$S" --install keys >/dev/null 2>&1; then
  fail "install succeeded despite failing keyd check"
fi
[ "$(cat "$T/keyd/huawei-matebook.conf")" = "# pre-existing" ] || fail "failed keyd check did not restore pre-existing config"
rm -f "$T/keyd/huawei-matebook.conf"

# Passing keyd check uses systemctl restart keyd (never keyd reload)
cat > "$T/mock/keyd" <<'MOCK'
#!/bin/bash
[ "$1" = check ] && exit 0
echo "UNEXPECTED keyd $*" >> "$MOCK_LOG"
exit 1
MOCK
cat > "$T/mock/systemctl" <<'MOCK'
#!/bin/bash
echo "systemctl $*" >> "$MOCK_LOG"
exit 0
MOCK
chmod +x "$T/mock/keyd" "$T/mock/systemctl"
MOCK_LOG="$T/mock.log" PATH="$T/mock:$PATH" HUAWEI_NO_RELOAD="" "$S" --install keys >/dev/null
grep -qx "systemctl restart keyd" "$T/mock.log" || fail "expected systemctl restart keyd"
! grep -q "UNEXPECTED" "$T/mock.log" || fail "setup.sh called keyd reload"
"$S" --uninstall keys >/dev/null

# Model gate & --force
echo X > "$T/dmi/product_name"; echo X > "$T/dmi/board_name"
! "$S" --install keys >/dev/null 2>&1 || fail "installed on wrong model"
"$S" --install --force keys >/dev/null || fail "--force"
echo "all checks passed"
