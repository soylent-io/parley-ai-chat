# Tasks

## 1. macOS signing checks

- [x] 1.1 `scripts/lib/signing.sh` and `scripts/lib/macos-signing.sh`; `package-macos.sh --require-signed`, intermediate certificate, expiry warning, keeping `without_env` and the minimum macOS check; tests of the helpers with recorded tool output
- [x] 1.2 `scripts/verify-macos.sh`, used in `release.yml` for every `.dmg`; verify it on a local unsigned `.dmg`
- [x] 1.3 One-time Apple setup, certificate replacement and the release gate in `docs/release.md`; signature check in `docs/install.md`

## 2. Signing key and manifest

- [x] 2.1 Embed `packaging/update-signing.pub` through `build.rs`: without the file updates are unavailable, an unreadable file fails the build; fixture signatures verify
- [x] 2.2 `cargo xtask update-manifest`: find the installers, sign, write and check `latest.json`; unit tests with throwaway keys
- [x] 2.3 `release.yml`: fail early when the key file is there but the secret is not, sign in `publish`, upload the manifest
- [x] 2.4 `scripts/gen-update-key.sh`; key storage, backup and rotation in `docs/release.md`

## 3. Check and download

- [x] 3.1 `parley_core::version`; manifest, signature verification, fetch and download in `parley-update`; unit tests with wiremock
- [x] 3.2 Schedule and the settings `auto_update_check` and `skipped_version`; unit tests with paused time
- [x] 3.3 Install kind (macOS bundle, Windows MSI, Linux deb/rpm, development build); unit tests with fakes

## 4. User interaction

- [x] 4.1 Banner in the chat pane and "Updates" section in Settings with the check, its results and the toggle; `update()` and `iced_test` tests for every state
- [x] 4.2 Hold the restart back during replies, tool calls, saves and for unsent text, before and after the install; `update()` tests for each

## 5. Platform install

- [x] 5.1 macOS: mount, copy, check the signature and Team ID, exchange bundles, relaunch, open the dmg when not replaceable; unit tests with a fake host
- [x] 5.2 Windows: start `msiexec` as the last step of quitting; `InstallDir` and the relaunch action in `main.wxs`; unit tests
- [x] 5.3 Linux: offer the release page, never download; unit tests

## 6. Docs

- [x] 6.1 `docs/updates.md`, linked from README; install, release, troubleshooting and architecture docs updated

## 7. Maintainer

Open: these need the real key, Apple credentials, or Windows and Linux desktops.

- [ ] 7.1 Generate the key pair, upload the secrets and commit `packaging/update-signing.pub`
- [ ] 7.2 On a pre-release tag: `verify-macos.sh` passes for signed builds, and the draft has a manifest that verifies for every installer
- [ ] 7.3 macOS, between two test releases: `/Applications` and `~/Applications`, and as a non-admin user (dmg opens); chats, settings and window geometry unchanged
- [ ] 7.4 Windows, without admin rights: the new version replaces the old one and starts; a cancelled or failed upgrade leaves the old version installed and starts it again
- [ ] 7.5 Linux: Ubuntu (deb) and Fedora (rpm) offer the release page
