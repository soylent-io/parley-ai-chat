# Tasks

## 1. Remove sample-only parts

- [x] 1.1 Remove Start at login: `start_at_login` setting, checkbox, `parley-platform::autostart`, `reconcile_start_at_login`, `Options.manage_login_items`, `auto-launch` dependency, its About license line and the troubleshooting section; verify a settings test that a file with `start_at_login = true` loads with other keys intact, and `cargo tree` has no `auto-launch`
- [x] 1.2 Remove the sample form (title, empty area, inline settings, Quit button); verify the `update` tests for Quit/Ctrl-Q still pass

## 2. Main window and Settings view (parley-app)

- [x] 2.1 Build the layout (260 px sidebar with "No chats yet" and gear button, chat pane empty state), default size 1000×700, minimum 720×480; verify an `iced_test` test that finds the placeholder, the empty state and the gear button
- [x] 2.2 Add the open/closed state and the Settings view (theme picker, log folder path, About button opening the About window, Close button), opened by the gear button and Cmd-, / Ctrl-,, closed by Close and Esc; verify `update` tests for each open/close path, a pure shortcut test per OS, and an `iced_test` test that About sends `ShowWindow(WindowKind::About)`
- [x] 2.3 Verify the theme picker still saves through the core worker (existing tests moved to the Settings view)

## 3. Window geometry

- [x] 3.1 Add `WindowGeometry` to `Settings` and `restore_geometry`; verify unit tests for missing geometry, minimum-size clamp, invisible position → centered, valid position kept, round-trip in `settings.toml`
- [x] 3.2 Track `Resized`/`Moved` with a 1 s debounced save and save on close; verify `update` tests that a burst of events produces one `SaveWindow` and that close saves
- [x] 3.3 Add `parley-platform::display::point_visible` (macOS `NSScreen` frames, Windows `MonitorFromPoint`, Linux `true`); verify unit tests of the lookup and the Linux default, and that size and position restore on macOS
- [ ] 3.4 Manual check that size and position restore on Windows and X11 and size on Wayland

## 4. Background launch on Windows

- [x] 4.1 Implement `remember_frontmost_app`/`restore_frontmost_app` for Windows with `windows-sys`; verify the existing `background_launch_never_takes_focus` test on all platforms; update the `PARLEY_BACKGROUND` row in `docs/troubleshooting.md`
- [ ] 4.2 Manual check on Windows that the terminal keeps focus

## 5. Logging, footprint and docs

- [x] 5.1 Add `parley_core::Redacted<T>` and the logging rule to `docs/troubleshooting.md`; verify a unit test that `Debug`/`Display` print `<redacted>`
- [x] 5.2 Change `footprint-targets.md` and `docs/footprint.md` to ~80 MB window open / ~50 MB no window / ~0% CPU, make `xtask footprint` stop reporting binary size and drop the binary row/column from both files; verify `xtask` target-parsing tests with the new file and a footprint run on macOS recorded in `docs/footprint.md`
- [x] 5.3 Add a "Build from source" section to `README.md` (Rust via `rust-toolchain.toml`; Xcode command line tools on macOS; MSVC build tools on Windows; Linux packages for X11/Wayland/xkbcommon/fontconfig; `cargo run -p parley-app`, `cargo test --workspace`, `cargo xtask footprint`); verify the commands run as written on macOS
