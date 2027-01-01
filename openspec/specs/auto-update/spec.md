# auto-update Specification

## Purpose

Keeps installed copies of the application current by discovering new releases, verifying their authenticity and installing them in a way appropriate to each platform without losing the user's work.

## Requirements

### Requirement: Automatic update checks
When automatic checks are enabled (default), the application SHALL check for a newer version shortly after startup and then every 24 hours while running, including while no window is open. Finding one SHALL neither open a window nor take the focus.

#### Scenario: Newer version available
- **WHEN** a check finds a published version newer than the running one
- **THEN** the chat pane of the main window shows an update banner, immediately if open or when it is next opened

#### Scenario: No newer version
- **WHEN** an automatic check finds no newer version
- **THEN** nothing is shown to the user

#### Scenario: Network failure
- **WHEN** an automatic check fails due to a network error
- **THEN** the error is logged, nothing is shown, and the check is repeated later

#### Scenario: No release published
- **WHEN** no published release carries an update manifest
- **THEN** it counts as "no newer version"

#### Scenario: Pre-release
- **WHEN** the latest manifest names a pre-release version
- **THEN** it is not offered

### Requirement: Disable automatic checks
The application SHALL provide a setting to turn automatic update checks off.

#### Scenario: Checks disabled
- **WHEN** automatic checks are off
- **THEN** the application makes no update requests unless the user checks manually

### Requirement: Manual check
The application SHALL offer a "Check for Updates…" action in Settings that reports the result there, including "up to date", errors and an offered version.

#### Scenario: Manual check up to date
- **WHEN** the user chooses "Check for Updates…" and no newer version exists
- **THEN** the application tells the user it is up to date

#### Scenario: Manual check fails
- **WHEN** the user chooses "Check for Updates…" without a network connection
- **THEN** the application tells the user that the check failed and why

#### Scenario: Manual check ignores skipped version
- **WHEN** the user previously skipped version 1.3.0 and checks manually while 1.3.0 is the latest
- **THEN** version 1.3.0 is offered

### Requirement: Skip a version
The user SHALL be able to skip an offered version; automatic checks SHALL NOT offer a skipped version again, but SHALL offer any newer version.

#### Scenario: Skipped version not re-offered
- **WHEN** the user skipped 1.3.0 and an automatic check finds 1.3.0 as latest
- **THEN** no banner is shown

#### Scenario: Newer than skipped
- **WHEN** the user skipped 1.3.0 and an automatic check finds 1.4.0
- **THEN** 1.4.0 is offered

### Requirement: Signature verification
The application SHALL verify the update manifest and every downloaded artifact against the minisign public key built into the application, and MUST discard and not install anything that fails verification.

#### Scenario: Tampered artifact
- **WHEN** a downloaded artifact's signature or size does not match the manifest
- **THEN** the file is deleted, nothing is installed and the user is told the update could not be verified

#### Scenario: Tampered manifest
- **WHEN** the manifest signature is invalid
- **THEN** the manifest is ignored and no update is offered

### Requirement: Install requires confirmation
The application SHALL download and install an update only after the user confirms.

#### Scenario: Install later
- **WHEN** the user chooses "Later"
- **THEN** nothing is installed and the update is offered again at the next check

#### Scenario: Cancel
- **WHEN** the user chooses "Cancel" during the download or while the restart waits
- **THEN** nothing is installed and the update is offered again

#### Scenario: Quit during an update
- **WHEN** the user quits the application while an update is downloaded or installed
- **THEN** the application does not start again by itself

### Requirement: Restart spares the user's work
An update MUST NOT restart the application while a reply is on its way in any chat, a tool call runs or waits for approval, or a file is being saved. The restart SHALL happen once this work has ended, and the banner SHALL say what it waits for. While a message, attachment or edit is not sent in any chat, the application SHALL restart only if the user chooses "Restart now".

#### Scenario: Reply streaming
- **WHEN** a reply is streaming and the user chooses "Install and restart"
- **THEN** the banner shows that Parley restarts when the reply is finished, and it restarts after the reply completes

#### Scenario: Tool call running
- **WHEN** the update is ready while a tool call runs or waits for approval
- **THEN** the application restarts only after the last reply of that turn

#### Scenario: Reply started during the install
- **WHEN** the user sends a message while the update is being installed
- **THEN** the application restarts only after the reply completes

#### Scenario: Unsent message
- **WHEN** the update is ready and a message is written but not sent
- **THEN** the application does not restart until the message was sent and answered, or removed, or the user chooses "Restart now"

### Requirement: macOS install
On macOS the application SHALL replace its own `.app` bundle with the verified new version and relaunch after the old process exited. If its bundle location is not writable or the bundle belongs to another user, it SHALL open the disk image for manual installation instead.

#### Scenario: In-place update
- **WHEN** the user confirms an update and the app bundle can be replaced
- **THEN** the new version replaces the old bundle, starts and shows its main window

#### Scenario: Other developer
- **WHEN** the running app is signed with a Team ID and the downloaded app is not validly signed with the same one
- **THEN** nothing is replaced or opened and the user is told the update could not be verified

#### Scenario: Bundle not writable
- **WHEN** the user confirms an update and the bundle location is not writable
- **THEN** the downloaded disk image is opened in Finder

### Requirement: Windows install
On Windows the application SHALL quit and start the verified `.msi` installer; the new version SHALL start after installation.

#### Scenario: MSI update
- **WHEN** the user confirms an update on Windows
- **THEN** the installer upgrades the app without administrator rights and the new version starts

#### Scenario: Installer fails
- **WHEN** the installer ends with an error
- **THEN** the old version is still installed and starts again

### Requirement: Linux release page only
For Linux `.deb` and `.rpm` installations the application SHALL show the new version and offer to open the release page, and MUST NOT download or install packages itself.

#### Scenario: Linux update available
- **WHEN** a newer version is found on a deb or rpm installation
- **THEN** the banner offers to open the release page in the browser

#### Scenario: Package upgraded while running
- **WHEN** the package was upgraded while the application runs and a check is made
- **THEN** no update is offered, and a manual check asks the user to restart the application

### Requirement: Builds without updates
Builds not installed from a release artifact, or built without an update key, SHALL NOT check for, offer or install updates.

#### Scenario: Dev build manual check
- **WHEN** the user runs a development build and chooses "Check for Updates…"
- **THEN** the application reports that updates are not available, without a request
