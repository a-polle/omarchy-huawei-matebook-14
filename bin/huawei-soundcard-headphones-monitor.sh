#!/bin/bash
# Event-driven headphone/speaker routing monitor for Huawei MateBook 14 (HKD-WXX).
#
# Codec widgets 0x16 (headphone jack) and 0x17 (internal speakers) are coupled
# on /dev/snd/hwC0D0, so switching requires GPIO + EAPD verbs via hda-verb.
# Blocks in `alsactl monitor` so the CPU stays in deep C-states while idle,
# re-asserting at most every POLL_CEILING seconds.

readonly HWDEV=/dev/snd/hwC0D0
readonly POLL_CEILING=5

if pidof -o %PPID -x "$0" >/dev/null 2>&1; then
  echo "Script $0 already running"
  exit 1
fi

move_output() {
  hda-verb "$HWDEV" 0x16 0x701 "$@" >/dev/null 2>&1
}

move_output_to_speaker() {
  move_output 0x0001
}

move_output_to_headphones() {
  move_output 0x0000
}

switch_to_speaker() {
  move_output_to_speaker
  hda-verb "$HWDEV" 0x17 0x70C 0x0002 >/dev/null 2>&1
  hda-verb "$HWDEV" 0x1 0x715 0x2 >/dev/null 2>&1
}

switch_to_headphones() {
  move_output_to_headphones
  hda-verb "$HWDEV" 0x17 0x70C 0x0000 >/dev/null 2>&1
  hda-verb "$HWDEV" 0x1 0x717 0x2 >/dev/null 2>&1
  hda-verb "$HWDEV" 0x1 0x716 0x2 >/dev/null 2>&1
  hda-verb "$HWDEV" 0x1 0x715 0x0 >/dev/null 2>&1
}

get_sound_card_index() {
  local card_index
  card_index=$(grep sof-hda-dsp /proc/asound/cards 2>/dev/null | head -n1 | grep -Eo "^[[:space:]]*[0-9]+")
  card_index="${card_index#"${card_index%%[![:space:]]*}"}"
  echo "$card_index"
}

sleep 2

card_index=$(get_sound_card_index)
if [[ -z $card_index ]]; then
  echo "sof-hda-dsp card not found in /proc/asound/cards" >&2
  exit 1
fi

old_status=0

while true; do
  jack=$(amixer "-c${card_index}" get Headphone 2>/dev/null || true)

  if [[ $jack == *"[off]"* ]]; then
    status=1
    move_output_to_speaker
  else
    status=2
    move_output_to_headphones
  fi

  if [[ $status -ne $old_status ]]; then
    case "$status" in
      1)
        echo "Headphones disconnected"
        switch_to_speaker
        ;;
      2)
        echo "Headphones connected"
        switch_to_headphones
        ;;
    esac
    old_status=$status
  fi

  timeout "$POLL_CEILING" alsactl monitor "hw:${card_index}" >/dev/null 2>&1 || true
done
