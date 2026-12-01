# Spec Delta

## Purpose

Keeps installed copies of the application current by discovering new releases, verifying their authenticity and installing them in a way appropriate to each platform without cutting off a streaming reply.

## ADDED Requirements

### Requirement: Automatic update checks
When automatic checks are enabled (default), the application SHALL check for a newer version shortly after startup and then every 24 hours while running, including while no window is open.

#### Scenario: Newer version available
- **WHEN** a check finds a published version newer than the running one
- **THEN** the main window shows an update banner, immediately if open or when it is next opened

#### Scenario: No newer version
- **WHEN** a check finds no newer version
- **THEN** nothing is shown to the user

#### Scenario: Network failure
- **WHEN** an automatic check fails due to a network error
- **THEN** the error is logged, nothing is shown, and the next scheduled check runs normally

### Requirement: Disable automatic checks
The application SHALL provide a setting to turn automatic update checks off.

#### Scenario: Checks disabled
- **WHEN** automatic checks are off
- **THEN** the application makes no update requests unless the user checks manually

### Requirement: Manual check
The application SHALL offer a "Check for Updates…" action in Settings that reports the result, including "up to date" and errors.

#### Scenario: Manual check up to date
- **WHEN** the user chooses "Check for Updates…" and no newer version exists
- **THEN** the application tells the user it is up to date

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
The application SHALL verify the update manifest and every downloaded artifact against the Ed25519 public key built into the application, and MUST discard and not install anything that fails verification.

#### Scenario: Tampered artifact
- **WHEN** a downloaded artifact's signature or size does not match the manifest
- **THEN** the file is deleted, nothing is installed and the user is told the update could not be verified

#### Scenario: Tampered manifest
- **WHEN** the manifest signature is invalid
- **THEN** the manifest is ignored and no update is offered

### Requirement: Install requires confirmation and spares streaming replies
The application SHALL install an update only after the user confirms. While a reply is streaming, installation SHALL wait until no reply is streaming.

#### Scenario: Install later
- **WHEN** the user chooses "Later"
- **THEN** nothing is installed and the update is offered again at the next check

#### Scenario: Reply streaming
- **WHEN** a reply is streaming and the user chooses "Install and restart"
- **THEN** the banner shows that the app will restart when the reply finishes, and installation starts after the reply completes

### Requirement: macOS install
On macOS the application SHALL replace its own `.app` bundle with the verified new version and relaunch after the old process exited. If its bundle location is not writable, it SHALL open the disk image for manual installation instead.

#### Scenario: In-place update
- **WHEN** the user confirms an update and the app bundle location is writable
- **THEN** the new version replaces the old bundle, starts and shows its main window

#### Scenario: Bundle not writable
- **WHEN** the user confirms an update and the bundle location is not writable
- **THEN** the downloaded disk image is opened in Finder

### Requirement: Windows install
On Windows the application SHALL start the verified `.msi` installer and quit; the new version SHALL start after installation.

#### Scenario: MSI update
- **WHEN** the user confirms an update on Windows
- **THEN** the installer upgrades the app without administrator rights and the new version starts

### Requirement: Linux release page only
For Linux `.deb` and `.rpm` installations the application SHALL show the new version and offer to open the release page, and MUST NOT download or install packages itself.

#### Scenario: Linux update available
- **WHEN** a newer version is found on a deb or rpm installation
- **THEN** the banner offers to open the release page in the browser

### Requirement: Development builds
Builds not installed from a release artifact SHALL NOT check for, offer or install updates automatically.

#### Scenario: Dev build manual check
- **WHEN** the user runs a development build and chooses "Check for Updates…"
- **THEN** the application reports that updates are unavailable for development builds
