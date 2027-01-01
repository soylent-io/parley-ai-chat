# Install

Downloads are on the Releases page of the repository. File names follow `parley_<version>_<os>_<arch>[-unsigned].<ext>`. An `-unsigned` file was built without code-signing credentials: it works, but the OS warns before the first launch (see below).

To check a download, put it next to `SHA256SUMS` from the same release:

```bash
sha256sum -c SHA256SUMS --ignore-missing
```

On macOS use `shasum -a 256 -c SHA256SUMS --ignore-missing`. On Windows, compare the output of `Get-FileHash <file>` with the line in `SHA256SUMS`.

Settings, chats and logs live in your user data folders, API keys in the system keychain. All are kept on uninstall (see [troubleshooting](troubleshooting.md)).

## macOS (12 or later)

1. Download `parley_<version>_macos_arm64.dmg` (Apple silicon) or `…_macos_x86_64.dmg` (Intel).
2. Open the `.dmg` and drag **Parley - AI Chat** onto **Applications**.
3. Start it from Applications or Launchpad. From then on it [updates itself](updates.md).

**Unsigned build (`-unsigned.dmg`, only for release candidates):** macOS blocks the first launch ("cannot be opened because Apple cannot check it for malicious software"). In Finder, right-click (or Control-click) the app in Applications, choose **Open**, then **Open** again. On macOS 15 and later, if there is no Open button: try to open the app once, then go to **System Settings → Privacy & Security**, click **Open Anyway** next to the message about Parley, and confirm. This is needed only once.

**Check the signature (optional):** files without `-unsigned` are signed and notarized by Apple, and so is the app, which also starts offline. In Terminal:

```bash
spctl -a -vv "/Applications/Parley - AI Chat.app"
```

It prints `accepted`, `source=Notarized Developer ID` and, at the end of the `origin` line, the developer's Team ID in brackets. An unsigned build is `rejected`.

```bash
codesign -dv "/Applications/Parley - AI Chat.app"
```

It shows the same Team ID as `TeamIdentifier`; an unsigned build has `Signature=adhoc`. The Team ID is the same in every version.

**API keys after switching builds:** macOS binds a saved API key to the signature of the build that saved it. After switching from an unsigned build to a signed one (or between unsigned builds) macOS may ask for access to the key: allow it, or enter the key again in the app's settings.

**Uninstall:** quit the app and move it from Applications to the Trash.

## Windows (10/11, x64)

1. Download `parley_<version>_windows_x86_64.msi`.
2. Run it. It installs for your user only, to `%LOCALAPPDATA%\Programs\Parley`, and needs no administrator rights.
3. Start **Parley - AI Chat** from the Start menu.

Parley [updates itself](updates.md). A newer `.msi` also replaces the installed version; Installed apps keeps one entry. Before running an `.msi` yourself or uninstalling, quit Parley from its tray menu: closing the window leaves it running.

**Unsigned build (`-unsigned.msi`):** Microsoft Defender SmartScreen shows "Windows protected your PC". Click **More info**, then **Run anyway**.

**Uninstall:** Settings → Apps → Installed apps → Parley - AI Chat → Uninstall.

## Linux (x86_64)

Debian 12+, Ubuntu 22.04+ and derivatives:

```bash
sudo apt install ./parley_<version>_linux_x86_64.deb
```

Fedora 40+ (openSUSE: best effort, package names may differ):

```bash
sudo dnf install ./parley_<version>_linux_x86_64.rpm
```

The package installs `/usr/bin/parley`, the desktop entry (**Parley - AI Chat** in the application launcher), icons and AppStream metadata, and pulls in the runtime libraries.

Remove it with `sudo apt remove parley` or `sudo dnf remove parley`.

Parley tells you about [new versions](updates.md); install them the same way.

Packages are not signed yet; they will be once there is a package repository.
