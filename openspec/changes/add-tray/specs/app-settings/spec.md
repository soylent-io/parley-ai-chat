## RENAMED Requirements

- FROM: `### Requirement: Keep running in the Dock setting`
- TO: `### Requirement: Keep running setting`

## MODIFIED Requirements

### Requirement: Keep running setting
The application SHALL offer a "Keep running when the window is closed" setting, on by default and persisted in `settings.toml`. Changing it SHALL take effect at the next close. On Windows and Linux it SHALL be shown only while there is a tray icon; on Linux without a tray host the Settings view SHALL say how to enable one.

#### Scenario: Default
- **WHEN** the settings file has no value for the setting
- **THEN** the setting is on

#### Scenario: Setting off
- **WHEN** the user turns the setting off and closes the main window
- **THEN** the application quits

#### Scenario: Other platforms
- **WHEN** the user opens the Settings view on Windows or Linux and there is no tray icon
- **THEN** the setting is not shown
