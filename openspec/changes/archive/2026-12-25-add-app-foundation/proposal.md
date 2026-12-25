# Proposal

## Why

The foundation (workspace, `iced::daemon`, settings, logging, theme, single instance, footprint tool, core worker) was imported from the "Lurky - Sample App" template (archived as `add-lurky-foundation`). Its main window is a sample form; Parley needs the chat layout that later changes fill, a Settings view they extend, window geometry that survives restarts, and Parley's own footprint targets and logging rule.

## What Changes

- Main window: fixed-width left sidebar (placeholder, Settings button) and a chat pane (empty state); replaces Lurky's sample form. Default size 1000×700, minimum 720×480.
- Settings view in the chat pane, opened from the sidebar and with Cmd-, / Ctrl-,: theme picker, log folder path, an About button opening the About window (from the Lurky sync), replacing the sample form's About and Quit buttons. Later changes add sections.
- Main window size and position persist across restarts; positions off every monitor are dropped.
- `PARLEY_BACKGROUND=1` also works on Windows (today macOS only).
- **BREAKING** Remove "Start at login" (setting, UI, `auto-launch`, OS registration code) and the sample Quit button.
- Footprint targets changed to Parley's (`openspec/config.yaml`); logging rule extended to message content, prompts and attachments, with a `Redacted<T>` wrapper.
- README: prerequisites and build/run instructions per OS.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `app-shell`: main window layout, window geometry persistence, background launch, log content rule, footprint targets.
- `app-settings`: Settings view, no secrets in the settings file, Start at login removed.

## Impact

- `parley-app`: `ui/` (sidebar, chat pane, settings view), `app.rs` (view routing, geometry tracking, shortcuts), autostart wiring removed.
- `parley-core`: `Settings` gains `window` geometry, loses `start_at_login`; `Redacted<T>`.
- `parley-platform`: `autostart.rs` removed; Windows focus restore (`windows-sys`); monitor check on macOS and Windows.
- Dependencies: `auto-launch` removed; `windows-sys` added (Windows only).
- `footprint-targets.md`, `docs/footprint.md`, `docs/troubleshooting.md`, `README.md`.
- No new crates: `parley-providers` and `parley-mcp` are created by changes 5 and 18.
