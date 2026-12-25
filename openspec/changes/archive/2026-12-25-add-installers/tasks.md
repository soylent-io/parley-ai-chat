# Tasks

## 1. Identity and assets

- [x] 1.1 Add icon master `packaging/icons/parley.svg` (placeholder unless supplied) and `scripts/render-icons` producing `.icns`, `.ico` and hicolor PNGs (16–512); verify generated files exist and open in an image viewer
- [x] 1.2 Set app id `io.soylent.parley`, full name "Parley - AI Chat", short name `parley` and version source (workspace version) in `crates/parley-app/Cargo.toml` metadata; verify `cargo metadata` shows them; unit-test that the window title uses the full name

## 2. macOS

- [ ] 2.1 Add `packaging/macos/Info.plist` template (no `LSUIElement`) and `scripts/package-macos.sh` assembling the `.app` and `.dmg` (`hdiutil`, Applications link); verify the dmg mounts, the app launches on arm64 and x86_64, and closing the window leaves it in the Dock
- [ ] 2.2 Add signing/notarization path (temp keychain, hardened runtime, `notarytool --wait`, staple) gated on secrets, ad-hoc signing otherwise; verify `spctl --assess` passes for a signed build and the unsigned build runs after right-click → Open
- [ ] 2.3 Document install, Gatekeeper bypass for unsigned builds and keychain re-entry after switching builds in `docs/install.md`; verify steps on a clean macOS user account

## 3. Windows

- [ ] 3.1 Add `packaging/windows/main.wxs` (WiX 5, per-user scope, stable UpgradeCode, MajorUpgrade, Start-menu shortcut); verify install, upgrade over an older build and uninstall in a Windows VM without admin rights
- [ ] 3.2 Add signing step (Azure Trusted Signing, PFX fallback) for exe and msi gated on secrets; verify `Get-AuthenticodeSignature` reports Valid for a signed build
- [ ] 3.3 Document Windows install and SmartScreen note in `docs/install.md`; verify on a clean VM

## 4. Linux

- [x] 4.1 Add `packaging/linux/io.soylent.parley.desktop` and AppStream metainfo; verify `desktop-file-validate` and `appstreamcli validate` pass
- [x] 4.2 Configure `[package.metadata.deb]` (assets, `$auto` depends) and build with `cargo-deb`; verify install/remove on Ubuntu LTS in a container and `lintian` has no errors
- [x] 4.3 Configure `[package.metadata.generate-rpm]` (assets, explicit requires) and build with `cargo-generate-rpm`; verify install/remove on current Fedora in a container
- [x] 4.4 Document Linux install commands in `docs/install.md`; verify they run as written

## 5. Secrets

- [x] 5.1 Add the signing variable names (`APPLE_*`, `AZURE_*`, `WINDOWS_CERTIFICATE_*`) to `dot.env` and `scripts/push-ci-settings.sh` (reads the main clone's `.env`, `gh secret set` for non-empty values, never prints values); verify `--dry-run` with a test `.env` lists only the names of non-empty variables and prints no values

## 6. Release workflow

- [ ] 6.1 Add `.github/workflows/release.yml` on `v*` tags with `verify-version` job; verify a mismatched test tag fails before building
- [ ] 6.2 Add the native-runner build matrix producing all artifacts named `parley_<version>_<os>_<arch>[-unsigned].<ext>`; verify a test tag on a fork produces five artifacts
- [ ] 6.3 Add `publish` job writing `SHA256SUMS` and creating a draft GitHub Release; verify `sha256sum -c SHA256SUMS` passes on the downloaded assets
- [ ] 6.4 Document the release procedure (bump version, tag, review draft, publish) and required secrets in `docs/release.md`; verify by a `v0.1.0` dry run on a fork

## Open verification

The files for every task above are in place. The unticked tasks still need:

- 2.1: launch on Apple Silicon. Done: both images mount, the x86_64 app runs from its image on an Intel Mac and stays in the Dock after its window closes, the arm64 bundle has the right architecture and a valid ad-hoc signature.
- 2.2, 3.2: signing credentials.
- 2.3: a clean macOS user account.
- 3.1, 3.3: Windows. `main.wxs` is only checked for well-formed XML; no `.msi` has been built yet.
- 6.1–6.4: a tag pushed to GitHub. Done: `actionlint`; `check-version-tag.sh` accepts the matching tag and rejects others.
