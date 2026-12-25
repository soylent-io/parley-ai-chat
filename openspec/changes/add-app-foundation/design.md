# Design

## Context

The imported Lurky foundation (`openspec/changes/archive/2026-12-01-add-lurky-foundation/`, synced in `2026-12-07-sync-lurky`, main specs `app-shell`, `app-settings`) provides: `iced::daemon` with windows tracked by `WindowKind` (main, About), `update` returning testable `Effect`s, the core worker (only settings writer), settings store, rolling logs, theme via `dark-light`, single instance over a local socket (`activate`, `close-window`), macOS Dock-reopen and terminate hooks, `PARLEY_PROFILE_DIR`/`PARLEY_BACKGROUND`, `cargo xtask footprint`. This change only adapts it to Parley. Motivation: see proposal.md.

## Goals / Non-Goals

**Goals:**
- The window layout and Settings view later changes extend without restructuring.
- Remove sample-only features that do not fit a chat app.

**Non-Goals:**
- Close/quit behavior per platform, Keep-in-Dock setting, in-flight work registry (add-dock-mode).
- New crates (`parley-providers`, `parley-mcp`: changes 5 and 18).
- Live OS theme following; the import's re-read on window open/focus stays.

## Decisions

### Layout
`row![sidebar, rule::vertical, chat_pane]`. Sidebar: 260 logical px, "No chats yet" and a gear button (Settings) at the bottom. Chat pane: the chat (now a placeholder text) or, while `settings_open` is set, the Settings view over it; add-session-sidebar and add-chat-view replace the placeholders. The flag lives in app state, not in the window, so a reopened window shows the same. A flag rather than a pane variant with a "return to" copy: the selected chat may change while Settings is open.

### Settings view
Sections: Appearance (theme picker), Diagnostics (log folder path; an "Open" button comes with change 8's opener), About (a button opening the About window, `WindowKind::About`). A Close button and Esc return to the previous pane. Cmd-, (macOS) / Ctrl-, (Windows, Linux) via the keyboard subscription, matched by physical key where the layout types a non-Latin character on it (Hebrew and Greek type ASCII punctuation on Q: no Ctrl-Q there, which leaves those layouts without a way to quit on Windows and Linux until add-dock-mode makes closing the window quit; accepted, since accepting the key would make Ctrl-' quit on Dvorak); pressed in the About window it also shows the main window. Esc acts only in the main window and only if no widget used it; command shortcuts work whatever has the focus. iced 0.14 dropdowns ignore Esc, so Esc with the theme list open closes the whole view, as the spec says for the view; nothing is lost because changes apply at once. Each later change adds one section function; no registry.

### Remove Start at login
Removed rather than kept off: a chat client has nothing to do at login (MCP servers start on first use, nothing runs on a schedule), on Windows/Linux a login start would just open a window, and it drops the `auto-launch` dependency, the reconcile-at-startup path and the `manage_login_items` option. Parley never shipped, so no OS registration needs cleanup; a leftover `start_at_login` key is ignored as unknown. The sample Quit button goes too; Quit stays in the macOS app menu and on Ctrl-Q (Windows, Linux).

### Window geometry
`Settings.window: Option<WindowGeometry { width, height, x: Option<f32>, y: Option<f32>, scale: Option<f32> }>` (logical px). `update` tracks `window::Event::Resized`/`Moved` in memory (`geometry::Tracker`) and sends `SaveWindow` 1 s after the last event (one pending `Task` replaced per event) and on close. Pure `restore_geometry(saved, is_visible: impl Fn(Point) -> bool) -> (Size, Position)`: clamps to the minimum size, centers the window (title bar never above the monitor, also when the window is larger) when no position is saved or no part of the title bar is visible (left end, middle and right end are checked).

- The window's actual geometry is read after opening (again if it changed meanwhile, or when its scale changes), as the baseline: resizing alone then also saves the position, and a launch without changes saves nothing. Events before the first reading come from opening the window (moving it into place, centering) and are not saved, so a launch without the external monitor keeps the position on it (on X11 a later move by the window manager looks like the user's and is saved).
- Windows: iced reports positions divided by the scale of the window's monitor, but winit restores them with the primary monitor's current scale. `scale` keeps the former, so the position is converted through physical pixels when restoring. If winit created the window on a monitor with another scale, it is moved to the saved position once after opening; a window placed elsewhere by the user or a tool is left there.
- Windows reports a minimized window as size 0×0 at (-32000, -32000) physical px; these values are ignored.
- Geometry is saved without the user touching a setting, so a settings file that cannot be read (after brief retries) must not be lost to it: the file stays in place, saving geometry fails while it is unusable, and only a setting changed by the user replaces the file, which is first set aside like a corrupt one. For the same reason `Command::SaveWindow` updates only `[window]` and keeps the rest of the file as it is on disk (hand edits, keys of a newer version). A failed save is retried when the main window closes and on quit.
- The default size shrinks to the primary monitor's work area on macOS and Windows (1366×768 at 125 % is only 614 logical px high), not below the minimum.
- Sizes above 16384 px are treated as damage. An unusable `[window]` or `theme` value takes its default without discarding the file.
- Each move event passes through `update`, so dragging rebuilds the (small) view. Accepted: debouncing in the subscription would need an asynchronous geometry read before closing.
- Maximized and full-screen state is not saved; the window reopens with that size as a normal window.

| | macOS | Windows | Linux X11 | Linux Wayland |
|---|---|---|---|---|
| Size | restored | restored | restored | restored |
| Position | restored if an `NSScreen` contains it | restored if `MonitorFromPoint(.., MONITOR_DEFAULTTONULL)` finds a monitor | restored (WM may override) | not available to clients |

`parley-platform::display::point_visible(Point) -> bool`: macOS checks the `NSScreen` frames, Windows uses `MonitorFromPoint`; Linux `true` (WM corrects). macOS is checked too because AppKit only pushes an off-screen window to the nearest edge (tried: x = 20000 opens at the bottom right), while the spec wants it centered.

### Background launch on Windows
Same shape as macOS: `remember_frontmost_app` records `GetForegroundWindow()` before each window opens (nothing if it is our own); `Effect::ReturnFocus` calls `SetForegroundWindow` on it (allowed: the process owns the foreground window at that moment). `parley-platform::focus` exposes the pair on every platform. Linux: no action (most WMs do not focus windows of background processes; Wayland compositors decide).

### Logging rule
Never log message text, prompts, attachment contents, API keys or `Authorization` headers; log ids, counts, sizes, durations, status codes. `parley_core::Redacted<T>` prints `<redacted>` in `Debug`/`Display` for values that must not appear. The `debug` line in `App::update` logs only the message's variant name, so payloads are safe without a wrapper.

### Footprint targets
`footprint-targets.md` changes to Parley's targets (`openspec/config.yaml`): RSS ~80 MB with the main window open, ~50 MB with no window, ~0% idle CPU. The tool's `close-window` request keeps the process running on every platform, so the no-window value stays measurable on Windows and Linux after add-dock-mode. Binary size is not measured: `xtask footprint` stops reporting it.

## Risks / Trade-offs

- [Off-screen window on Linux X11 after a monitor change] → WMs usually move it back; no client-side monitor list in iced 0.14; the spec leaves this case to the window manager.
- [X11 monitors with different scales] → winit places a new window with the scale of the monitor under the pointer, so the restored position can be off; not corrected (rare: most X11 sessions use one scale).
- [`SetForegroundWindow` refused by Windows focus rules] → only affects dev/test runs; manual check.
- [Users wanting start at login] → can be re-added as its own change; the removed code is in git history.
