# Spec Delta

## MODIFIED Requirements

### Requirement: Launch shows the main window
The application SHALL open its main window when launched by the user, on macOS, Windows and Linux. The main window SHALL show a fixed-width sidebar on the left and a chat pane on the right.

#### Scenario: First launch
- **WHEN** the user launches the application and no instance is running
- **THEN** the main window is shown and focused within 2 seconds on reference hardware, with the sidebar on the left and the chat pane's empty state on the right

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

### Requirement: Footprint targets
The release build's footprint (resident memory, idle CPU) SHALL be measurable on demand with `cargo xtask footprint` against the targets in `footprint-targets.md` on every supported platform: resident memory (RSS) ~80 MB with the main window open and ~50 MB with no window open, measured 10 s after reaching that state; ~0% CPU when nothing on screen changes. The targets are desired values, not hard limits: a miss is a warning, recorded in `docs/footprint.md`, and never fails a test or build. CI and release builds SHALL NOT measure the footprint.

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

#### Scenario: Target missed
- **WHEN** a measurement misses its target
- **THEN** the footprint tool prints a warning and still exits with code 0

#### Scenario: CI build
- **WHEN** CI or the release workflow builds the app or its installers
- **THEN** no size or footprint is measured or reported

## ADDED Requirements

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
