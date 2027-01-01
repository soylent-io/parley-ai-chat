# Proposal

## Why

Parley can run for weeks in the Dock or tray without being relaunched, so users rarely notice new versions. Provider API changes must reach users quickly, and an update must never cut off a reply. Whoever installs a version without an updater has to install the next one by hand, so it comes before the final 26.12.0. An update is only as trustworthy as the release it comes from: a final release must not ship unsigned macOS builds unnoticed.

Ported from "Lurky - Sample App" (`e4659e1` signing checks, `a8e21e1` updates), adapted to Parley.

## What Changes

- Update check shortly after startup, every 24 hours while running, and on demand ("Check for Updates…" in Settings).
- A signed manifest `latest.json` published with each GitHub Release, listing per-platform artifact URLs, sizes and signatures.
- minisign verification of the manifest and the downloaded artifact; anything unverified is discarded.
- Per-platform install, after the user confirms:
  - macOS: download the `.dmg`, verify it, replace the `.app` bundle and relaunch.
  - Windows: download the `.msi`, verify it, quit and run `msiexec`, which starts the new version.
  - Linux (`.deb`/`.rpm`): offer the release page; the package manager owns installed files.
- A banner in the chat pane offers the update: Install and restart / Later / Skip this version / Release notes. The restart waits while a reply is on its way, a tool call runs or a file is being saved, and while a message is written but not sent.
- Settings: automatic checks on/off, skipped version.
- `release.yml` signs the artifacts and publishes `latest.json`. Without `packaging/update-signing.pub` (as now) builds offer no updates.
- Signing checks: a final tag fails without Apple credentials (`--require-signed`), `scripts/verify-macos.sh` checks each `.dmg` in the release workflow, a warning 60 days before the certificate expires, and the Developer ID intermediate certificate comes with the repository.

## Capabilities

### New Capabilities

- `auto-update`: discovering, verifying, offering and installing new application versions on each platform.

### Modified Capabilities

- `installers`: final releases must be signed on macOS and are verified; a release carries the update manifest; the `.msi` supports the updater.

(`app-settings` gains keys; its requirements are unchanged.)

## Impact

- New crate `parley-update`: manifest, verification, download, install kind and install steps. `parley-core`: `version`, settings keys, updates folder. `parley-app`: update state, banner, Settings section. `xtask`: `update-manifest`.
- `packaging/windows/main.wxs`: records the install folder, relaunch action.
- `.github/workflows/release.yml`: verification, signing of `latest.json`; new secrets `UPDATE_SIGNING_KEY`, `UPDATE_SIGNING_KEY_PASSWORD`.
- New files: `scripts/gen-update-key.sh`, `scripts/verify-macos.sh`, `scripts/lib/signing.sh`, `scripts/lib/macos-signing.sh`, `packaging/macos/DeveloperIDG2CA.cer`, `docs/updates.md`.
- Dependencies: `minisign-verify`, `rustix` (macOS), `windows-registry` (Windows) in the app; `minisign` in xtask and tests.
