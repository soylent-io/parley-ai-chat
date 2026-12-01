# Design

## Context

From the imported foundation (`app.rs`, `parley-platform::macos`): `iced::daemon`; `CloseRequested` always closes the window and keeps running; `Activate` (second launch) and `Reopen` (Dock click via `applicationShouldHandleReopen:hasVisibleWindows:` added to winit's delegate class) open or focus the main window; `applicationShouldTerminate:` answers `NSTerminateLater` and sends `TerminateRequested`, which runs the normal quit (core worker drains settings writes, 5 s `QUIT_TIMEOUT`) and then `replyToApplicationShouldTerminate`; Ctrl-Q quits on Windows/Linux; the single-instance `close-window` request closes the window for `cargo xtask footprint`. Motivation: see proposal.md.

## Goals / Non-Goals

**Goals:**
- Per-platform close behavior decided by one pure function.
- One quit path that stops everything the app started, whichever way quit was triggered.

**Non-Goals:**
- Tray/menu-bar icon, hiding the Dock icon, keeping Windows/Linux apps alive without a window.
- Quit confirmation while a reply streams.
- A `NSApplicationWillTerminateNotification` observer: `applicationShouldTerminate:` already routes Cmd-Q, app/Dock menu Quit and logout through `update`.

## Decisions

### Close decision
`on_close_requested(os, keep_in_dock) -> CloseAction`:

| OS | `keep_in_dock` | Action |
|---|---|---|
| macOS | on (default) | `CloseWindow`: save geometry, `window::close`, keep running |
| macOS | off | `Quit` |
| Windows, Linux | ignored | `Quit` |

`Message::CloseRequested` and Cmd-W use it. `Message::CloseMainWindow` (the socket's `close-window`, dev/test only) keeps closing without quitting, so the footprint tool still measures the no-window state on every platform. Ctrl-W is not bound on Windows/Linux (it would quit).

Cmd-W: winit's default menu has no Window menu, so the macOS keyboard subscription maps Cmd-W (pure `is_close_shortcut`) to `CloseRequested(main id)`.

### Quit paths

| OS | Triggers | Path |
|---|---|---|
| macOS | Cmd-Q, app menu, Dock menu, logout | `TerminateRequested` → `quit()` → `ReplyTerminate` |
| macOS | close with setting off | `quit()` → `Exit` |
| Windows, Linux | close button, Alt-F4, Ctrl-Q | `quit()` → `Exit` |

### In-flight work and shutdown hooks
`InFlight` in app state (not in the window): `HashMap<WorkId, task::Handle>` for streams (`Task::abortable`), with `insert`/`remove`/`abort_all`. `ShutdownHooks`: `Vec<Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>>` registered at startup by services (change 18: stop MCP servers). Closing the window touches neither; messages for work without a window update the view model, which renders on reopen.

`quit()` additionally calls `abort_all()` and emits `Effect::RunShutdownHooks`, performed as `join_all` → `Message::ShutdownHooksDone`. `finish_quit` waits for both `worker::Event::Stopped` and `ShutdownHooksDone`; `QUIT_TIMEOUT` (5 s) still ends the wait and logs which part did not finish. Aborted replies are persisted by change 8's periodic save; the next start marks them `Stopped`.

### Setting
`keep_in_dock: bool` in `Settings`, default `true` (manual `Default` impl, used by the struct-level `#[serde(default)]`). The Settings view shows the toggle only when its `os` argument is macOS, so `iced_test` covers both variants. Takes effect at the next close.

## Risks / Trade-offs

- [A winit upgrade implements `applicationShouldTerminate:` itself, so `class_addMethod` fails and Cmd-Q terminates without our quit path] → the hook already logs a warning; the iced-upgrade checklist includes the manual Cmd-Q and Dock checks; change 18 also kills servers via process groups/job objects on crash.
- [A shutdown hook hangs] → bounded by `QUIT_TIMEOUT`.
- [Users on Windows/Linux lose a streaming reply by closing the window] → expected platform behavior; partial text is persisted by change 8.
