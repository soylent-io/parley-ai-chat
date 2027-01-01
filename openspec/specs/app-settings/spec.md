# app-settings Specification

## Purpose

Persists user preferences across restarts in a human-readable file in the platform config directory, with safe defaults and recovery from damage.

## Requirements

### Requirement: Settings file location
The application SHALL store non-secret settings as TOML in `settings.toml` inside the platform config directory (macOS `~/Library/Application Support/io.soylent.parley`, Windows `%APPDATA%\soylent\parley\config`, Linux `$XDG_CONFIG_HOME/parley`). Secrets such as API keys MUST NOT be stored in this file.

#### Scenario: Settings persist
- **WHEN** the user changes a setting and restarts the application
- **THEN** the changed value is in effect after restart

### Requirement: Defaults
The application SHALL start with default values for every setting when the settings file or a key is missing, and SHALL ignore unknown keys.

#### Scenario: No settings file
- **WHEN** the application starts and no settings file exists
- **THEN** it runs with default settings and creates the file on the first change

#### Scenario: Unknown key
- **WHEN** the settings file contains a key the application does not know
- **THEN** the key is ignored and the remaining settings load normally

### Requirement: Corrupt file recovery
When the settings file cannot be parsed, the application SHALL keep a copy of it, start with defaults and log a warning.

#### Scenario: Corrupt file
- **WHEN** `settings.toml` contains invalid TOML at startup
- **THEN** it is renamed to `settings.toml.corrupt-<timestamp>`, the application starts with defaults and a warning is logged

### Requirement: Atomic writes
Settings writes SHALL be atomic so an interrupted write never leaves a partially written file.

#### Scenario: Crash during write
- **WHEN** the process is killed while saving settings
- **THEN** the settings file contains either the previous or the new complete content

### Requirement: Font settings
The application SHALL ship an interface font (Inter) and a code font (JetBrains Mono NL) and use them by default. Controls (buttons, menus, input fields other than the message field, Settings) SHALL always use the interface font. The user SHALL be able to choose another installed font for the chat list, messages and message field, and one for code, where only fixed-width fonts SHALL be offered. A change SHALL apply immediately to open windows. A chosen font that is no longer installed SHALL be replaced by the default one. Characters that a chosen font lacks SHALL be shown in another font. PDF export has its own fonts.

#### Scenario: Choose a font
- **WHEN** the user picks a chat font under Appearance
- **THEN** the chat list, the messages and the message field use it at once and after a restart, and buttons and Settings look as before

#### Scenario: Font was removed
- **WHEN** the chosen font is not installed when the app starts
- **THEN** the default font is used

### Requirement: Theme setting
The application SHALL offer a theme setting with the values `system` (default, follows the OS light/dark mode), `light` and `dark`, persisted in `settings.toml`. An unknown value SHALL fall back to `system`.

#### Scenario: Default theme
- **WHEN** the settings file has no theme
- **THEN** the theme setting is `system`

#### Scenario: Unknown theme value
- **WHEN** `settings.toml` contains `theme = "sepia"`
- **THEN** the theme setting is `system` and the remaining settings load normally

### Requirement: Settings window
The application SHALL show its settings in a window of their own, at most one, opened on macOS from "Settings…" in the app menu (Cmd-,), on Windows and Linux from a button in the sidebar and with Ctrl-, and on all of them from the tray menu. It SHALL close with its close button or Esc, and on macOS with Cmd-W, without quitting the application unless "Keep running when the window is closed" is off and no other window is open. Opening it SHALL neither open nor change the main window, which stays usable. While the chats cannot be opened, the main window with the error SHALL be shown instead. The window SHALL show the theme setting and the log folder location, and on Windows and Linux the app version with a button for the About window. Changes SHALL apply immediately and be saved.

#### Scenario: Open with shortcut
- **WHEN** the user presses Cmd-, on macOS or Ctrl-, on Windows or Linux
- **THEN** the Settings window opens, or comes to the front if already open

#### Scenario: Close
- **WHEN** the Settings window has the focus and the user presses Esc
- **THEN** it closes, and the message field of the main window, or the search field during a search, has the focus unless another field there has it or text is selected

#### Scenario: Change applies
- **WHEN** the user picks `dark` in the Settings window
- **THEN** all open windows switch to the dark theme and the value is saved

### Requirement: Keep running setting
The application SHALL offer a "Keep running when the window is closed" setting, on by default and persisted in `settings.toml`. Changing it SHALL take effect at the next close. On Windows and Linux it SHALL be shown only while there is a tray icon; on Linux without a tray host the Settings window SHALL say how to enable one.

#### Scenario: Default
- **WHEN** the settings file has no value for the setting
- **THEN** the setting is on

#### Scenario: Setting off
- **WHEN** the user turns the setting off and closes the main window
- **THEN** the application quits

#### Scenario: Setting off without the main window
- **WHEN** the main window is closed and the user turns the setting off and closes the last window
- **THEN** the application quits

#### Scenario: Other platforms
- **WHEN** the user opens the Settings window on Windows or Linux and there is no tray icon
- **THEN** the setting is not shown
