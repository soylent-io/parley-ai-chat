# Tasks

## 1. Platform layer

- [x] 1.1 Port Lurky's `tray` module to `parley-platform` (menu model, `Tray` trait, `Recorder`, `tray-icon` and `ksni` adapters), without status title and badge; verify its unit tests, clippy for all three targets and `cargo deny check`
- [x] 1.2 Add tray icons (`packaging/icons/tray/`: macOS template, colour for Windows and Linux) and `scripts/render-tray-icons`; verify a unit test that every icon decodes at its size

## 2. Menu and lifecycle

- [x] 2.1 Add `src/tray.rs` with the four-item menu and id → action mapping; verify unit tests for order, labels and the round trip of every id
- [x] 2.2 Create the tray after boot and handle menu picks and clicks, each with the main window open and closed, and with the chats-failed window; verify `update()` tests with `Recorder` and with a factory that fails
- [ ] 2.3 Remove the icon on every quit path before the process exits; verify an `update()` test; manually verify on Windows that no dead icon stays. Done except the check on Windows

## 3. Closing the window

- [x] 3.1 Extend `on_close_requested` with `has_tray` and rename `keep_in_dock` to `keep_running`; verify table-driven tests over OS, setting and tray, and that a streaming reply continues after closing on every OS
- [x] 3.2 Show the toggle per platform and tray state, and the Linux no-tray hint, in the Settings view; verify `iced_test` tests for each case

## 4. Docs and manual checks

- [x] 4.1 Write `docs/tray.md` (menu, clicks, Linux desktops), update the README closing table, `docs/troubleshooting.md` and the platform matrix in `openspec/references/architecture.md`; verify they match the tables in design.md
- [ ] 4.2 Manually check icon, menu, clicks and reopening on macOS (light and dark menu bar), Windows 11, KDE and GNOME with and without the extension; check that memory and idle CPU with no window stay near the targets (`cargo xtask footprint`). Checked so far, macOS debug build with `PARLEY_BACKGROUND=1`: the app starts without a tray warning, keeps running after `close-window`, and a second launch reopens the window; footprint measured on macOS (docs/footprint.md)
