# session-sidebar Specification

## Purpose

Shows the user's chat history on the left so they can start, find, open, rename, archive and delete chats.

## Requirements

### Requirement: Session list
The sidebar SHALL list active sessions that are not pinned, most recently active first, under the headers Today, Yesterday, Previous 7 days and Older by local date. Groups without sessions MUST NOT be shown. Untitled sessions SHALL show "New chat".

#### Scenario: Grouping
- **WHEN** one session was last active today, one yesterday, one 4 days ago and one 30 days ago
- **THEN** each appears under Today, Yesterday, Previous 7 days and Older respectively, in that order

#### Scenario: Activity moves a session up
- **WHEN** a message is added to a session under Older
- **THEN** that session moves to the top of Today

### Requirement: Paged loading
The sidebar SHALL load sessions in pages as the user scrolls, so that thousands of sessions do not slow startup.

#### Scenario: Scroll loads more
- **WHEN** 500 sessions exist and the user scrolls toward the end of the loaded rows
- **THEN** the next sessions are appended in order without duplicates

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

### Requirement: Rename
The user SHALL be able to rename a session inline by double-clicking its title, choosing Rename or pressing F2. Enter or leaving the field saves; Esc or an empty name cancels. Renaming MUST NOT change the session's position.

#### Scenario: Rename saved
- **WHEN** the user renames "New chat" to "Trip plan" and presses Enter
- **THEN** the row shows "Trip plan" in the same position

#### Scenario: Rename cancelled
- **WHEN** the user clears the title and presses Enter
- **THEN** the previous title is kept

### Requirement: Row actions
Each session row SHALL offer its actions through a button shown on hover and through a right-click menu (also Ctrl-click on macOS): Pin or Unpin, Rename, Archive and Delete for active sessions; Unarchive and Delete for archived sessions; and for both Export as Markdown, JSON and PDF.

#### Scenario: Right-click menu
- **WHEN** the user right-clicks an active session that is not pinned
- **THEN** a menu with Pin, Rename, Archive, the exports and Delete opens

#### Scenario: Menu of a pinned session
- **WHEN** the user right-clicks a pinned session
- **THEN** the menu offers Unpin instead of Pin

### Requirement: Archive
Archiving SHALL remove the session from the list without confirmation and keep it in the Archived view. If it was selected, the next session below (or above, if none) SHALL be selected.

#### Scenario: Archive selected session
- **WHEN** the user archives the selected session
- **THEN** it disappears from the list, the session below it is selected, and it is listed in the Archived view

### Requirement: Delete with confirmation
Deleting SHALL ask for confirmation naming the session and stating that the chat and its attachments are removed permanently. Cancel MUST be the default choice: pressing Enter at once cancels. Only on confirmation SHALL the session be deleted.

#### Scenario: Confirmed delete
- **WHEN** the user chooses Delete and confirms
- **THEN** the session is removed permanently and the selection moves to a neighbouring session

#### Scenario: Cancelled delete
- **WHEN** the user chooses Delete and presses Esc
- **THEN** the dialog closes and the session is unchanged

### Requirement: Archived view
The sidebar SHALL offer an Archived view listing archived sessions, most recently archived first, with their count on the entry point. From it the user SHALL be able to open, unarchive and delete sessions.

#### Scenario: Unarchive
- **WHEN** the user unarchives a session in the Archived view
- **THEN** it leaves the Archived view and appears in the active list by its last activity, among the pinned ones if it was pinned before

#### Scenario: Open archived
- **WHEN** the user clicks an archived session
- **THEN** it opens in the chat pane

### Requirement: Keyboard navigation
The sidebar SHALL support: previous/next session (Cmd-Option-↑/↓ on macOS, Ctrl-Alt-↑/↓ elsewhere), rename (F2), archive (Cmd/Ctrl-Shift-A) and delete with confirmation (Cmd-Backspace on macOS, Ctrl-Delete elsewhere). These shortcuts MUST work while the message composer has focus.

#### Scenario: Next session
- **WHEN** the second session is selected and the user presses the next-session shortcut
- **THEN** the third session is selected and opened

### Requirement: Empty state
With no active sessions the sidebar SHALL show "No chats yet" and a New chat button.

#### Scenario: First launch
- **WHEN** the app starts with an empty database
- **THEN** the sidebar shows "No chats yet" and New chat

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
