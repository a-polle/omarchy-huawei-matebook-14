#!/bin/bash
# Huawei MateBook 14 (HKD-WXX) function-row setup for Omarchy.
# Usage: ./setup.sh --check | --dry-run | --install | --uninstall | --verify [--force]
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
DMI=${HUAWEI_DMI_DIR:-/sys/class/dmi/id}
KEYD_DIR=${HUAWEI_KEYD_DIR:-/etc/keyd}
HYPR_DIR=${HUAWEI_HYPR_DIR:-$HOME/.config/hypr}
BIN_DIR=${HUAWEI_BIN_DIR:-$HOME/.local/bin}
SUDO=${HUAWEI_SUDO-sudo}          # empty in tests
NO_RELOAD=${HUAWEI_NO_RELOAD:-}   # set in tests
BEGIN="-- BEGIN huawei-matebook-14"
END="-- END huawei-matebook-14"
KEYD_FILE="$KEYD_DIR/huawei-matebook.conf"
BINDINGS="$HYPR_DIR/bindings.lua"
force=0 mode=""

for a in "$@"; do
  case $a in
    --force) force=1 ;;
    --check|--dry-run|--install|--uninstall|--verify) mode=$a ;;
    *) echo "unknown option: $a" >&2; exit 2 ;;
  esac
done
[ -n "$mode" ] || { sed -n 2,3p "$0"; exit 2; }

say() { printf '%s\n' "$*"; }
run() { if [ "$mode" = --dry-run ]; then say "would: $*"; else "$@"; fi; }
srun() { if [ "$mode" = --dry-run ]; then say "would: $SUDO $*"; else $SUDO "$@"; fi; }

model_ok() {
  grep -qi huawei "$DMI/sys_vendor" 2>/dev/null &&
    grep -qiE 'HKD-WXX' "$DMI/product_name" "$DMI/board_name" 2>/dev/null
}

check() {
  local rc=0
  if model_ok; then say "ok    model: $(cat "$DMI/product_name") (HKD-WXX, tested)"
  else say "FAIL  model: not a Huawei HKD-WXX (use --force to try anyway)"; rc=1; fi
  command -v keyd >/dev/null && say "ok    keyd installed" || { say "FAIL  keyd missing: omarchy pkg add keyd"; rc=1; }
  [ -f "$BINDINGS" ] && say "ok    $BINDINGS" || { say "FAIL  $BINDINGS not found (Omarchy 4.x Lua config)"; rc=1; }
  grep -q 'huawei' /proc/bus/input/devices 2>/dev/null && say "ok    Huawei WMI hotkeys device" || say "warn  Huawei WMI hotkeys device not seen"
  return $rc
}

verify() {
  local rc=0
  [ -f "$KEYD_FILE" ] && say "ok    $KEYD_FILE" || { say "FAIL  keyd config not installed"; rc=1; }
  [ -n "$NO_RELOAD" ] || { $SUDO keyd check >/dev/null 2>&1 && say "ok    keyd check" || { say "FAIL  keyd check"; rc=1; }; }
  grep -qF -- "$BEGIN" "$BINDINGS" 2>/dev/null && say "ok    Hyprland binds" || { say "FAIL  binds missing"; rc=1; }
  for b in huawei-screensaver huawei-wifi-toggle; do
    [ -x "$BIN_DIR/$b" ] && say "ok    $BIN_DIR/$b" || { say "FAIL  $b missing"; rc=1; }
  done
  return $rc
}

install_all() {
  if ! model_ok && [ $force -eq 0 ]; then say "Not a Huawei HKD-WXX. Re-run with --force to install anyway."; exit 1; fi
  # keyd: own file, validated before reload
  srun mkdir -p "$KEYD_DIR"
  if [ -f "$KEYD_FILE" ]; then srun cp -a "$KEYD_FILE" "$KEYD_FILE.bak.$(date +%s)"; fi
  srun install -m 644 "$HERE/configs/huawei-matebook.conf" "$KEYD_FILE"
  if [ -n "$NO_RELOAD" ] || [ "$mode" = --dry-run ]; then
    if [ "$mode" = --dry-run ]; then say "would: keyd check, then keyd reload"; fi
  else
    if ! $SUDO keyd check >/dev/null 2>&1; then
      say "keyd rejected the combined config, rolling back"
      $SUDO rm -f "$KEYD_FILE"; exit 1
    fi
    $SUDO systemctl enable --now keyd >/dev/null 2>&1 || true
    $SUDO keyd reload
  fi
  # helpers
  run mkdir -p "$BIN_DIR"
  run install -m 755 "$HERE/bin/huawei-screensaver" "$HERE/bin/huawei-wifi-toggle" "$BIN_DIR/"
  # binds: marker block appended to the user's bindings.lua
  if grep -qF -- "$BEGIN" "$BINDINGS" 2>/dev/null; then
    say "binds already present"
  else
    if [ "$mode" = --dry-run ]; then say "would: append binds to $BINDINGS"
    else
      cp -a "$BINDINGS" "$BINDINGS.bak.$(date +%s)"
      { printf '\n%s\n' "$BEGIN"; cat "$HERE/configs/bindings.lua"; printf '%s\n' "$END"; } >> "$BINDINGS"
    fi
  fi
  say "done. Hyprland reloads on save; keys: F3/scale Print, F8 display, F9 Wi-Fi, F10 screensaver."
}

uninstall_all() {
  srun rm -f "$KEYD_FILE"
  [ -n "$NO_RELOAD" ] || $SUDO keyd reload 2>/dev/null || true
  run rm -f "$BIN_DIR/huawei-screensaver" "$BIN_DIR/huawei-wifi-toggle"
  if grep -qF -- "$BEGIN" "$BINDINGS" 2>/dev/null; then
    cp -a "$BINDINGS" "$BINDINGS.bak.$(date +%s)"
    sed -i "/^$BEGIN\$/,/^$END\$/d" "$BINDINGS"
  fi
  say "removed. Backups (*.bak.*) are left in place."
}

case $mode in
  --check) check ;;
  --verify) verify ;;
  --install|--dry-run) install_all ;;
  --uninstall) uninstall_all ;;
esac
