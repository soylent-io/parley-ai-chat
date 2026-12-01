# Proposal

## Why

In Dock mode the app can run for weeks without being relaunched, so users rarely notice new versions. Provider API changes (new models, protocol tweaks) must reach users quickly, and an update must never cut off a reply that is still streaming.

## What Changes

- Update check shortly after startup, every 24 hours while running, and on demand ("Check for Updates…" in Settings).
- A signed manifest `latest.json` published with each GitHub Release, listing per-platform artifact URLs, sizes and signatures.
- Signature verification (Ed25519 / minisign) of the manifest and the downloaded artifact; anything unverified is discarded.
- Per-platform install:
  - macOS: download the `.dmg`, verify it, replace the `.app` bundle and relaunch.
  - Windows: download the `.msi`, verify it, run `msiexec` and quit.
  - Linux (`.deb`/`.rpm`): show the new version and open the release page; the package manager owns installed files.
- An in-app banner offers the update: Install and restart / Later / Skip this version. Installing waits until no reply is streaming.
- Settings: automatic checks on/off, skipped version.
- `release.yml` extension that signs artifacts and generates and signs `latest.json`.

## Capabilities

### New Capabilities

- `auto-update`: discovering, verifying, offering and installing new application versions on each platform.

### Modified Capabilities

None. (`app-settings` gains keys; its storage, default and recovery requirements are unchanged.)

## Impact

- `parley-app`: updater module, Settings section, update banner.
- `.github/workflows/release.yml` (add-installers): signing step for artifacts and `latest.json`; new secrets `UPDATE_SIGNING_KEY`, `UPDATE_SIGNING_KEY_PASSWORD`.
- New files: `scripts/gen-update-key.sh`, `packaging/update-signing.pub`, `docs/updates.md`.
- Dependencies: `minisign-verify`, `semver`, `reqwest` (already present via add-provider-framework, otherwise added here), `open`.
- Depends on add-installers (artifacts, release workflow).
