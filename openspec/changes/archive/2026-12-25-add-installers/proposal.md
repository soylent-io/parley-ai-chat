# Proposal

## Why

Users install desktop apps through their platform's native installer, not by copying a binary. Building `.dmg`, `.msi`, `.deb` and `.rpm` from a tag-driven workflow de-risks signing and notarization before the first public release and gives add-auto-update something to update from.

## What Changes

Start from Lurky's installers and release workflow (`lurky-app-sample` `7c264e4`..`802abd2`: `scripts/package-{macos,windows,linux}.sh`, `scripts/push-ci-settings.sh` with signing ids as repository variables, `scripts/dist.sh`, `tests/packaging.rs`, `release.yml`, `packaging/`), renamed to Parley and without `LSUIElement` and tray icons; differences are in design.md.

- App identity: app id `io.soylent.parley`, full name "Parley - AI Chat", short name `parley`, one icon master rendered to every required size.
- Packaging metadata under `packaging/`: macOS `Info.plist`, WiX source, Linux `.desktop` file and AppStream metadata, deb/rpm metadata in `crates/parley-app/Cargo.toml`.
- Per-platform artifacts:
  - macOS: `.app` bundle in a `.dmg`, one per architecture (arm64, x86_64), signed and notarized when secrets are configured.
  - Windows: per-user `.msi` (x64), signed when secrets are configured.
  - Linux: `.deb` and `.rpm` (x86_64).
- `.github/workflows/release.yml` triggered by `v*` tags: builds all artifacts on native runners, writes `SHA256SUMS`, creates a draft GitHub Release.
- Signing secret names in `dot.env`; `scripts/push-ci-settings.sh` copies filled-in values to GitHub Actions secrets.

## Capabilities

### New Capabilities

- `installers`: how the app is packaged, installed, launched and uninstalled on each platform, its identity and signing behavior.

### Modified Capabilities

None.

## Impact

- New files: `packaging/**`, `.github/workflows/release.yml`, `scripts/package-macos.sh`, `scripts/render-icons`, `scripts/push-ci-settings.sh`, `docs/install.md`, `docs/release.md`; `dot.env` gains signing variable names.
- Build tools in CI: WiX 5 (.NET tool), `cargo-deb`, `cargo-generate-rpm`, Xcode command-line tools (`codesign`, `notarytool`, `hdiutil`).
- Repository secrets (optional): Apple Developer ID certificate + notarization credentials, Windows code-signing credentials.
- Reuses `.github/actions/linux-deps` from add-ci-pipeline; the `.app` bundle makes add-dock-mode's Dock behavior available to Finder launches.
