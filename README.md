# Omarchy on the Huawei MateBook 14 (HKD-WXX)

Modular post-install fixes for the Huawei MateBook 14 (`HKD-WXX`) running [Omarchy](https://omarchy.org). Wi-Fi (`iwlwifi`), Bluetooth, Iris Xe graphics, touchpad and backlight work out of the box on Omarchy 4.6.1; this kit covers the remaining hardware quirks.

**Tested on one machine:** Huawei HKD-WXX (board `HKD-WXX-PCB`, BIOS `1.20`), Core i7-11370H, Iris Xe, Omarchy 4.6.1, kernel `7.3.6-17-omarchy`, keyd 2.6.0. The installer refuses to run on other models unless you pass `--force`.

## Components

| Component | In `--recommended` | What it fixes |
| --- | --- | --- |
| `keys` | Yes | Function-row keys via `keyd` + Hyprland: F3/scale → Print, F8 → Display panel, F9 (`KEY_WLAN` → `F19`) → Wi-Fi toggle, F10 (`XF86Tools`) → screensaver. Scoped to internal keyboard (`0001:0001`) and Huawei WMI (`0000:0000`) |
| `audio` | Yes | 3.5 mm jack routing. With `cargo` and `alsa-lib`, the Rust monitor locates the `sof-hda-dsp` card, checks for codec `0x14f11f86` and routes its coupled widgets via `HDA_IOCTL_VERB_WRITE`. WirePlumber selects the desktop output. Other codecs are left alone. The Bash fallback uses `alsactl monitor` and `hda-verb` on card 0. |
| `fingerprint` | Yes | Udev rule allowing the unsupported Goodix `27c6:5125` fingerprint reader to autosuspend instead of staying powered continuously |
| `fans` | Opt-in | Read-only `ec_sys` exporter (zero-dependency Rust binary when `cargo` is installed, with a Python fallback) using 5-byte `pread` reads to publish EC fan tachometers (`fan1_input`, `fan2_input`, `temp1_input`) and ACPI `SEN*` zones under `/run/huawei-fan/` |
| `brightness` | Opt-in | Brightness keys (`intel_backlight`) that dim all the way to raw `0` (screen off) and step back up cleanly (`1%` steps ≤ 5%, `5%` above) |

## Install

Review the scripts first, then run as your regular user.

```bash
omarchy pkg add keyd alsa-tools alsa-utils   # if not installed
./setup.sh --check                           # read-only
./setup.sh --dry-run --recommended           # preview keys, audio, fingerprint
./setup.sh --recommended
./setup.sh --verify
```

To add opt-in components (or install only specific ones):

```bash
./setup.sh --dry-run fans brightness
./setup.sh --install fans brightness
```

`setup.sh` validates `/etc/keyd/huawei-matebook.conf` with `keyd check` before restarting `keyd` via `systemctl restart keyd` (rolling back on error), backs up edited files as `*.bak.<timestamp>`, and keeps Hyprland binds in marked blocks in `~/.config/hypr/bindings.lua`.

If another file in `/etc/keyd` already matches `*` or `0001:0001` / `0000:0000`, keyd uses the first match. Remove the overlap first.

## Undo

```bash
./setup.sh --uninstall              # removes all installed kit components
./setup.sh --uninstall fans         # or remove one component
```

## Tests

```bash
bash tests/test_setup.sh
cargo test --manifest-path rust/huawei-fan-export/Cargo.toml
cargo test --manifest-path rust/huawei-headphones-monitor/Cargo.toml
```

The tests run `setup.sh` against a simulated machine in a temp directory (no root, keyd, systemd or Hyprland required). Hardware behavior itself was verified on the tested HKD-WXX.

## Not covered

Fn-lock, keyboard backlight, fan speed control and the microphone-mute LED are not handled here.

License: MIT.
