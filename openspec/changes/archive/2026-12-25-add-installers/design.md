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
| `.msi` | WiX 5 (`wix build`, .NET tool) on `packaging/windows/main.wxs` | Mature, per-user install, upgrade codes. No `cargo-wix`: the script calls `wix` directly. WiX 6+ requires the Open Source Maintenance Fee |
| `.deb` | `cargo-deb` | Reads metadata from Cargo.toml, computes shared-lib deps |
| `.rpm` | `cargo-generate-rpm` | Pure Rust, no rpmbuild needed on Ubuntu runners |

Alternatives:
- `cargo-packager` — one config for dmg/app/nsis/wix/deb/AppImage, but no `.rpm` output, so a second tool is needed anyway.
- `cargo-wix` — a wrapper that adds nothing over one `wix build` call.
- `cargo-bundle` — covers app/deb/rpm/msi but is less maintained and its msi support is experimental.

### Identity
App id `io.soylent.parley` (bundle id, desktop file id, MSI product name base). Full name "Parley - AI Chat" (`CFBundleDisplayName`, `.app` bundle name in Finder, MSI product name, Start-menu entry, `.desktop` `Name`, window title); short name `parley` (`CFBundleName`, macOS app menu, binary). Version from the workspace version. One icon master `packaging/icons/parley.svg` rendered to `.icns`, `.ico` and hicolor PNGs (16–512) by `scripts/render-icons` and committed. The identity lives in `[package.metadata.app]` of `crates/parley-app/Cargo.toml`; the scripts read it with `cargo metadata`, and `tests/packaging.rs` checks it against the code and the packaging files. Publisher "soylent.io", package maintainer address `noreply@soylent.io`, homepage the GitHub repository.

Releases are `X.Y.Z` or `X.Y.Z-rcN`. The bundle and the MSI carry `X.Y.Z` (numbers only), deb and rpm `X.Y.Z~rcN` (sorts before `X.Y.Z`).

### macOS bundle
`Info.plist`: `CFBundleIdentifier`, names, version, `LSMinimumSystemVersion` 12.0, `NSHighResolutionCapable`, `LSApplicationCategoryType = public.app-category.productivity`. No `LSUIElement`: the app keeps a Dock icon (add-dock-mode). The scripts build with the plist's minimum macOS as `MACOSX_DEPLOYMENT_TARGET` (cargo-zigbuild alone targets a newer one), and `package-macos.sh` rejects a binary with another minimum or architecture. No sandbox (file dialogs and keychain work without entitlements under the hardened runtime).

### macOS signing and notarization
When `APPLE_CERTIFICATE_P12`, `APPLE_TEAM_ID`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER` and `APPLE_API_KEY_P8` are set (`APPLE_CERTIFICATE_PASSWORD` may be empty): import into a temporary keychain, `codesign --options runtime --timestamp` the bundle, notarize (`xcrun notarytool submit --wait`) and staple it, then build, sign, notarize and staple the dmg. The build itself runs without the credentials in its environment (Windows too). Without secrets: ad-hoc sign (`codesign -s -`) so Apple Silicon runs it, and suffix the artifact `-unsigned`.

Keychain items written by an ad-hoc-signed build are bound to that signature, so API keys may need re-entry after switching to a signed build; noted in `docs/install.md`.

### Windows signing
`signtool` in `scripts/package-windows.sh`, so local builds sign too: with the Azure Artifact Signing (formerly Trusted Signing) dlib when the `AZURE_*` variables are set, otherwise with a certificate from `WINDOWS_CERTIFICATE_PFX` and `WINDOWS_CERTIFICATE_PASSWORD`. Sign the `.exe` before WiX packs it, then the `.msi`. Without secrets: unsigned, suffixed `-unsigned` (SmartScreen will warn).

### MSI details
Per-user install (`%LOCALAPPDATA%\Programs\Parley`) so no admin rights are needed and add-auto-update can upgrade silently; stable `UpgradeCode`, `MajorUpgrade` so a newer MSI replaces the old one. Start-menu shortcut; no desktop shortcut. Release candidates share the MSI version of the final release, so same-version upgrades are allowed. Uninstall leaves settings, chats and keychain entries in place.

### Linux packages
Binary at `/usr/bin/parley`, desktop entry `/usr/share/applications/io.soylent.parley.desktop` (`StartupWMClass` matching the window's app id), icons under `/usr/share/icons/hicolor/<size>/apps/`, AppStream metainfo at `/usr/share/metainfo/`. Runtime deps resolved by `cargo-deb` (`$auto`) and cargo-generate-rpm's auto-req for linked libraries. Libraries loaded with dlopen by winit (xkbcommon, wayland-client, X11, X11-xcb, Xcursor, Xi) are invisible to both and listed by hand. No `fontconfig` or `dbus-libs`: the app uses neither library. Secret Service is a runtime service, not a package dependency (architecture: error shown when missing). Linux packages are not signed in this change.

### Release workflow
`release.yml` on `push: tags: ['v*']`:
1. `verify-version`: tag matches the `parley-app` version.
2. Build matrix on native runners (`macos-latest` for arm64 and, cross-compiled, x86_64; `windows-latest`; `ubuntu-22.04` for the oldest supported glibc) reusing `.github/actions/linux-deps`.
3. Each job uploads its artifact.
4. `publish`: downloads all artifacts, writes `SHA256SUMS`, creates a **draft** GitHub Release with generated notes; a maintainer publishes it. Tags `v*-rcN` give a pre-release.

Everything beyond uploading happens in the packaging scripts, which also run locally. `scripts/dist.sh` cross-builds the Windows and macOS binaries on the Linux build host.

Artifact names: `parley_<version>_<os>_<arch>[-unsigned].<ext>`.

### Secrets handling
`dot.env` lists the signing variable names (empty). `scripts/push-ci-settings.sh` reads the main clone's `.env` and sets non-empty signing values with `gh`, never echoing them: certificates and keys as Actions secrets, identifiers (`APPLE_TEAM_ID`, `AZURE_TENANT_ID`, …) as repository variables. It never deletes settings and leaves provider API keys alone (docs/ci.md). The same variables enable signing in local release builds.

## Risks / Trade-offs

- [Notarization delays or rejection] → `--wait` with 30 min timeout; release stays draft on failure.
- [Unsigned builds trigger Gatekeeper/SmartScreen warnings] → documented in `docs/install.md` with bypass steps; signing is the fix.
- [Intel macOS runner retirement] → x86_64 is cross-compiled on the arm64 runner (packaging needs no execution).
- [rpm dependency names differ across Fedora/openSUSE] → target Fedora names; openSUSE best effort.

## Open Questions

- Who owns the Apple Developer ID and the Windows signing identity? Deferrable: unsigned builds work meanwhile and the workflow signs as soon as secrets exist.
- Icon design: `packaging/icons/parley.svg` is a placeholder until the maintainer supplies one.
- `parley.exe` embeds no icon or version info yet (Lurky added that after the range this change starts from, together with window icons). The Start-menu entry and Installed apps show the icon; taskbar and Explorer show a generic one. Candidate for a later change.
