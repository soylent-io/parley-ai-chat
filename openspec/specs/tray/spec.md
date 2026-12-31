# tray Specification

## Purpose

Shows a tray icon with a menu, so the application can be reached and quit while its window is closed.

## Requirements

### Requirement: Tray icon
The application SHALL show an icon in the macOS menu bar, the Windows notification area and the Linux status area while it runs. If no icon can be shown, the application SHALL run without it and log the reason.

#### Scenario: Icon shown
- **WHEN** the application runs on a desktop with a tray
- **THEN** its icon is in the tray, whether or not a window is open

#### Scenario: No tray host
- **WHEN** the application starts on a Linux desktop without a tray host
- **THEN** the main window opens as usual and the log says that there is no tray icon and why

#### Scenario: Quit removes the icon
- **WHEN** the application quits
- **THEN** its icon disappears from the tray

### Requirement: Tray menu
The tray menu SHALL offer, in this order, "Open Parley", "Settings…", "About Parley" and "Quit".

#### Scenario: Open Parley
- **WHEN** the user chooses "Open Parley"
- **THEN** the main window opens, or comes to the front if already open (on Wayland as far as the compositor allows)

#### Scenario: Settings
- **WHEN** the user chooses "Settings…"
- **THEN** the Settings window opens or comes to the front; the main window stays as it is

#### Scenario: About Parley
- **WHEN** the main window is closed and the user chooses "About Parley"
- **THEN** only the About window opens

#### Scenario: Quit
- **WHEN** the user chooses "Quit", with or without an open window
- **THEN** the application quits as with its other Quit actions

### Requirement: Clicking the tray icon
A primary click on the icon SHALL open the menu on macOS and open or focus the main window on Windows and Linux. A secondary click SHALL open the menu.

#### Scenario: Primary click on Windows
- **WHEN** the main window is closed and the user clicks the icon on Windows
- **THEN** the main window opens

#### Scenario: Click on macOS
- **WHEN** the user clicks the icon in the macOS menu bar
- **THEN** the menu opens
