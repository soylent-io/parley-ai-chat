# Tasks

## 1. Signing keys and manifest

- [ ] 1.1 Add `scripts/gen-update-key.sh` (secret key outside the repo, public key to `packaging/update-signing.pub`), add `UPDATE_SIGNING_KEY`/`UPDATE_SIGNING_KEY_PASSWORD` names to `dot.env`, embed the public key in `parley-app` via `build.rs`; verify the build fails with a clear error when the public key file is missing; unit-test that the embedded key verifies a fixture signature
- [ ] 1.2 Extend `release.yml` to sign each artifact with minisign and generate + sign `latest.json`, uploading both to the draft release; verify on a fork tag that `minisign -V` succeeds for every artifact and the manifest
- [ ] 1.3 Document key storage, backup and rotation in `docs/release.md`; verify the rotation steps against a test key pair

## 2. Check logic (parley-app updater module)

- [ ] 2.1 Implement manifest fetch, signature verification and semver comparison (pre-releases ignored); verify wiremock tests for newer/equal/older version, bad manifest signature and HTTP error
- [ ] 2.2 Implement schedule (30 s after start, then 24 h) and settings `auto_update_check` (default on) and `skipped_version`; verify unit tests with paused tokio time for schedule, disabled checks, skip behavior and manual override
- [ ] 2.3 Implement install-kind detection (macOS bundle, Windows MSI, Linux deb/rpm, dev build) over injected facts; verify table-driven unit tests with fake paths and package-query results

## 3. Download and verification

- [ ] 3.1 Implement download to `<cache_dir>/updates/` with temp file, size check and signature verification, deleting on failure; verify wiremock tests for good file, truncated file and wrong signature

## 4. User interaction

- [ ] 4.1 Add the update banner (Install and restart / Later / Skip this version / release notes) and "Check for Updates…" plus the automatic-check toggle in Settings; verify `iced_test` tests for banner states, manual "up to date" and error results, and that the toggle persists
- [ ] 4.2 Implement `install_gate(in_flight)` and deferred install while replies stream; verify `update` tests: empty registry installs now, non-empty shows the waiting state and installs when the last entry finishes, cancel stops it

## 5. Platform install

- [ ] 5.1 macOS: mount, Team ID check, bundle swap, wait-for-exit relaunch, dmg fallback when not writable; unit-test the install plan (paths, swap order, relaunch command with PID, fallback) as a pure function over a fake filesystem; verify manually updating a `v0.1.0` to a `v0.1.1` test release in `~/Applications` and `/Applications` as non-admin
- [ ] 5.2 Windows: launch `msiexec /i ... /passive /norestart` detached and quit; add the MSI relaunch action in `packaging/windows/main.wxs`; unit-test the command line and quit-after-launch sequence with a fake process launcher; verify manually between two test releases in a VM without admin rights
- [ ] 5.3 Linux: banner with "Open release page"; unit-test that deb/rpm installs yield the release-page action and never download; verify manually on Ubuntu (deb) and Fedora (rpm)
- [ ] 5.4 Verify end to end on macOS and Windows that chats, settings and window geometry are unchanged after an update and that the app reopens its window; unit-test that the relaunch plan always waits for the old PID

## 6. Docs

- [ ] 6.1 Document update behavior per OS, the setting, the Linux manual path and unsigned-build keychain prompts in `docs/updates.md`; verify the documented steps match the app
