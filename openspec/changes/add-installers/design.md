# Design

## Context

CI exists (add-ci-pipeline), the app builds on all targets (add-app-foundation) and Dock mode is in place (add-dock-mode). Platforms and settings/data locations: `openspec/references/architecture.md`. The repository has no icon yet. Motivation: see proposal.md.

## Goals / Non-Goals

**Goals:**
- Reproducible installers from a tag, with checksums.
- Signing is optional: missing secrets produce unsigned, clearly labeled artifacts instead of failing.

**Non-Goals:**
- Universal macOS binary (two per-arch dmgs are smaller each).
- Windows ARM64, Linux ARM64, AppImage, Flatpak, Snap, Homebrew/winget/package repositories — candidates for later changes.
- Update manifest (add-auto-update).

## Decisions

### Tooling: one dedicated tool per format
| Format | Tool | Why |
|---|---|---|
| `.app` | `scripts/package-macos.sh` assembling the bundle from `Info.plist` template + binary + `.icns` | Bundle is tiny; full control of plist keys |
| `.dmg` | `hdiutil create -format UDZO` (with `/Applications` symlink) | Built into macOS, no extra dependency |
| `.msi` | `cargo-wix` with WiX v4 | Mature, per-user install, upgrade codes |
| `.deb` | `cargo-deb` | Reads metadata from Cargo.toml, computes shared-lib deps |
| `.rpm` | `cargo-generate-rpm` | Pure Rust, no rpmbuild needed on Ubuntu runners |

Alternatives:
- `cargo-packager` — one config for dmg/app/nsis/wix/deb/AppImage, but no `.rpm` output, so a second tool is needed anyway.
- `cargo-bundle` — covers app/deb/rpm/msi but is less maintained and its msi support is experimental.

### Identity
App id `io.soylent.parley` (bundle id, desktop file id, MSI product name base). Full name "Parley - AI Chat" (`CFBundleDisplayName`, `.app` bundle name in Finder, MSI product name, Start-menu entry, `.desktop` `Name`, window title); short name `parley` (`CFBundleName`, macOS app menu, binary). Version from the workspace version. One icon master `packaging/icons/parley.svg` rendered to `.icns`, `.ico` and hicolor PNGs (16–512) by `scripts/render-icons`.

### macOS bundle
`Info.plist`: `CFBundleIdentifier`, names, version, `LSMinimumSystemVersion`, `NSHighResolutionCapable`, `LSApplicationCategoryType = public.productivity`. No `LSUIElement`: the app keeps a Dock icon (add-dock-mode). No sandbox (file dialogs and keychain work without entitlements under the hardened runtime).

### macOS signing and notarization
When `APPLE_CERTIFICATE_P12`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_TEAM_ID`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER` and `APPLE_API_KEY_P8` are set: import into a temporary keychain, `codesign --options runtime --timestamp` the binary and bundle, build and sign the dmg, `xcrun notarytool submit --wait`, `xcrun stapler staple`. Without secrets: ad-hoc sign (`codesign -s -`) so Apple Silicon runs it, and suffix the artifact `-unsigned`.

Keychain items written by an ad-hoc-signed build are bound to that signature, so API keys may need re-entry after switching to a signed build; noted in `docs/install.md`.

### Windows signing
Azure Trusted Signing (`azure/trusted-signing-action`) when `AZURE_*` secrets are set; fallback `signtool` with a PFX secret (`WINDOWS_CERTIFICATE_PFX`, `WINDOWS_CERTIFICATE_PASSWORD`). Sign the `.exe` before WiX packs it, then the `.msi`. Without secrets: unsigned, suffixed `-unsigned` (SmartScreen will warn).

### MSI details
Per-user install (`%LOCALAPPDATA%\Programs\Parley`) so no admin rights are needed and add-auto-update can upgrade silently; stable `UpgradeCode`, `MajorUpgrade` so a newer MSI replaces the old one. Start-menu shortcut; no desktop shortcut. Uninstall leaves settings, chats and keychain entries in place.

### Linux packages
Binary at `/usr/bin/parley`, desktop entry `/usr/share/applications/io.soylent.parley.desktop` (`StartupWMClass` matching the window's app id), icons under `/usr/share/icons/hicolor/<size>/apps/`, AppStream metainfo at `/usr/share/metainfo/`. Runtime deps resolved by `cargo-deb` (`$auto`) and declared for rpm (`fontconfig`, `libxkbcommon`, `dbus-libs`). Secret Service is a runtime service, not a package dependency (architecture: error shown when missing). Linux packages are not signed in this change.

### Release workflow
`release.yml` on `push: tags: ['v*']`:
1. `verify-version`: tag matches the `parley-app` version.
2. Build matrix on native runners (`macos-latest` arm64, `macos-15-intel` x86_64, `windows-latest`, `ubuntu-latest`) reusing `.github/actions/linux-deps`.
3. Each job reports its artifact size against the ~25 MB target (`::warning` when larger) and uploads it.
4. `publish`: downloads all artifacts, writes `SHA256SUMS`, creates a **draft** GitHub Release with generated notes; a maintainer publishes it.

Artifact names: `parley_<version>_<os>_<arch>[-unsigned].<ext>`.

### Secrets handling
`dot.env` lists the signing variable names (empty). `scripts/push-secrets.sh` reads the main clone's `.env` and sets non-empty values as GitHub Actions secrets with `gh secret set`, never echoing values. The same variables enable signing in local release builds.

## Risks / Trade-offs

- [Notarization delays or rejection] → `--wait` with 30 min timeout; release stays draft on failure.
- [Unsigned builds trigger Gatekeeper/SmartScreen warnings] → documented in `docs/install.md` with bypass steps; signing is the fix.
- [Intel macOS runner retirement] → cross-compile x86_64 on the arm64 runner (packaging needs no execution).
- [rpm dependency names differ across Fedora/openSUSE] → target Fedora names; openSUSE best effort.

## Open Questions

- Who owns the Apple Developer ID and the Windows signing identity? Deferrable: unsigned builds work meanwhile and the workflow signs as soon as secrets exist.
- Icon design: task 1.1 needs `packaging/icons/parley.svg`; a placeholder is used until the maintainer supplies one.
