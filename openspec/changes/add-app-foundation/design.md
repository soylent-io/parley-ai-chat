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
`row![sidebar, rule::vertical, chat_pane]`. Sidebar: 260 logical px, "No chats yet" and a gear button (Settings) at the bottom. Chat pane: `Pane::Empty` (placeholder text) or `Pane::Settings`; add-session-sidebar and add-chat-view replace the placeholders. `Pane` lives in app state, not in the window, so a reopened window shows the same pane.

### Settings view
Sections: Appearance (theme picker), Diagnostics (log folder path; an "Open" button comes with change 8's opener), About (a button opening the About window, `WindowKind::About`). A Close button and Esc return to the previous pane. Cmd-, (macOS) / Ctrl-, (Windows, Linux) via the keyboard subscription. Each later change adds one section function; no registry.

### Remove Start at login
Removed rather than kept off: a chat client has nothing to do at login (MCP servers start on first use, nothing runs on a schedule), on Windows/Linux a login start would just open a window, and it drops the `auto-launch` dependency, the reconcile-at-startup path and the `manage_login_items` option. Parley never shipped, so no OS registration needs cleanup; a leftover `start_at_login` key is ignored as unknown. The sample Quit button goes too; Quit stays in the macOS app menu and on Ctrl-Q (Windows, Linux).

### Window geometry
`Settings.window: Option<WindowGeometry { width, height, x: Option<f32>, y: Option<f32> }>` (logical px). `update` tracks `window::Event::Resized`/`Moved` in memory and sends `SaveSettings` 1 s after the last event (one pending `Task` replaced per event) and on close. Pure `restore_geometry(saved, is_visible: impl Fn(Point) -> bool) -> (Size, Position)`: clamps to the minimum size, uses `Position::Centered` when no position is saved or the title-bar point is not visible.

| | macOS | Windows | Linux X11 | Linux Wayland |
|---|---|---|---|---|
| Size | restored | restored | restored | restored |
| Position | restored; AppKit keeps the title bar on a screen | restored if `MonitorFromPoint(.., MONITOR_DEFAULTTONULL)` finds a monitor | restored (WM may override) | not available to clients |

`parley-platform::display::point_visible(Point) -> bool`: Windows uses `MonitorFromPoint`; elsewhere `true` (OS/WM corrects).

### Background launch on Windows
Same shape as macOS: `remember_frontmost_app` records `GetForegroundWindow()` before `iced::daemon` runs; `Effect::ReturnFocus` calls `SetForegroundWindow` on it (allowed: the process owns the foreground window at that moment). Linux: no action (most WMs do not focus windows of background processes; Wayland compositors decide).

### Logging rule
Never log message text, prompts, attachment contents, API keys or `Authorization` headers; log ids, counts, sizes, durations, status codes. `parley_core::Redacted<T>` prints `<redacted>` in `Debug`/`Display` for values that must not appear.

### Footprint targets
`footprint-targets.md` changes to Parley's targets (`openspec/config.yaml`): RSS ~80 MB with the main window open, ~50 MB with no window, ~0% idle CPU. The tool's `close-window` request keeps the process running on every platform, so the no-window value stays measurable on Windows and Linux after add-dock-mode. Binary size is not measured: `xtask footprint` stops reporting it.

## Risks / Trade-offs

- [Off-screen window on Linux X11 after a monitor change] → WMs usually move it back; no client-side monitor list in iced 0.14.
- [`SetForegroundWindow` refused by Windows focus rules] → only affects dev/test runs; manual check.
- [Users wanting start at login] → can be re-added as its own change; the removed code is in git history.
