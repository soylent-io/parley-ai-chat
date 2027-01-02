# Updates

Parley looks for a newer version 30 seconds after it starts and then once a day. When there is one, a banner at the top of the chat shows it. Parley opens no window for it and sends no system notification.

To look yourself: **Settings → Updates → Check for Updates…**. The result appears there.

| Button | Does |
|---|---|
| Install and restart | Downloads the update, checks it, replaces Parley and starts the new version |
| Release notes, Open release page (Linux) | Opens the release in the browser |
| Later | Hides the banner until the next check |
| Skip this version | No more banners for this version; a check by hand still finds it |
| Cancel | Ends the download, or an update that waits and is not installed yet |

**Check for updates automatically** in Settings (on by default) turns the daily check off. A check downloads two small files from the GitHub release page and sends nothing about you.

## When it restarts

An update never interrupts your work. Parley waits with the install, and again with the restart, until

- all replies in all chats are finished, with their tool calls. A tool call that waits for your approval counts too: allow or deny it, or stop the reply;
- files being saved or exported are written;
- no sign-in to an MCP server waits for the browser.

Messages, attachments and edits you have not sent, and open forms in Settings, would be lost: the banner then offers **Restart now**, or you send or clear them first.

If you quit Parley while an update is installed but waits, it stays closed; the next start runs the new version. On Windows the installer runs only at the restart, so the old version starts again and offers the update once more.

## Per system

| System | How |
|---|---|
| macOS | Replaces the app where it is installed. If your user may not change that folder, or another user installed the app, Parley opens the disk image: quit Parley and drag the new version onto Applications |
| Windows | Runs the new `.msi` with a progress bar, without administrator rights. If that fails, the old version starts again |
| Linux | Opens the release page: install the new `.deb` or `.rpm` with your package manager, see [Install](install.md#linux-x86_64) |

Updates work for copies installed from a release. A development build or a copy unpacked by other tools reports "Updates are not available".

## Security

Every update is signed with a key that only the maintainer and the release workflow have; its public half is built into the app. Parley installs nothing with a missing or wrong signature, wherever it was downloaded from. On macOS it also requires the new app to have the same Apple developer signature as the running one.

The address of the releases is the `homepage` in the root `Cargo.toml`; a fork changes it and makes its own key. Without a key, builds offer no updates.

Making a signed release: [Release](release.md#update-signing).
