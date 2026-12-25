## ADDED Requirements

### Requirement: Windows app icon
On Windows, `parley.exe` SHALL embed the app icon in every packaged size and version info naming the app "Parley - AI Chat". Every app window SHALL show the app icon in its title bar and taskbar button, at the sizes for the window's display scale.

#### Scenario: Shortcut to the exe
- **WHEN** a shortcut points at `parley.exe` (a pinned taskbar item, Explorer)
- **THEN** it shows the app icon, and the file's properties name "Parley - AI Chat"

#### Scenario: Window icons
- **WHEN** an app window opens, or moves to a display with another scale
- **THEN** its title bar and taskbar button show the app icon at that display's icon sizes
