# Spec Delta

## ADDED Requirements

### Requirement: Keep running in the Dock setting
The application SHALL offer a "Keep running in the Dock when the window is closed" setting on macOS, on by default and persisted in `settings.toml`. Changing it SHALL take effect at the next close. The setting SHALL NOT be shown on Windows or Linux.

#### Scenario: Default
- **WHEN** the settings file has no value for the setting
- **THEN** the setting is on

#### Scenario: Setting off
- **WHEN** the user turns the setting off on macOS and closes the main window
- **THEN** the application quits

#### Scenario: Other platforms
- **WHEN** the user opens the Settings view on Windows or Linux
- **THEN** no Dock setting is shown
