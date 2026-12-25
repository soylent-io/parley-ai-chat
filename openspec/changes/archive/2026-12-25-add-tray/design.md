# Design

## Context

Change 3 decides closing with `on_close_requested(os, keep_in_dock)` and has one quit path (`quit()`), which stops in-flight work and runs the shutdown hooks. Lurky (`../lurky-app-sample`), the template Parley started from, has a tested tray: `lurky-platform/src/tray/` (menu model, `Tray` trait, `Recorder` fake, `tray-icon` and `ksni` adapters) and `lurky-app/src/tray.rs`. Earlier syncs left it out. Requirements are in `specs/`.

## Goals / Non-Goals

**Goals:**
- Lurky's tray module with as few changes as possible, so later syncs stay easy.
- Menu, clicks and close decision tested without an OS tray.

**Non-Goals:**
- "Menu bar only" mode without a Dock icon (Lurky has it), status line, badge or text next to the icon.
- Recent chats or New chat in the menu.
- A setting to hide the icon.
- Start at login.

## Decisions

### Menu

| Item | Action |
|---|---|
| Open Parley | Open or focus the main window |
| Settings… | Open or focus the main window with the Settings view |
| — | |
| About Parley | Open or focus the About window; the main window stays as it is |
| — | |
| Quit | `quit()`, as Ctrl-Q; on macOS the same path as Cmd-Q |

The menu is fixed, so it is set once. Items map to existing messages (`ShowWindow(Main)`, `OpenSettings`, `ShowWindow(About)`, `Quit`); `OpenSettings` must also open the main window when it is closed. If the chats could not be opened (change 4), Settings… only shows the main window with the error.

### Clicks

| | Primary click | Secondary click |
|---|---|---|
| macOS | Menu | Menu |
| Windows | Open Parley | Menu |
| Linux | Open Parley (hosts may show the menu instead) | Menu |

### Closing the main window
`on_close_requested(os, keep_running, has_tray)`:

| OS | `keep_running` | Tray icon | Action |
|---|---|---|---|
| macOS | on | any | `CloseWindow` (the Dock icon remains) |
| Windows, Linux | on | yes | `CloseWindow` |
| Windows, Linux | on | no | `Quit` |
| any | off | any | `Quit` |

Before the tray is created `has_tray` is false. If the Linux tray host goes away while the window is open, the next close quits; if it goes away while the window is closed, the app keeps running and a second launch reopens the window.

### Setting
`keep_in_dock` is renamed to `keep_running` without migration: nothing has been released. The toggle is shown on macOS always, elsewhere only with a tray icon; on Linux without a tray host the Settings view says how to get one instead.

### Creation
The icon is created on the main thread after boot (`Effect::CreateTray`), as in Lurky: `tray-icon` needs the running event loop. A failure is logged and the app runs without a tray. The tray adds no timers. Quitting removes the icon before `process::exit`, or Windows leaves a dead icon behind.

### Icons
Tray glyphs derived from `packaging/icons/parley.svg`: a black template image on macOS (36 px), colour on Windows and Linux (32 px), rendered by `scripts/render-tray-icons` and committed.

### Platforms
- **macOS:** `tray-icon` (`NSStatusItem`) beside the Dock icon. Opening a window from the tray must activate the app; `WindowOpened` already does.
- **Windows:** `tray-icon`; new icons may start in the overflow area.
- **Linux:** `ksni` (StatusNotifierItem over D-Bus, X11 and Wayland). KDE works as is; GNOME needs the AppIndicator extension (preinstalled on Ubuntu).

### Implementation notes
- The icon is removed at the start of `quit()`, together with the windows; every quit path goes through it.
- `ksni` reports when the tray host goes away or returns (`TrayEvent::HostChanged`); the icon counts as absent in between. A host that is missing at startup is not waited for: Parley must be restarted, as the hint says.
- The Linux hint is shown for any missing icon, also when D-Bus is not available; the log has the reason. On Windows without an icon the section "Window" is hidden.
- Focusing a window activates the app first, or on macOS "Open Parley" would do nothing while the app is hidden (Cmd-H).
- While a confirmation dialog is open, Settings… cancels it (it would cover the Settings view); Open Parley and About Parley leave it open; Quit quits.
- If the chats could not be opened, closing the window quits on every platform: they are opened once per start, so a kept instance would show the old error on every launch.
- Wayland: winit cannot focus an open window (no activation tokens for existing windows), so the tray only opens a closed one there; documented in `docs/tray.md`.
- macOS icons are drawn at 2 pixels per point (`Icon::from_rgba_with_scale`), 18 pt.
- Windows: an installer meets a running app after the window was closed; `docs/install.md` says to quit from the tray first.
- `window_icon.rs` uses the tray module's PNG decoder.

## Risks / Trade-offs

- [Windows and Linux users expect closing to quit] → the setting turns it off; the tray menu has Quit; documented in the README.
- [Hidden Windows overflow icon makes the app look closed] → a second launch reopens the window.
- [Changes 16 and 21 assume no closed-window state on Windows and Linux] → they are planned after this one; their designs are adjusted when they start.
