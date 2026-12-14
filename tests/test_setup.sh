#!/bin/bash
# Runs setup.sh against a simulated machine in a temp dir. No root, no keyd.
set -euo pipefail
S=$(cd "$(dirname "$0")/.." && pwd)/setup.sh
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
mkdir -p "$T"/dmi "$T"/hypr "$T"/keyd "$T"/bin "$T"/mock
echo HUAWEI > "$T/dmi/sys_vendor"; echo HKD-WXX > "$T/dmi/product_name"; echo HKD-WXX-PCB > "$T/dmi/board_name"
printf -- '-- user binds\no.bind("SUPER + X", "x", "true")\n' > "$T/hypr/bindings.lua"
cp "$T/hypr/bindings.lua" "$T/hypr/bindings.orig"
export HUAWEI_DMI_DIR=$T/dmi HUAWEI_KEYD_DIR=$T/keyd HUAWEI_HYPR_DIR=$T/hypr HUAWEI_BIN_DIR=$T/bin HUAWEI_SUDO="" HUAWEI_NO_RELOAD=1
fail() { echo "FAIL: $*"; exit 1; }

"$S" --dry-run >/dev/null; [ ! -e "$T/keyd/huawei-matebook.conf" ] || fail "dry-run wrote files"
"$S" --install >/dev/null
"$S" --verify >/dev/null || fail "verify after install"
[ "$(grep -c 'BEGIN huawei' "$T/hypr/bindings.lua")" = 1 ] || fail "block count"
"$S" --install >/dev/null; [ "$(grep -c 'BEGIN huawei' "$T/hypr/bindings.lua")" = 1 ] || fail "install not idempotent"
grep -q '^0001:0001' "$T/keyd/huawei-matebook.conf" || fail "ids not scoped"
! grep -qx '\*' "$T/keyd/huawei-matebook.conf" || fail "wildcard id present"
"$S" --uninstall >/dev/null
[ ! -e "$T/keyd/huawei-matebook.conf" ] && [ ! -e "$T/bin/huawei-screensaver" ] || fail "uninstall left files"
! grep -q huawei "$T/hypr/bindings.lua" || fail "binds left"
cmp -s "$T/hypr/bindings.lua" "$T/hypr/bindings.orig" || fail "uninstall altered original bindings.lua"

# Fresh install when bindings.lua does not exist yet
rm -f "$T/hypr/bindings.lua"
"$S" --install >/dev/null || fail "install with missing bindings.lua"
grep -qF -- "-- BEGIN huawei-matebook-14" "$T/hypr/bindings.lua" || fail "binds missing after fresh install"
"$S" --uninstall >/dev/null

# Failed keyd check restores a pre-existing keyd config instead of deleting it
printf '# pre-existing\n' > "$T/keyd/huawei-matebook.conf"
cat > "$T/mock/keyd" <<'MOCK'
#!/bin/bash
exit 1
MOCK
chmod +x "$T/mock/keyd"
if PATH="$T/mock:$PATH" HUAWEI_NO_RELOAD="" "$S" --install >/dev/null 2>&1; then
  fail "install succeeded despite failing keyd check"
fi
[ "$(cat "$T/keyd/huawei-matebook.conf")" = "# pre-existing" ] || fail "failed keyd check did not restore pre-existing config"
rm -f "$T/keyd/huawei-matebook.conf"

echo X > "$T/dmi/product_name"; echo X > "$T/dmi/board_name"
! "$S" --install >/dev/null 2>&1 || fail "installed on wrong model"
"$S" --install --force >/dev/null || fail "--force"
echo "all 11 checks passed"
