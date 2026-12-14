-- F8 projection icon (the firmware sends Super+P): Omarchy display panel.
o.bind("SUPER + P", "Display (F8 projection key)", { panel = "omarchy.monitor" })
-- F9 Wi-Fi icon (keyd renames KEY_WLAN to F19): toggle Wi-Fi.
o.bind("F19", "Wi-Fi toggle (F9 key)", "huawei-wifi-toggle")
-- F10 media icon (Huawei PC Manager key, XF86Tools): screensaver.
o.bind("XF86Tools", "Screensaver (F10 key)", "huawei-screensaver")
