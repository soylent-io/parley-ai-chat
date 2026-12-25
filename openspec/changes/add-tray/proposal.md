# Proposal

## Why

Parley can only be reached through its window or, on macOS, the Dock. On Windows and Linux closing the window quits the app and stops a reply in progress. A tray icon keeps Parley one click away on every platform.

## What Changes

- Icon in the macOS menu bar, the Windows notification area and the Linux status area, with the menu: Open Parley, Settings…, About Parley, Quit.
- **BREAKING:** on Windows and Linux, closing the main window keeps the app running in the tray. Without a tray icon it still quits.
- "Keep running in the Dock when the window is closed" becomes "Keep running when the window is closed" on every platform with a tray icon, and stays available on macOS without one. On by default.
- macOS keeps its Dock icon and Dock mode.

## Capabilities

### New Capabilities
- `tray`: tray icon, its menu and what a click does.

### Modified Capabilities
- `app-shell`: closing the main window and quitting take the tray into account.
- `app-settings`: the keep-running setting applies to every platform.

## Impact

- `parley-platform`: `tray` module from Lurky (`tray-icon` on macOS and Windows, `ksni` on Linux; no GTK).
- `parley-app`: `src/tray.rs` (menu, actions), close decision, Settings view; `parley-core`: setting `keep_in_dock` renamed to `keep_running`.
- `packaging/icons/tray/`, `scripts/render-tray-icons`, `docs/tray.md`, README, `docs/troubleshooting.md`, the platform matrix in `openspec/references/architecture.md`.
