# Omarchy on the Huawei MateBook 14 (HKD-WXX)

Function-row keys for the Huawei MateBook 14 under [Omarchy](https://omarchy.org). Out of the box, three icons on this laptop do nothing useful or do something harmful, and there is no Print key.

**Tested on one machine:** Huawei HKD-WXX (board HKD-WXX-PCB, BIOS 1.20), i7-11370H, Omarchy 4.6.1, keyd 2.6.0. Other Huawei models send different scancodes, so the installer refuses to run elsewhere unless you pass `--force`. Reports from other models are welcome.

| Key | What the firmware sends | Result after setup |
| --- | --- | --- |
| F3, "scale" key | `sysrq` (via keyd) | Print, so Omarchy's screenshot shortcuts work |
| F8 projection icon | Super+P | Omarchy display panel |
| F9 Wi-Fi icon | `KEY_WLAN` | Renamed to `F19`; toggles Wi-Fi (stock behaviour switches Wi-Fi off by itself) |
| F10 media icon | `XF86Tools` | Starts the screensaver |

keyd only matches the internal keyboard (`0001:0001`) and the Huawei WMI hotkeys device (`0000:0000`). External keyboards are not touched.

## Install

Review the scripts first, then run as your regular user.

```bash
omarchy pkg add keyd        # if not installed
./setup.sh --check          # read-only
./setup.sh --dry-run        # shows what would change
./setup.sh --install
./setup.sh --verify
```

It writes `/etc/keyd/huawei-matebook.conf` (checked with `keyd check` before reload, rolled back on error), two helpers in `~/.local/bin`, and a marked block at the end of `~/.config/hypr/bindings.lua`. Existing files are backed up as `*.bak.<timestamp>`.

If another file in `/etc/keyd` already matches `*` or these devices, keyd uses the first match. Remove the overlap first.

## Undo

```bash
./setup.sh --uninstall
```

## Tests

```bash
bash tests/test_setup.sh
```

The tests run the installer against a simulated machine in a temp directory. They don't need root, keyd or Hyprland, and they don't press keys. The key behaviour itself was checked by hand on the tested laptop.

## Not covered

Fn-lock, keyboard backlight, fan control and the microphone-mute LED are not handled here.

License: MIT.
