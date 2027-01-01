# Design

## Context

Releases are draft GitHub Releases with per-platform artifacts and `SHA256SUMS` (add-installers), named `parley_<version>_{macos_arm64,macos_x86_64}.dmg`, `…_windows_x86_64.msi`, `…_linux_x86_64.{deb,rpm}`, with `-unsigned` before the extension where signing credentials were missing. Versions are `X.Y.Z` or `X.Y.Z-rcN`. Signed macOS builds have a notarized and stapled `.app` and `.dmg` already. The MSI installs per user, so it upgrades without admin rights; Linux packages belong to the package manager. Turns (reply and tool calls) live in `Chat`, independent of windows.

Ported from Lurky, where real signed Mac builds and a real macOS update were tested with the same design. Differences from it are marked "Parley".

## Goals / Non-Goals

**Goals:**
- Updates cannot be spoofed by a compromised download host or network: trust is anchored in a public key compiled into the app.
- A restart never costs the user a reply, a tool call, a file being saved or a message being written.
- A final release cannot ship an unsigned or un-notarized macOS disk image.
- Small: no helper executable, no notification dependency.

**Non-Goals:**
- Delta updates, update channels (beta), rollback.
- Installing deb/rpm updates (needs root; belongs to a future package-repository change).
- Notifications, an update window, items in the app or tray menu, a Dock badge.
- Requiring Windows signing for a final release (Windows credentials are not decided yet).

## Decisions

### Manifest on GitHub Releases
`https://github.com/soylent-io/parley-ai-chat/releases/latest/download/latest.json`, shape:
```json
{ "version": "26.12.1", "notes_url": "https://github.com/soylent-io/parley-ai-chat/releases/tag/v26.12.1",
  "platforms": {
    "darwin-aarch64": { "url": "...dmg", "size": 123, "signature": "<minisign signature>" },
    "darwin-x86_64": { ... }, "windows-x86_64": { ... },
    "linux-x86_64-deb": { ... }, "linux-x86_64-rpm": { ... } } }
```
`latest.json` is signed (`latest.json.minisig`); it binds each artifact's signature to its version and platform. `releases/latest` resolves only published releases that are not pre-releases, so publishing the draft is the release gate. A 404 (no final release yet, or one without a manifest) counts as "no newer version". The address comes from `homepage` in the root `Cargo.toml`. Alternative: own update server — rejected, extra infrastructure.

### Own small updater with `minisign-verify`
`cargo-packager-updater` expects cargo-packager's formats and manifest; our artifacts come from other tools and the install steps are short, so an in-house module with `minisign-verify` (verification only, no dependencies) keeps control and size.

### Key
Made by the maintainer with `scripts/gen-update-key.sh` (Ed25519 minisign key); the secret key stays outside the repo, the public one goes to `packaging/update-signing.pub`, which `build.rs` embeds. Parley has its own key. The script uploads the secrets `UPDATE_SIGNING_KEY` and `UPDATE_SIGNING_KEY_PASSWORD`; a minisign key has two lines, so it is not a value for `.env`.

- **No key file:** the app builds and reports updates as unavailable, and a release gets no manifest (with a warning). An unreadable key file fails the build. With the key file committed, a release fails before building when the secret is missing. This replaces the earlier plan to fail every build without the key, which would block all builds until the key exists.
- **Rotation:** one release signed with the old key whose apps accept both; `packaging/update-signing-old.pub` marks it.

### Versions
Only `X.Y.Z` and `X.Y.Z-rcN` exist. A small own type (`parley_core::version`) orders them with N as a number; SemVer compares `rc10` and `rc9` as text and puts `rc10` first. Pre-releases in a manifest are ignored; an installed candidate is offered the final release.

### Check schedule
30 s after start, then an hourly tick that checks when 24 h of wall-clock time have passed since the last answer: timers stand still while a laptop sleeps. A failed automatic check is logged and tried again at the next tick. A manual check ignores the skipped version and reports errors.

### Banner (Parley)
A banner above the chat pane, with "Parley 26.12.1 is available" and Install and restart / Later / Skip this version / Release notes; on Linux "Open release page" instead of the first. It then shows the download (with Cancel), what the restart waits for, and problems. It is part of the layout, not over it, so it covers nothing; its coming and going counts as moving the tool cards, so a click meant for it does not approve a call. Progress does not count: the banner keeps its height.

The same content is in the Settings section "Updates", with the results of a manual check, so that a check works with the main window closed. An automatic find opens no window and takes no focus: the banner is there when the window is next seen. It is also above the error shown when the chats cannot be opened, which a newer version may fix.

Alternatives: Lurky's update window and notifications — rejected, another window and permission prompts for little gain in a windowed app.

### Waiting for a good moment (Parley)
After the download the update is installed and the app restarted only when nothing would be lost:

- **Work:** a turn in any chat (from sending to the last step, so also while a tool call runs or waits for approval), or a file being saved. All registered in-flight work belongs to turns. There is no way around it except stopping the work or cancelling.
- **Unsent text:** a message, attachment or edit not sent in any chat (drafts are kept in memory only), a new chat title, or an open form in Settings. The banner offers "Restart now".

It is checked after every message of the app, before the install and once more after it (Lurky holds only after it): a macOS install takes seconds in which a new reply may start, and while nothing is installed Cancel has nothing to undo. Later changes that add work a restart would lose add it to `App::restart_hold`.

### Install flow
1. After "Install and restart": download to `<data dir>/updates/` (on Windows in the local, not the roaming profile; emptied first) as a temp file, stop at the manifest's size, verify size and signature, rename. Anything else is deleted. Redirects are followed, never from https to http.
2. Wait as above.
3. Platform step:
   - **macOS**: mount the `.dmg`, copy the `.app` next to the installed bundle, detach, verify that copy with `codesign --verify --deep --strict`, requiring the running app's Team ID and the bundle id when the running app has a Team ID, require a macOS that the new app supports, exchange both bundles in one step (`renameatx_np`, `RENAME_SWAP`). Then quit; a waiting `/bin/sh` in its own process group removes the old bundle and runs `open -n` once the process is gone. If the folder is not writable, the bundle belongs to another user or the exchange fails, open the `.dmg` for manual install. A failed signature check never falls back.
   - **Windows**: quit, and as the last step spawn `msiexec /i <file> /passive /norestart RELAUNCH=1` through `cmd`. `MajorUpgrade` replaces the old version inside the transaction (`afterInstallInitialize`); with `RELAUNCH` set, an action after `InstallFinalize` starts the new one. If `msiexec` fails, `cmd` starts the old one again.
   - **Linux**: open the release page; no download.

The restart is an ordinary quit: settings are saved, the store closed and MCP servers stopped first. If the user quits meanwhile, nothing is started. Relaunch waits for the old process; otherwise single instance would forward the launch to it. What a cut-off install or the last update left is removed at the next start.

### Install kind
Found before each check, off the UI thread: macOS — the executable is in `<x>.app/Contents/MacOS/`; Windows — its folder is the one the MSI wrote to `HKCU\Software\Parley` `InstallDir` (new); Linux — `dpkg -S` or `rpm -qf` names the package `parley`. If a package upgrade replaced the running program, the check asks for a restart. Anything else is a development build: no request is made and a manual check says so.

### Code layout (Parley)
`parley-core` has no HTTP and no OS steps, so a new crate `parley-update` holds the manifest, verification, download, install kind and install steps (over a small `Host` trait, tested on any OS with a fake). `parley-core::version` is used by the settings too. `parley-app`: pure state in `updates.rs` behind the trait `Updater`, its implementation in `updates/releases.rs`, view in `ui/updates.rs`.

HTTP uses the workspace's `reqwest` (rustls, system proxy) with a client of its own: another redirect rule, timeouts per read, and the user agent `parley/<version>`.

### Release workflow
`cargo xtask update-manifest DIR TAG` finds the five installers, signs them in-process with the `minisign` crate, writes `latest.json` and `latest.json.minisig`, and checks the result against the public key in the repository. `xtask` is built in a step without the secrets. `-unsigned` artifacts are listed too. Pre-release tags get a manifest as well, for tests. Alternative: the minisign CLI — rejected, a downloaded binary would handle the key.

`PARLEY_UPDATE_URL` (development) names another `latest.json` and allows pre-releases. Signatures are checked as always.

### Signing checks on macOS
- **Release gate:** `package-macos.sh --require-signed` fails before cargo runs and names the missing variables, never values; `release.yml` adds it for tags without `-`.
- **Verification:** `scripts/verify-macos.sh` checks signature, team, hardened runtime, timestamp, Gatekeeper's verdict and the stapled tickets of app and image, and that there are no entitlements; it reports every failed check. It matches `source=Notarized Developer ID` in `spctl`'s output, not the exit code, which is 0 when assessments are off. The parsing is in `scripts/lib/macos-signing.sh`, tested with recorded outputs.
- **Intermediate certificate:** an exported `.p12` often holds only the leaf; the Developer ID G2 intermediate is imported, checked against a pinned SHA-256.
- **Certificate expiry:** signatures have a timestamp and stay valid, so expiry matters only when signing: a warning within 60 days, a failure afterwards. The identity is looked up without `find-identity -v`, which would hide an expired one.
- **Kept from Parley:** builds run without the signing variables (`without_env`), the minimum macOS check, and only finished installers reach the output folder.

## Risks / Trade-offs

- [App in `/Applications`, user is not an admin] → opens the dmg; documented.
- [Gatekeeper on the replaced bundle] → its stapled ticket is copied with it, and our HTTP client sets no `com.apple.quarantine`.
- [Keychain prompt after an update of an ad-hoc-signed build] → expected; documented.
- [Lost signing key] → users reinstall manually once; backup in `docs/release.md`.
- [The MSI fails or is cancelled] → Windows Installer restores the old version (to be checked by hand); nothing is lost.
- [The relaunch fails] → the user starts the app; nothing is lost.
- [A tool call waits for approval for days] → the banner says what the restart waits for.
