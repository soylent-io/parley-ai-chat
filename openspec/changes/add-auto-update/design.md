# Design

## Context

Releases are draft GitHub Releases with per-platform artifacts and `SHA256SUMS` (add-installers). The Windows MSI installs per user, so it upgrades without admin rights; Linux packages are installed system-wide by the package manager. Streaming replies are tracked in the `InFlight` registry (add-dock-mode, used by add-chat-view). Single instance (add-app-foundation) forwards a second launch to the running process, which matters for relaunch. Motivation: see proposal.md.

## Goals / Non-Goals

**Goals:**
- Updates cannot be spoofed by a compromised download host or network: trust is anchored in a public key compiled into the app.
- Small: no helper executable, no OS notification dependency.

**Non-Goals:**
- Delta updates, update channels (beta), rollback.
- Installing deb/rpm updates (needs root; belongs to a future package-repository change).
- macOS app-menu item and Dock badge (the default winit menu is not customized; see Open Questions).

## Decisions

### Manifest on GitHub Releases
`https://github.com/soylent-io/parley-ai-chat/releases/latest/download/latest.json`, shape:
```json
{ "version": "1.3.0", "pub_date": "...", "notes_url": "https://github.com/soylent-io/parley-ai-chat/releases/tag/v1.3.0",
  "platforms": {
    "darwin-aarch64": { "url": "...dmg", "size": 123, "signature": "<minisign sig>" },
    "darwin-x86_64": { ... }, "windows-x86_64": { ... },
    "linux-x86_64-deb": { ... }, "linux-x86_64-rpm": { ... } } }
```
`latest.json` is signed (`latest.json.minisig`). `releases/latest` resolves only published releases, so publishing the draft is the release gate. Alternative: own update server — rejected, extra infrastructure.

### Own small updater with `minisign-verify`
`cargo-packager-updater` expects cargo-packager's formats and manifest; our artifacts come from other tools (add-installers) and the install steps are short, so an in-house module with `minisign-verify` (verification only) keeps control and size.

### Keys
Ed25519 key pair from `scripts/gen-update-key.sh` (minisign; secret key outside the repo, public key in `packaging/update-signing.pub`, embedded at build time via `build.rs`). Secret key and password are release secrets `UPDATE_SIGNING_KEY`, `UPDATE_SIGNING_KEY_PASSWORD` (names added to `dot.env`, pushed with `scripts/push-secrets.sh`). Rotation = a release containing the new public key, signed with the old key.

### Check schedule
30 s after start, then every 24 h (`iced::time::every` subscription driving a `Task::perform` check). Network errors are logged and retried at the next interval; a manual check shows the error. `semver` comparison; pre-releases ignored. The check runs with no window open (Dock mode); the result is shown when the window is next visible.

### Offer
An in-app banner at the top of the chat pane: "Parley 1.3.0 is available" with Install and restart / Later / Skip this version and a release-notes link. Alternative: OS notifications (`notify-rust`) — rejected, extra dependency and permission prompts on macOS for little gain in a windowed app.

### Install flow
1. Download to `<cache_dir>/updates/` via a temp file; verify size and minisign signature; delete on mismatch.
2. On "Install and restart": pure `install_gate(in_flight) -> {Now, WaitForReplies}`. While replies stream, the banner reads "Will restart when the reply finishes" and install starts when the registry empties; the user can cancel.
3. Platform step:

| OS | Step |
|---|---|
| macOS | Mount dmg (`hdiutil attach -nobrowse -readonly`), check the contained `.app`'s Team ID matches the running app when signed, copy next to the current bundle, swap with `rename`, detach. Spawn a detached `/bin/sh` that waits for this PID to exit, then `open`s the new bundle; quit. If the bundle location is not writable, open the dmg in Finder instead. |
| Windows | Spawn `msiexec /i <file> /passive /norestart` detached, then quit; `MajorUpgrade` replaces the old version and a post-install custom action relaunches the app. |
| Linux | Banner offers "Open release page" (`open` crate → `xdg-open`); nothing is downloaded. |

Relaunch waits for the old process to exit; otherwise single instance would forward the launch to the exiting process and the new one would exit.

### Install kind
Detected at startup by pure functions over injected facts: macOS executable inside `*.app/Contents/MacOS/` → bundle; Windows executable under `%LOCALAPPDATA%\Programs\Parley` → MSI; Linux `dpkg -S` / `rpm -qf` owns the binary → deb/rpm; otherwise dev build (no automatic checks; manual check says updates are unavailable).

### Release workflow extension
After `publish` collects artifacts (add-installers), a step signs each artifact with `minisign -S`, writes and signs `latest.json`, and uploads both to the draft release. `-unsigned` macOS/Windows artifacts are listed too: minisign protects integrity independently of OS code signing.

## Risks / Trade-offs

- [App in `/Applications` owned by root] → open the dmg for manual install; documented.
- [Gatekeeper quarantine on the swapped bundle] → downloaded by our HTTP client, so no `com.apple.quarantine`; signed + notarized builds pass Gatekeeper anyway.
- [Keychain access prompt after update on ad-hoc-signed builds] → expected for unsigned builds; documented in `docs/updates.md`.
- [Lost signing key] → users reinstall manually once; backup procedure in `docs/release.md`.
- [MSI relaunch fails] → user launches manually; nothing is lost (chats are in SQLite, settings saved).

## Open Questions

- Should "Check for Updates…" also appear in the macOS app menu? Needs a custom menu (`muda` or `objc2`), which no change adds yet.
