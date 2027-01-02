# app-shell Specification

## Purpose

Defines the desktop application's lifecycle on macOS, Windows and Linux: launching, showing and closing the main window, quitting, single-instance behavior, logging, theme and footprint targets.

## Requirements

### Requirement: Launch shows the main window
The application SHALL open its main window when launched by the user, on macOS, Windows and Linux. The main window SHALL show a sidebar on the left and a chat pane on the right.

#### Scenario: First launch
- **WHEN** the user launches the application and no instance is running
- **THEN** the main window is shown and focused within 2 seconds on reference hardware, with the sidebar on the left and the chat pane's empty state on the right

### Requirement: Sidebar width
The user SHALL be able to change the sidebar's width between 200 and 400 logical pixels by dragging the line beside it, as far as the chat pane keeps 450 pixels. The width SHALL be saved when the drag ends. Double-clicking the line SHALL restore the default width.

#### Scenario: Drag the edge
- **WHEN** the user drags the line to 320 pixels, releases it and restarts the app
- **THEN** the sidebar is 320 pixels wide

### Requirement: Closing the main window
Closing the main window SHALL destroy the window and release its rendering resources. With "Keep running when the window is closed" on, the process SHALL keep running: on macOS with its Dock icon and app menu, on Windows and Linux with its tray icon. The Dock icon, the tray or launching the application again SHALL reopen the window. With the setting off, or on Windows and Linux without a tray icon, closing the main window SHALL quit the application. On macOS Cmd-W SHALL close the main window.

#### Scenario: Close window
- **WHEN** the user closes the main window with "Keep running when the window is closed" on, on macOS, or on Windows or Linux with a tray icon
- **THEN** the window disappears, the Dock icon (macOS) and the tray icon stay and the process keeps running

#### Scenario: Reopen from the Dock
- **WHEN** the window was closed on macOS and the user clicks the Dock icon
- **THEN** the main window opens with its previous size and position and shows the chat it showed before

#### Scenario: Dock icon with several windows
- **WHEN** the main window and the Settings or About window are open and the user clicks the Dock icon
- **THEN** the windows come forward in the order they had, the main window also if it was minimized

#### Scenario: Reopen after close
- **WHEN** the window was closed and the user launches the application again
- **THEN** the running instance opens its main window and no second instance remains

#### Scenario: Close window quits
- **WHEN** the user closes the main window with the setting off, or on Windows or Linux without a tray icon
- **THEN** the application quits as with the Quit action

#### Scenario: Close window without chats
- **WHEN** the user closes the main window while it shows that the chats cannot be opened
- **THEN** the application quits, whatever the setting, so that the next launch opens the chats again

#### Scenario: Cmd-W
- **WHEN** the main window is focused on macOS and the user presses Cmd-W
- **THEN** the window closes as if its close button was clicked

### Requirement: Explicit quit
The application SHALL quit on Cmd-Q, Quit in the app menu or Dock menu, and logout on macOS, on Ctrl-Q on Windows and Linux, on Quit in the tray menu, when closing the main window does not keep it running, and when the last window is closed while "Keep running when the window is closed" is off. Quit SHALL work whether or not a window is open. Quitting SHALL stop in-flight work and background processes the application started, complete pending settings writes, and exit with code 0, waiting at most 5 seconds for this.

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

### Requirement: Single instance
Only one instance SHALL run per user session. A second launch SHALL activate the running instance and exit.

#### Scenario: Second launch
- **WHEN** an instance is running and the user launches the application again
- **THEN** the running instance shows and focuses its main window and the second process exits with code 0

#### Scenario: Stale instance marker
- **WHEN** a previous instance crashed and left its instance marker behind
- **THEN** a new launch starts normally as the first instance

### Requirement: Log files
The application SHALL write logs to a `logs` directory inside the platform data directory, rotate them daily and keep at most 7 files. Logs MUST NOT contain message text, prompts, attachment contents, API keys or `Authorization` headers.

#### Scenario: Log location
- **WHEN** the application runs
- **THEN** a log file exists in `<platform data dir>/logs/`

#### Scenario: Rotation
- **WHEN** more than 7 daily log files would exist
- **THEN** the oldest files are deleted so at most 7 remain

#### Scenario: Redacted value
- **WHEN** a value wrapped as redacted is logged
- **THEN** the log line shows `<redacted>` instead of the value

### Requirement: Window theme
Windows SHALL use the theme chosen in the theme setting. Changing the setting SHALL apply immediately to open windows. With `system`, the application SHALL pick up an OS light/dark switch at the latest when a window opens or gains focus, without a polling timer while no window is open.

#### Scenario: Explicit theme
- **WHEN** the user picks `dark` in the theme picker
- **THEN** the open main window switches to the dark theme immediately, whatever the OS mode

#### Scenario: Follow the OS
- **WHEN** the theme setting is `system` and the user switches the OS to dark mode, then focuses or opens the main window
- **THEN** the window uses the dark theme

### Requirement: Footprint targets
The release build's footprint SHALL be measurable on demand with `cargo xtask footprint` on every supported platform against the targets in `footprint-targets.md`: resident memory (RSS) ~80 MB with the main window open and ~50 MB with no window open, 10 s after reaching that state; ~0% CPU when nothing on screen changes.

#### Scenario: Binary size
- **WHEN** the footprint tool runs against a release binary
- **THEN** it reports no binary size and compares no size against a target

#### Scenario: Memory with window open
- **WHEN** the main window has been open and untouched for 10 seconds
- **THEN** the footprint tool reports resident memory against the ~80 MB target

#### Scenario: Memory with no window
- **WHEN** the footprint tool has closed the main window through the single-instance `close-window` request, which keeps the process running on every platform, and 10 seconds have passed
- **THEN** the footprint tool reports resident memory against the ~50 MB target

#### Scenario: Idle CPU
- **WHEN** the application runs for 60 seconds with no user input and no changing content on screen
- **THEN** the footprint tool reports average CPU usage against the ~0% target (warning at 0.5% of one core or more)

### Requirement: Footprint targets are advisory
A missed footprint target SHALL be a warning, recorded in `docs/footprint.md`, and never fail a test or build. CI and release builds SHALL NOT measure the footprint.

#### Scenario: Target missed
- **WHEN** a measurement misses its target
- **THEN** the footprint tool prints a warning and still exits with code 0

#### Scenario: CI build
- **WHEN** CI or the release workflow builds the app or its installers
- **THEN** no size or footprint is measured or reported

### Requirement: Rendering fallback
The application SHALL fall back to software rendering when hardware-accelerated rendering cannot be initialized.

#### Scenario: No GPU context
- **WHEN** the accelerated renderer fails to initialize
- **THEN** the main window is shown using software rendering and a warning is logged

### Requirement: About window
About SHALL open a small window titled "About Parley" with the app name, version, license, third-party licenses and a Close button. Opening it SHALL NOT open or focus the main window. On macOS "About Parley" in the app menu SHALL open it.

#### Scenario: Open About
- **WHEN** the user presses About
- **THEN** the About window opens, or comes to the front if already open

#### Scenario: Close About
- **WHEN** the user presses Close in the About window while another window is open
- **THEN** only the About window closes

### Requirement: Closing returns to the app used before
On macOS, closing a window that was shown while another app was in front SHALL bring that app back to front instead of another window of Parley, unless the user has used another window of Parley or another app since.

#### Scenario: About from the menu bar
- **WHEN** the main window is open behind another app, and the user opens About from the menu bar and closes it
- **THEN** the other app is in front again and the main window stays behind it

#### Scenario: Another window was used
- **WHEN** the user clicks the main window before closing About
- **THEN** the main window is in front after About closes

### Requirement: Window geometry persists
The application SHALL restore the main window's last size and, where the platform lets clients position windows, its last position. On macOS and Windows a saved position that is not on any connected monitor SHALL be ignored and the window centered; on Linux X11 the window manager places such a window. The size SHALL never be below 720×480 logical pixels.

#### Scenario: Restore after restart
- **WHEN** the user resizes and moves the window, quits and launches again on macOS, Windows or Linux X11
- **THEN** the window opens with the previous size and position

#### Scenario: Monitor removed
- **WHEN** the saved position lies on a monitor that is no longer connected, on macOS or Windows
- **THEN** the window opens centered with the saved size

#### Scenario: Wayland
- **WHEN** the application starts on a Wayland session
- **THEN** the saved size is restored and the compositor places the window

### Requirement: Background launch
When the environment variable `PARLEY_BACKGROUND` is `1`, the application SHALL open its windows without keeping keyboard focus: on macOS and Windows it SHALL return focus to the previously active application; on Linux it SHALL NOT request focus. Activation by a second launch SHALL NOT take focus either.

#### Scenario: Automated run
- **WHEN** the application is started with `PARLEY_BACKGROUND=1` from a terminal on macOS or Windows
- **THEN** the main window is visible and the terminal keeps keyboard focus

#### Scenario: Variable unset
- **WHEN** `PARLEY_BACKGROUND` is unset or not `1`
- **THEN** the main window opens focused

### Requirement: Work continues without a window
Work in flight, such as a streaming reply or a running background process, SHALL continue while the main window is closed and the application keeps running, and its result SHALL be visible when the window reopens.

#### Scenario: Reply streams while closed
- **WHEN** a reply is streaming and the user closes the main window, which keeps the application running
- **THEN** the reply keeps streaming and is complete in the chat when the user reopens the window after it finished

### Requirement: Windows app icon
On Windows, `parley.exe` SHALL embed the app icon in every packaged size and version info naming the app "Parley - AI Chat". Every app window SHALL show the app icon in its title bar and taskbar button, at the sizes for the window's display scale.

#### Scenario: Shortcut to the exe
- **WHEN** a shortcut points at `parley.exe` (a pinned taskbar item, Explorer)
- **THEN** it shows the app icon, and the file's properties name "Parley - AI Chat"

#### Scenario: Window icons
- **WHEN** an app window opens, or moves to a display with another scale
- **THEN** its title bar and taskbar button show the app icon at that display's icon sizes
