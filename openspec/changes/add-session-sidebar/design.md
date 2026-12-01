# Design

## Context

Change 1 provides the window with a sidebar and a chat pane; change 4 provides `Store` with paged `list_sessions`, rename, archive, unarchive and delete (including attachment GC). Change 8 replaces the chat pane placeholder and moves sessions to the top when messages are added. Requirements are in `specs/session-sidebar/spec.md`.

## Goals / Non-Goals

**Goals:**
- Smooth with thousands of sessions; memory near the target in `openspec/config.yaml`.
- Every state transition in `update()`, unit-tested without a window.

**Non-Goals:**
- Search (change 14), pinning, folders, multi-select, drag to reorder.
- Resizable or collapsible sidebar (fixed width from change 1).
- Undo for delete (the confirmation is the safeguard; archive is the reversible option).

## Decisions

### View model
The app keeps `SidebarState { mode: Active | Archived, rows: Vec<SessionSummary>, cursor, loading, end_reached, selected: Option<SessionId>, renaming: Option<(SessionId, String)>, menu: Option<SessionId>, confirm_delete: Option<SessionId> }`. The view flattens rows into group headers and session rows inside one `scrollable`; rows are wrapped in `lazy` keyed by id, title, selection and hover so unchanged rows are not rebuilt.

### Grouping
Pure `group_for(updated_at, now, tz) -> Group` in `parley-core`: Today and Yesterday by local calendar day; Previous 7 days = 2–7 local days ago; Older otherwise. Empty groups are not shown. The archived view is a flat list ordered by archive time, newest first (no groups). Tests use a fake clock and fixed time zones, including midnight and DST boundaries.

### Paging
Pages of 50 via change 4's keyset cursor. When the scroll position is within 10 rows of the end and `!end_reached`, the next page loads. A session changed elsewhere (rename here, activity from change 8) is updated or moved in place in the loaded rows; no reload.

### New chat
New chat (button at the top of the sidebar, Cmd on macOS / Ctrl elsewhere + N) selects the existing empty active session (`has_messages == false`) if there is one, otherwise creates one; either way it is moved to the top and selected. This keeps at most one empty session without deleting anything behind the user's back. Alternative: an unsaved draft persisted on first send — rejected here, it cannot be exercised before change 8 and complicates selection.

### Selection
Clicking a row selects it and emits `SessionOpened(id)`; change 8 handles it. Until then the chat pane shows the title (or "New chat"). At startup the most recently active session is selected; with none, the sidebar shows the empty state ("No chats yet" + New chat). After archive or delete of the selected session, selection moves to the next row below, else the one above, else the empty state (pure `next_selection` function).

### Row actions
iced has no native context menu. Each row shows a "⋯" button on hover (`mouse_area` enter/exit); the button and a right-click on the row (`mouse_area::on_right_press`; on macOS Ctrl-click is treated the same) open one small overlay menu drawn with `stack`: Rename, Archive, Delete for active rows; Unarchive, Delete for archived rows. Esc or a click outside closes it.

### Rename
Double-click a title, the Rename menu item or F2 replaces the title with a focused `text_input`. Enter or focus loss saves the trimmed text (max 200 chars); empty text or Esc cancels. The store keeps `updated_at` (change 4), so the row stays in place.

### Delete confirmation
A modal dialog (`stack` over the window with a dimmed backdrop): "Delete “<title>”?" with "This permanently deletes the chat and its attachments." and Cancel / Delete. Cancel has initial focus; Esc cancels; Delete is styled destructive. Archive needs no confirmation.

### Archived view
A footer entry "Archived (N)" switches the list to archived mode with a back arrow header. Selecting an archived session opens it in the chat pane like an active one (whether sending to it unarchives it is decided in change 8). Unarchive returns it to the active list in its activity position.

### Keyboard
Shortcuts are handled in a keyboard subscription and mapped by a pure `shortcut(key, modifiers, platform) -> Option<Action>` function:

| Action | macOS | Windows / Linux |
|---|---|---|
| New chat | Cmd-N | Ctrl-N |
| Previous / next session | Cmd-Option-↑ / ↓ | Ctrl-Alt-↑ / ↓ |
| Rename selected | F2 | F2 |
| Archive selected | Cmd-Shift-A | Ctrl-Shift-A |
| Delete selected (asks) | Cmd-Backspace | Ctrl-Delete |
| Confirm / cancel dialog | Enter / Esc | Enter / Esc |

Modifier shortcuts work while a text field (e.g. the composer) has focus; plain arrow keys are left to text fields. Previous/next stop at the ends and load the next page when needed.

### Platforms
Differences are limited to the modifier key, the delete key and Ctrl-click on macOS (table above). With the window closed in Dock mode (change 3), Cmd-N is out of scope here.

## Risks / Trade-offs

- [Overlay menu and modal built from `stack` may not trap focus] → while the dialog is open, `update()` ignores sidebar and shortcut messages other than confirm/cancel.
- [Cmd/Ctrl-Option/Alt-arrow can clash with OS or window-manager shortcuts on Linux] → the sidebar is fully usable by mouse; shortcuts are listed in docs.
- [Large loaded lists] → `lazy` rows and 50-row pages; measured with 5,000 sessions.
