# Spec Delta

## RENAMED Requirements

- FROM: `### Requirement: Closing the window keeps the app running`
- TO: `### Requirement: Closing the main window`

## MODIFIED Requirements

### Requirement: Closing the main window
Closing the main window SHALL destroy the window and release its rendering resources. On macOS with "Keep running in the Dock" on, the process SHALL keep running with its Dock icon and app menu; clicking the Dock icon or launching the application again SHALL reopen the window. On Windows and Linux, and on macOS with the setting off, closing the main window SHALL quit the application. On macOS Cmd-W SHALL close the main window.

#### Scenario: Close window
- **WHEN** the user closes the main window on macOS with "Keep running in the Dock" on
- **THEN** the window disappears, the Dock icon stays and the process keeps running

#### Scenario: Reopen from the Dock
- **WHEN** the window was closed in Dock mode and the user clicks the Dock icon
- **THEN** the main window opens with its previous size and position and shows the pane it showed before

#### Scenario: Reopen after close
- **WHEN** the window was closed in Dock mode and the user launches the application again from Finder or the command line
- **THEN** the running instance opens its main window and no second instance remains

#### Scenario: Close window quits
- **WHEN** the user closes the main window on Windows or Linux, or on macOS with "Keep running in the Dock" off
- **THEN** the application quits as with the Quit action

#### Scenario: Cmd-W
- **WHEN** the main window is focused on macOS and the user presses Cmd-W
- **THEN** the window closes as if its close button was clicked

### Requirement: Explicit quit
The application SHALL quit on Cmd-Q, Quit in the app menu or Dock menu, and logout on macOS, whether or not a window is open, and on Ctrl-Q or closing the main window on Windows and Linux. Quitting SHALL stop in-flight work and background processes the application started, complete pending settings writes, and exit with code 0, waiting at most 5 seconds for this.

#### Scenario: Quit
- **WHEN** the user chooses Quit
- **THEN** pending settings writes complete and the process exits with code 0

#### Scenario: Quit without window
- **WHEN** no window is open on macOS, the app is active and the user presses Cmd-Q
- **THEN** the process exits and the Dock icon disappears

#### Scenario: Quit stops background work
- **WHEN** the user quits while a reply is streaming or an application-started background process runs
- **THEN** the stream is stopped, the background process is stopped and no process started by the application remains

#### Scenario: Shutdown hangs
- **WHEN** stopping background work takes longer than 5 seconds
- **THEN** the application exits anyway and logs a warning

## ADDED Requirements

### Requirement: Work continues without a window
Work in flight, such as a streaming reply or a running background process, SHALL continue while the main window is closed in Dock mode, and its result SHALL be visible when the window reopens.

#### Scenario: Reply streams while closed
- **WHEN** a reply is streaming and the user closes the main window on macOS in Dock mode
- **THEN** the reply keeps streaming and is complete in the chat when the user reopens the window after it finished
