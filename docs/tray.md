# Tray icon

Parley shows an icon in the macOS menu bar, the Windows notification area and the Linux status area while it runs, with or without a window.

## Menu

| Item | Does |
|---|---|
| Open Parley | Opens or focuses the main window |
| Settings… | Opens or focuses the Settings window; the main window stays as it is |
| About Parley | Opens or focuses the About window; the main window stays as it is |
| Quit | Quits, stopping replies in progress |

## Clicks

| | Primary (left) click | Secondary (right) click |
|---|---|---|
| macOS | Menu | Menu |
| Windows | Open Parley | Menu |
| Linux | Open Parley (some desktops show the menu instead) | Menu |

What closing the window does: see [Closing and quitting](../README.md#closing-and-quitting).

## Windows

Windows may put a new icon in the overflow area (the arrow next to the notification area); drag it to the taskbar to keep it visible.

## Linux

The icon uses the StatusNotifierItem protocol over D-Bus (X11 and Wayland, no GTK):

- **KDE Plasma** and most other desktops with a system tray: works out of the box.
- **GNOME**: needs the [AppIndicator and KStatusNotifierItem Support](https://extensions.gnome.org/extension/615/appindicator-support/) extension (preinstalled on Ubuntu as "Ubuntu AppIndicators"). Restart Parley after enabling it.

Under Wayland an app cannot raise its own open window: Open Parley, Settings… and a click then open a closed window but leave one that is behind others where it is.

Without a tray, the Settings window says how to get one. If the tray goes away while Parley runs, closing the window quits; if the window is already closed, Parley keeps running and launching it again reopens the window. The icon returns with the tray.

## Icons

The PNGs in `packaging/icons/tray/` (macOS: black template glyph, 36 px; Windows and Linux: colour, 32 px) are rendered from `packaging/icons/parley.svg` by `scripts/render-tray-icons` (needs `rsvg-convert` and `python3`).
