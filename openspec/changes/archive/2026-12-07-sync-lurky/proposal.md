# Proposal

## Why

The Lurky template gained fixes, CI and test tooling after Parley imported it (Lurky e950369). Parley takes the parts it uses, so later changes start from the same base.

## What Changes

From Lurky `e950369..802abd2`, renamed to Parley:

- About opens its own small window (`WindowKind`: main, About) instead of an overlay; the main window keeps its About and Quit buttons.
- A newly opened window takes focus (macOS does not activate the app for it); background launches still hand focus back.
- Linux windows carry the desktop entry id `io.soylent.parley` as Wayland app id / X11 class.
- Windows single instance: pipe named per user SID, access limited to the user and SYSTEM, a pipe of another user refused; a failed check is logged to the log file.
- `parley_core::test_env` (feature `test-support`) and `require_env!` for `.env` keys in contract tests.
- CI: `.github/workflows/ci.yml` (lint with fmt, cargo-deny and clippy; nextest on macOS arm64 and x86_64 under Rosetta, Windows, Linux; release build), `.github/actions/linux-deps`, Dependabot, `deny.toml`, `.config/nextest.toml`, `docs/ci.md`.
- Static C runtime on Windows; `pin-project-lite` 0.2.19 (0.2.18 yanked).
- Footprint is measured only on demand, never in CI or release builds.

Not taken: tray icon and menu-bar-only mode, idle detection (Parley has neither), installers and release tooling (add-installers adapts them).

## Capabilities

### New Capabilities

### Modified Capabilities
- `app-shell`: About window; footprint measured on demand only.

## Impact

`crates/parley-app` (`app.rs`, `lib.rs`, `ui/`), `crates/parley-core` (`test_env`), `crates/parley-platform` (`single_instance`, `windows`), `.github/`, `deny.toml`, `.config/nextest.toml`, `.cargo/config.toml`, `docs/ci.md`, `docs/troubleshooting.md`, README.
