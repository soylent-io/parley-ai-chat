# Proposal

## Why

Lurky, the template Parley started from, gained a Windows app icon and dependency updates after the last sync (802abd2).

## What Changes

From Lurky `802abd2..cdd657d`, renamed to Parley:

- `build.rs` embeds `packaging/icons/parley.ico` and version info in `parley.exe` (cross-builds need `llvm-rc`).
- Windows windows get the 32 px icon at creation, then big and small icons at the window's DPI once open and after a DPI change.
- `windows-sys` 0.101, minor dependency updates, `taiki-e/install-action` 2.91.4.

Not taken: tray icon changes (Parley has no tray). Already in Parley: the yanked `serde`/`owned_ttf_parser` updates and the acola host change.

## Capabilities

### New Capabilities

### Modified Capabilities
- `app-shell`: adds the Windows app icon.

## Impact

`crates/parley-app` (`build.rs`, `window_icon.rs`, `app.rs`, `tests/packaging.rs`), `crates/parley-platform/src/windows.rs`, `.github/workflows`, `Cargo.lock`.
