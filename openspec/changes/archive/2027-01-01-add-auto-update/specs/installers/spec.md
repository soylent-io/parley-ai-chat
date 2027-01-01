# Spec Delta

## MODIFIED Requirements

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

## ADDED Requirements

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
