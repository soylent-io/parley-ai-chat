# Proposal

## Why

The imported Lurky foundation keeps the process running after the window closes on every platform, with Dock-click reopen and a graceful Cmd-Q path on macOS. Parley follows platform conventions instead (see the platform matrix in `openspec/references/architecture.md`): on macOS the app stays in the Dock, so a long reply or an MCP server keeps running with the window closed; on Windows and Linux, with no tray icon, closing the window quits. Quitting must stop everything the app started.

## What Changes

- Windows and Linux: closing the main window quits (today it keeps running).
- macOS: "Keep running in the Dock when the window is closed" setting, on by default; off → closing quits. Cmd-W closes the window.
- An `InFlight` registry and shutdown hooks in the app: closing the window never stops work; every quit path stops in-flight work and runs shutdown hooks (e.g. MCP servers, change 18) before exiting, bounded by the existing 5 s quit timeout.
- Already in place and kept: Dock-click reopen and the `applicationShouldTerminate:` hook (Cmd-Q, app menu, Dock menu, logout) in `parley-platform::macos`, relaunch reopening the window.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `app-shell`: "Closing the window keeps the app running" becomes "Closing the main window" (per-platform behavior, Cmd-W); "Explicit quit" lists quit paths and stops background work; new "Work continues without a window".
- `app-settings`: new "Keep running in the Dock" setting.

## Impact

- `parley-app`: close decision, Cmd-W, `InFlight`/shutdown hooks in the quit path, setting row in the Settings view (macOS only).
- `parley-core`: `keep_in_dock` setting (default `true`).
- Depends on add-app-foundation. add-chat-view registers replies in `InFlight`; add-mcp-servers registers its stop as a shutdown hook.
