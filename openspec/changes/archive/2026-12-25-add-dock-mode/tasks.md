# Tasks

## 1. Close decision and setting

- [x] 1.1 Add `keep_in_dock` (default `true`) to `Settings`; verify unit tests for the default, a missing key and round-trip
- [x] 1.2 Add `on_close_requested(os, keep_in_dock)` and use it for `CloseRequested`; keep `CloseMainWindow` close-only; verify a table-driven test over all OS × setting combinations and `update` tests that close quits or keeps running accordingly and that `CloseMainWindow` never quits
- [x] 1.3 Add Cmd-W on macOS (`Shortcut::CloseWindow`); verify a pure shortcut test and an `update` test that it takes the same path as the close button
- [x] 1.4 Add the macOS-only toggle to the Settings view; verify `iced_test` tests that it is shown for macOS and absent for Windows/Linux, and that toggling saves

## 2. In-flight work and quit

- [x] 2.1 Add `InFlight` and `ShutdownHooks` to app state; verify `update` tests that window close leaves a registered dummy task and hook untouched and that a message for the task updates state with no window open
- [x] 2.2 Extend `quit()`: `abort_all`, `RunShutdownHooks`, `finish_quit` waits for core and hooks, timeout logs what was pending; verify `update` tests for both orders of `Stopped`/`ShutdownHooksDone`, the timeout, and the macOS `TerminateRequested` path replying only after both
- [ ] 2.3 Manual checks (PR checklist): macOS close → Dock icon stays, Dock click and Finder relaunch reopen with previous geometry, Cmd-Q with and without a window exits, setting off → close quits; Windows and Linux close and Alt-F4 quit; footprint tool still reports the no-window value on all three. Checked so far, macOS debug build with `PARLEY_BACKGROUND=1`: `close-window` keeps the process running, a second launch reopens the window, a quit request with and without a window exits with 0, closing with the setting off exits with 0 (triggered through a temporary patch, not a click), a hanging hook ends after 5 s with the warning

## 3. Docs

- [x] 3.1 Document close/quit behavior per OS and the setting in `README.md`; verify it matches the platform matrix in `openspec/references/architecture.md`
