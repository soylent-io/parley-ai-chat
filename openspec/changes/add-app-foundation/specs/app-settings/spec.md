# Spec Delta

## MODIFIED Requirements

### Requirement: Settings file location
The application SHALL store non-secret settings as TOML in `settings.toml` inside the platform config directory (macOS `~/Library/Application Support/io.soylent.parley`, Windows `%APPDATA%\soylent\parley\config`, Linux `$XDG_CONFIG_HOME/parley`). Secrets such as API keys MUST NOT be stored in this file.

#### Scenario: Settings persist
- **WHEN** the user changes a setting and restarts the application
- **THEN** the changed value is in effect after restart

## ADDED Requirements

### Requirement: Settings view
The application SHALL provide a Settings view in the main window's chat pane, opened from a button in the sidebar and with Cmd-, on macOS or Ctrl-, on Windows and Linux, and closed with its Close button or Esc. It SHALL show the theme setting, the log folder location and the app version with license information. Changes SHALL apply immediately and be saved.

#### Scenario: Open with shortcut
- **WHEN** the user presses Cmd-, on macOS or Ctrl-, on Windows or Linux
- **THEN** the chat pane shows the Settings view

#### Scenario: Close
- **WHEN** the Settings view is shown and the user presses Esc
- **THEN** the chat pane shows what it showed before

#### Scenario: Change applies
- **WHEN** the user picks `dark` in the Settings view
- **THEN** the window switches to the dark theme and the value is saved

## REMOVED Requirements

### Requirement: Start at login
**Reason**: A chat client has no work to do at login, and on Windows and Linux a login start would only open a window; the sample feature adds a dependency and OS registration code.
**Migration**: None; the app never shipped with it. A leftover `start_at_login` key is ignored as unknown.
