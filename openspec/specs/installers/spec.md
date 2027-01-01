# installers Specification

## Purpose

Defines how the application is delivered as native installers on macOS, Windows and Linux, how it identifies itself to each OS, and how release artifacts are produced and signed.

## Requirements

### Requirement: macOS disk image
The project SHALL produce a `.dmg` per macOS architecture (arm64, x86_64) containing the `.app` bundle "Parley - AI Chat" with bundle id `io.soylent.parley` and a link to `/Applications`.

#### Scenario: Install on macOS
- **WHEN** the user opens the `.dmg` and drags the app to Applications
- **THEN** the app launches from Applications, shows its main window and has a Dock icon

#### Scenario: Uninstall on macOS
- **WHEN** the user moves the app from Applications to the Trash
- **THEN** the app is removed; settings, chats, logs and keychain entries stay in place

### Requirement: Windows installer
The project SHALL produce a per-user `.msi` for Windows x64 that installs without administrator rights, adds a Start-menu entry and registers an uninstaller.

#### Scenario: Install on Windows
- **WHEN** a non-admin user runs the `.msi`
- **THEN** the app is installed under the user's local programs folder and a "Parley - AI Chat" Start-menu entry launches it

#### Scenario: Upgrade on Windows
- **WHEN** the user runs a newer `.msi` over an installed older version
- **THEN** the older version is replaced and only one entry appears in Installed apps

#### Scenario: Uninstall on Windows
- **WHEN** the user uninstalls the app from Installed apps
- **THEN** program files and the Start-menu entry are removed; settings and chats stay in place

### Requirement: Linux packages
The project SHALL produce `.deb` and `.rpm` packages for x86_64 that install the binary `parley`, a desktop entry and hicolor icons, and declare their runtime library dependencies.

#### Scenario: Install deb
- **WHEN** the user installs the `.deb` with `apt install ./<file>.deb` on a supported Debian/Ubuntu release
- **THEN** dependencies are installed and "Parley - AI Chat" appears in the application launcher with its icon

#### Scenario: Install rpm
- **WHEN** the user installs the `.rpm` with `dnf install ./<file>.rpm` on a supported Fedora release
- **THEN** dependencies are installed and "Parley - AI Chat" appears in the application launcher with its icon

#### Scenario: Remove package
- **WHEN** the user removes the package with the package manager
- **THEN** the binary, desktop entry and icons are removed

### Requirement: Signing when credentials exist
macOS artifacts SHALL be signed and notarized and Windows artifacts SHALL be code-signed whenever signing credentials are configured. Without credentials, artifacts SHALL still be produced and marked `-unsigned` in their file name, except that the macOS builds of a final release (a tag without a pre-release suffix) MUST fail before compiling, naming the missing settings but no values.

#### Scenario: Signed macOS build
- **WHEN** Apple signing credentials are configured and a release is built
- **THEN** the `.dmg` and `.app` are accepted by Gatekeeper as notarized and are stapled

#### Scenario: No credentials
- **WHEN** signing credentials are missing and a release candidate or a local build is made
- **THEN** unsigned artifacts with `-unsigned` in the file name are produced and the workflow succeeds

#### Scenario: Final release without credentials
- **WHEN** Apple signing credentials are missing and the tag `v1.2.0` is pushed
- **THEN** the macOS builds fail before compiling and no release is created

### Requirement: Tag-driven release
Pushing a tag `v<version>` SHALL build all installers on native runners and create a draft GitHub Release with every artifact and a `SHA256SUMS` file. The tag version MUST match the application version.

#### Scenario: Release tag
- **WHEN** a maintainer pushes tag `v1.2.0` and the app version is `1.2.0`
- **THEN** a draft release `v1.2.0` contains both `.dmg` files, the `.msi`, the `.deb`, the `.rpm` and `SHA256SUMS`

#### Scenario: Version mismatch
- **WHEN** the pushed tag does not match the app version
- **THEN** the workflow fails before building and no release is created

#### Scenario: Checksums
- **WHEN** a user downloads an artifact and its `SHA256SUMS`
- **THEN** `sha256sum -c` (or equivalent) verifies the artifact

### Requirement: macOS artifacts are verified
The release workflow SHALL check every `.dmg` before publishing: one not marked `-unsigned` MUST be signed by the configured team with hardened runtime, a secure timestamp and no entitlements, accepted by Gatekeeper as notarized, and stapled, both the image and the app in it.

#### Scenario: Wrong signature
- **WHEN** a `.dmg` or the app in it fails any of these checks
- **THEN** the build fails, names every failed check, and no release is created

### Requirement: Certificate expiry
Signing a macOS build SHALL warn when the Developer ID certificate expires within 60 days, and MUST fail when it has expired.

#### Scenario: Expires soon
- **WHEN** a build is signed 30 days before the certificate expires
- **THEN** it succeeds and prints a warning with the date

### Requirement: Signed update manifest
Once the update public key is in the repository, every release SHALL contain `latest.json`, naming the version, the release page and, for each installer, its URL, size and minisign signature, and `latest.json.minisig`, its own signature. All signatures MUST verify against the public key in the repository before the draft is created.

#### Scenario: Release with a key
- **WHEN** a release is built and the signing secrets are set
- **THEN** the draft contains `latest.json` and `latest.json.minisig`, and the manifest lists both `.dmg` files, the `.msi`, the `.deb` and the `.rpm`

#### Scenario: Missing secret
- **WHEN** the public key is in the repository but the signing secret is not set
- **THEN** the workflow fails before building

#### Scenario: No key yet
- **WHEN** the repository has no update public key
- **THEN** the release is created without a manifest and the workflow prints a warning

### Requirement: Windows installer supports updates
The `.msi` SHALL record its install folder for the current user and, when started by the app's updater, SHALL start the new version after installing. A failed upgrade SHALL leave the old version installed.

#### Scenario: Started by the updater
- **WHEN** the updater runs the `.msi` and it finishes
- **THEN** the new version starts

#### Scenario: Started by the user
- **WHEN** the user runs the `.msi`
- **THEN** the app is installed and not started
