# session-sidebar Delta

## ADDED Requirements

### Requirement: Pinned chats
The user SHALL be able to pin and unpin active sessions. Pinned sessions SHALL be listed at the top of the list, above all groups and only there, most recently active first, and be marked with a pin icon. An unpinned session SHALL return to its place by last activity.

#### Scenario: Pin
- **WHEN** the user pins a session under Older
- **THEN** it moves from Older to the top of the list and shows the pin icon

#### Scenario: Unpin
- **WHEN** the user unpins a session
- **THEN** it is back in its place by last activity and no longer shows the pin icon

#### Scenario: Next session after the pinned ones
- **WHEN** the last pinned session is selected and the user presses the next-session shortcut
- **THEN** the first session below the pinned ones is selected and opened

## MODIFIED Requirements

### Requirement: Session list
The sidebar SHALL list active sessions that are not pinned, most recently active first, under the headers Today, Yesterday, Previous 7 days and Older by local date. Groups without sessions MUST NOT be shown. Untitled sessions SHALL show "New chat".

#### Scenario: Grouping
- **WHEN** one session was last active today, one yesterday, one 4 days ago and one 30 days ago
- **THEN** each appears under Today, Yesterday, Previous 7 days and Older respectively, in that order

#### Scenario: Activity moves a session up
- **WHEN** a message is added to a session under Older
- **THEN** that session moves to the top of Today

### Requirement: New chat
The user SHALL be able to start a new chat with a New chat button and with Cmd-N on macOS or Ctrl-N on Windows and Linux. If an active session without messages exists, New chat MUST select it instead of creating another.

#### Scenario: Create
- **WHEN** no empty session exists and the user presses New chat
- **THEN** a new session titled "New chat" appears at the top, below pinned sessions, and is selected and in view

#### Scenario: Reuse empty chat
- **WHEN** an empty session exists and the user presses Cmd/Ctrl-N
- **THEN** that session is selected and no new session is created

### Requirement: Select session
Clicking a session SHALL select it and open it in the chat pane. At startup the most recently active session, pinned or not, SHALL be selected and, in an open window, in view.

#### Scenario: Open
- **WHEN** the user clicks a session
- **THEN** it is highlighted and the chat pane shows that session

#### Scenario: Startup with a pinned session
- **WHEN** the app starts and a session that is not pinned was active after all pinned ones
- **THEN** that session is selected

### Requirement: Row actions
Each session row SHALL offer its actions through a button shown on hover and through a right-click menu (also Ctrl-click on macOS): Pin or Unpin, Rename, Archive and Delete for active sessions; Unarchive and Delete for archived sessions; and for both Export as Markdown, JSON and PDF.

#### Scenario: Right-click menu
- **WHEN** the user right-clicks an active session that is not pinned
- **THEN** a menu with Pin, Rename, Archive, the exports and Delete opens

#### Scenario: Menu of a pinned session
- **WHEN** the user right-clicks a pinned session
- **THEN** the menu offers Unpin instead of Pin

### Requirement: Archived view
The sidebar SHALL offer an Archived view listing archived sessions, most recently archived first, with their count on the entry point. From it the user SHALL be able to open, unarchive and delete sessions.

#### Scenario: Unarchive
- **WHEN** the user unarchives a session in the Archived view
- **THEN** it leaves the Archived view and appears in the active list by its last activity, among the pinned ones if it was pinned before

#### Scenario: Open archived
- **WHEN** the user clicks an archived session
- **THEN** it opens in the chat pane
