#!/bin/bash
# Huawei MateBook 14 (HKD-WXX) setup kit for Omarchy.
# Usage: ./setup.sh --check | --dry-run | --recommended | --install | --uninstall | --verify [--force] [component...]
# Components: keys audio fingerprint fans brightness
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
DMI=${HUAWEI_DMI_DIR:-/sys/class/dmi/id}
KEYD_DIR=${HUAWEI_KEYD_DIR:-/etc/keyd}
HYPR_DIR=${HUAWEI_HYPR_DIR:-$HOME/.config/hypr}
BIN_DIR=${HUAWEI_BIN_DIR:-$HOME/.local/bin}
SYS_BIN_DIR=${HUAWEI_SYS_BIN_DIR:-/usr/local/bin}
SYSTEMD_DIR=${HUAWEI_SYSTEMD_DIR:-/etc/systemd/system}
UDEV_DIR=${HUAWEI_UDEV_DIR:-/etc/udev/rules.d}
SUDO=${HUAWEI_SUDO-sudo}          # empty in tests
NO_RELOAD=${HUAWEI_NO_RELOAD:-}   # set in tests

KEYS_BEGIN="-- BEGIN huawei-matebook-14"
KEYS_END="-- END huawei-matebook-14"
BRIGHT_BEGIN="-- BEGIN huawei-matebook-14-brightness"
BRIGHT_END="-- END huawei-matebook-14-brightness"

KEYD_FILE="$KEYD_DIR/huawei-matebook.conf"
BINDINGS="$HYPR_DIR/bindings.lua"
AUDIO_SCRIPT="$SYS_BIN_DIR/huawei-soundcard-headphones-monitor.sh"
AUDIO_UNIT="$SYSTEMD_DIR/huawei-soundcard-headphones-monitor.service"
AUDIO_RUST_MANIFEST="$HERE/rust/huawei-headphones-monitor/Cargo.toml"
AUDIO_RUST_BIN="$HERE/rust/huawei-headphones-monitor/target/release/huawei-headphones-monitor"
FAN_SCRIPT="$SYS_BIN_DIR/huawei-fan-export"
FAN_UNIT="$SYSTEMD_DIR/huawei-fan-export.service"
FAN_RUST_MANIFEST="$HERE/rust/huawei-fan-export/Cargo.toml"
FAN_RUST_BIN="$HERE/rust/huawei-fan-export/target/release/huawei-fan-export"
FP_RULE="$UDEV_DIR/50-fingerprint-autosuspend.rules"

RECOMMENDED=(keys audio fingerprint)
ALL_COMPONENTS=(keys audio fingerprint fans brightness)

force=0
mode=""
recommended=0
selected=()

is_component() {
  local c
  for c in "${ALL_COMPONENTS[@]}"; do
    [[ $1 == "$c" ]] && return 0
  done
  return 1
}

for a in "$@"; do
  case $a in
    --force) force=1 ;;
    --recommended) recommended=1 ;;
    --check|--dry-run|--install|--uninstall|--verify) mode=$a ;;
    *)
      if is_component "$a"; then
        selected+=("$a")
      else
        echo "unknown option or component: $a" >&2
        sed -n 2,4p "$0" >&2
        exit 2
      fi
      ;;
  esac
done

if (( recommended )); then
  if (( ${#selected[@]} > 0 )); then
    echo "cannot combine --recommended with explicit component names" >&2
    exit 2
  fi
  selected=("${RECOMMENDED[@]}")
  [[ -n $mode ]] || mode=--install
fi

[[ -n $mode ]] || { sed -n 2,4p "$0"; exit 2; }

if (( ${#selected[@]} == 0 )); then
  if [[ $mode == --uninstall ]]; then
    selected=("${ALL_COMPONENTS[@]}")
  else
    selected=("${RECOMMENDED[@]}")
  fi
fi

say() { printf '%s\n' "$*"; }
run() { if [[ $mode == --dry-run ]]; then say "would: $*"; else "$@"; fi; }
srun() {
  if [[ $mode == --dry-run ]]; then
    say "would: ${SUDO:+$SUDO }$*"
  elif [[ -n $SUDO ]]; then
    "$SUDO" "$@"
  else
    "$@"
  fi
}

model_ok() {
  grep -qi huawei "$DMI/sys_vendor" 2>/dev/null &&
    grep -qiE 'HKD-WXX' "$DMI/product_name" "$DMI/board_name" 2>/dev/null
}

append_block() {
  local begin=$1 end=$2 src=$3
  if grep -qF -- "$begin" "$BINDINGS" 2>/dev/null; then
    say "binds already present ($begin)"
    return 0
  fi
  if [[ $mode == --dry-run ]]; then
    say "would: append binds ($begin) to $BINDINGS"
    return 0
  fi
  mkdir -p "$HYPR_DIR"
  if [[ -f $BINDINGS ]]; then
    cp -a "$BINDINGS" "$BINDINGS.bak.$(date +%s)"
  else
    : > "$BINDINGS"
  fi
  if [[ -s $BINDINGS ]]; then
    { printf '\n%s\n' "$begin"; cat "$src"; printf '%s\n' "$end"; } >> "$BINDINGS"
  else
    { printf '%s\n' "$begin"; cat "$src"; printf '%s\n' "$end"; } >> "$BINDINGS"
  fi
}

remove_block() {
  local begin=$1 end=$2
  if ! grep -qF -- "$begin" "$BINDINGS" 2>/dev/null; then
    return 0
  fi
  cp -a "$BINDINGS" "$BINDINGS.bak.$(date +%s)"
  awk -v b="$begin" -v e="$end" '
    $0 == b { skip = 1; if (n > 0 && lines[n] == "") n--; next }
    skip && $0 == e { skip = 0; next }
    !skip { lines[++n] = $0 }
    END { for (i = 1; i <= n; i++) print lines[i] }
  ' "$BINDINGS" > "$BINDINGS.tmp" && mv "$BINDINGS.tmp" "$BINDINGS"
}

check() {
  local rc=0
  if model_ok; then say "ok    model: $(cat "$DMI/product_name") (HKD-WXX, tested)"
  else say "FAIL  model: not a Huawei HKD-WXX (use --force to try anyway)"; rc=1; fi
  if command -v keyd >/dev/null 2>&1; then say "ok    keyd installed (for keys)"
  else say "warn  keyd missing: omarchy pkg add keyd (needed for keys)"; fi
  if command -v hda-verb >/dev/null 2>&1 && command -v alsactl >/dev/null 2>&1; then
    say "ok    hda-verb + alsactl installed (for audio)"
  else
    say "warn  alsa-tools / alsa-utils missing: omarchy pkg add alsa-tools alsa-utils (needed for audio)"
  fi
  if [[ -f $BINDINGS ]]; then say "ok    $BINDINGS"
  else say "warn  $BINDINGS not found (will be created on install)"; fi
  if grep -q 'huawei' /proc/bus/input/devices 2>/dev/null; then say "ok    Huawei WMI hotkeys device"
  else say "warn  Huawei WMI hotkeys device not seen"; fi
  return $rc
}

install_keys() {
  srun mkdir -p "$KEYD_DIR"
  local keyd_backup=""
  if [[ -f $KEYD_FILE ]]; then
    keyd_backup="$KEYD_FILE.bak.$(date +%s)"
    srun cp -a "$KEYD_FILE" "$keyd_backup"
  fi
  srun install -m 644 "$HERE/configs/huawei-matebook.conf" "$KEYD_FILE"
  if [[ -n $NO_RELOAD || $mode == --dry-run ]]; then
    [[ $mode == --dry-run ]] && say "would: keyd check, then systemctl restart keyd"
  else
    if ! srun keyd check >/dev/null 2>&1; then
      say "keyd rejected the combined config, rolling back"
      if [[ -n $keyd_backup && -f $keyd_backup ]]; then
        srun mv -f "$keyd_backup" "$KEYD_FILE"
      else
        srun rm -f "$KEYD_FILE"
      fi
      exit 1
    fi
    srun systemctl enable keyd >/dev/null 2>&1 || true
    srun systemctl restart keyd
  fi
  run mkdir -p "$BIN_DIR"
  run install -m 755 "$HERE/bin/huawei-screensaver" "$HERE/bin/huawei-wifi-toggle" "$BIN_DIR/"
  append_block "$KEYS_BEGIN" "$KEYS_END" "$HERE/configs/bindings.lua"
}

install_audio() {
  local audio_src="$HERE/bin/huawei-soundcard-headphones-monitor.sh"
  if [[ -z ${HUAWEI_NO_CARGO:-} && -f $AUDIO_RUST_MANIFEST ]] &&
    command -v cargo >/dev/null 2>&1 &&
    pkg-config --exists alsa 2>/dev/null; then
    run cargo build --release --manifest-path "$AUDIO_RUST_MANIFEST"
    audio_src="$AUDIO_RUST_BIN"
  fi
  srun mkdir -p "$SYS_BIN_DIR" "$SYSTEMD_DIR"
  srun install -m 755 "$audio_src" "$AUDIO_SCRIPT"
  srun install -m 644 "$HERE/configs/huawei-soundcard-headphones-monitor.service" "$AUDIO_UNIT"
  if [[ -z $NO_RELOAD ]]; then
    srun systemctl daemon-reload
    srun systemctl enable huawei-soundcard-headphones-monitor.service
    srun systemctl restart huawei-soundcard-headphones-monitor.service
  fi
}

install_fingerprint() {
  srun mkdir -p "$UDEV_DIR"
  srun install -m 644 "$HERE/configs/50-fingerprint-autosuspend.rules" "$FP_RULE"
  if [[ -z $NO_RELOAD ]]; then
    srun udevadm control --reload-rules
    srun udevadm trigger --subsystem-match=usb --attr-match=idVendor=27c6 --attr-match=idProduct=5125 || true
  fi
}

install_fans() {
  local fan_src="$HERE/bin/huawei-fan-export"
  if [[ -z ${HUAWEI_NO_CARGO:-} && -f $FAN_RUST_MANIFEST ]] && command -v cargo >/dev/null 2>&1; then
    run cargo build --release --manifest-path "$FAN_RUST_MANIFEST"
    fan_src="$FAN_RUST_BIN"
  fi
  srun mkdir -p "$SYS_BIN_DIR" "$SYSTEMD_DIR"
  srun install -m 755 "$fan_src" "$FAN_SCRIPT"
  srun install -m 644 "$HERE/configs/huawei-fan-export.service" "$FAN_UNIT"
  if [[ -z $NO_RELOAD ]]; then
    srun systemctl daemon-reload
    srun systemctl enable huawei-fan-export.service
    srun systemctl restart huawei-fan-export.service
  fi
}

install_brightness() {
  run mkdir -p "$BIN_DIR"
  run install -m 755 "$HERE/bin/huawei-brightness" "$BIN_DIR/"
  append_block "$BRIGHT_BEGIN" "$BRIGHT_END" "$HERE/configs/brightness-bindings.lua"
}

verify_one() {
  local rc=0 b
  case $1 in
    keys)
      if [[ -f $KEYD_FILE ]]; then say "ok    $KEYD_FILE"; else say "FAIL  keyd config not installed"; rc=1; fi
      if [[ -z $NO_RELOAD ]]; then
        if srun keyd check >/dev/null 2>&1; then say "ok    keyd check"; else say "FAIL  keyd check"; rc=1; fi
      fi
      if grep -qF -- "$KEYS_BEGIN" "$BINDINGS" 2>/dev/null; then say "ok    Hyprland keys binds"; else say "FAIL  keys binds missing"; rc=1; fi
      for b in huawei-screensaver huawei-wifi-toggle; do
        if [[ -x $BIN_DIR/$b ]]; then say "ok    $BIN_DIR/$b"; else say "FAIL  $b missing"; rc=1; fi
      done
      ;;
    audio)
      if [[ -x $AUDIO_SCRIPT ]]; then say "ok    $AUDIO_SCRIPT"; else say "FAIL  $AUDIO_SCRIPT missing"; rc=1; fi
      if [[ -f $AUDIO_UNIT ]]; then say "ok    $AUDIO_UNIT"; else say "FAIL  $AUDIO_UNIT missing"; rc=1; fi
      ;;
    fingerprint)
      if [[ -f $FP_RULE ]]; then say "ok    $FP_RULE"; else say "FAIL  $FP_RULE missing"; rc=1; fi
      ;;
    fans)
      if [[ -x $FAN_SCRIPT ]]; then say "ok    $FAN_SCRIPT"; else say "FAIL  $FAN_SCRIPT missing"; rc=1; fi
      if [[ -f $FAN_UNIT ]]; then say "ok    $FAN_UNIT"; else say "FAIL  $FAN_UNIT missing"; rc=1; fi
      ;;
    brightness)
      if [[ -x $BIN_DIR/huawei-brightness ]]; then say "ok    $BIN_DIR/huawei-brightness"; else say "FAIL  huawei-brightness missing"; rc=1; fi
      if grep -qF -- "$BRIGHT_BEGIN" "$BINDINGS" 2>/dev/null; then say "ok    Hyprland brightness binds"; else say "FAIL  brightness binds missing"; rc=1; fi
      ;;
  esac
  return $rc
}

uninstall_one() {
  case $1 in
    keys)
      srun rm -f "$KEYD_FILE"
      [[ -n $NO_RELOAD ]] || srun systemctl restart keyd 2>/dev/null || true
      run rm -f "$BIN_DIR/huawei-screensaver" "$BIN_DIR/huawei-wifi-toggle"
      remove_block "$KEYS_BEGIN" "$KEYS_END"
      ;;
    audio)
      if [[ -z $NO_RELOAD ]]; then
        srun systemctl disable --now huawei-soundcard-headphones-monitor.service 2>/dev/null || true
      fi
      srun rm -f "$AUDIO_UNIT" "$AUDIO_SCRIPT"
      [[ -n $NO_RELOAD ]] || srun systemctl daemon-reload 2>/dev/null || true
      ;;
    fingerprint)
      srun rm -f "$FP_RULE"
      [[ -n $NO_RELOAD ]] || srun udevadm control --reload-rules 2>/dev/null || true
      ;;
    fans)
      if [[ -z $NO_RELOAD ]]; then
        srun systemctl disable --now huawei-fan-export.service 2>/dev/null || true
      fi
      srun rm -f "$FAN_UNIT" "$FAN_SCRIPT"
      [[ -n $NO_RELOAD ]] || srun systemctl daemon-reload 2>/dev/null || true
      ;;
    brightness)
      run rm -f "$BIN_DIR/huawei-brightness"
      remove_block "$BRIGHT_BEGIN" "$BRIGHT_END"
      ;;
  esac
}

install_selected() {
  if ! model_ok && (( force == 0 )); then
    say "Not a Huawei HKD-WXX. Re-run with --force to install anyway."
    exit 1
  fi
  local c
  for c in "${selected[@]}"; do
    "install_${c}"
  done
  say "done (${selected[*]})."
}

verify_selected() {
  local rc=0 c
  for c in "${selected[@]}"; do
    verify_one "$c" || rc=1
  done
  return $rc
}

uninstall_selected() {
  local c
  for c in "${selected[@]}"; do
    uninstall_one "$c"
  done
  say "removed (${selected[*]}). Backups (*.bak.*) are left in place."
}

case $mode in
  --check) check ;;
  --verify) verify_selected ;;
  --install|--dry-run) install_selected ;;
  --uninstall) uninstall_selected ;;
esac
