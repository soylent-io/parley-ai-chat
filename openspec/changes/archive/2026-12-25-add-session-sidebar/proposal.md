# Proposal

## Why

Users keep many chats and need to find, continue and tidy them. The maintainer's requirement: session (chat) history on the left; archive or delete a session.

## What Changes

- Fill the sidebar from change 1's shell with active sessions, most recently active first, grouped Today, Yesterday, Previous 7 days, Older.
- Add New chat (button and Cmd/Ctrl-N); at most one empty session exists at a time.
- Selecting a session opens it in the chat pane; until change 8 the pane shows only the session title.
- Add inline rename, and per-row Archive and Delete actions (hover button and right-click menu); Delete asks for confirmation.
- Add an Archived view to browse, unarchive and delete archived sessions.
- Add keyboard navigation and an empty state.
- Load sessions page by page while scrolling.
- Store operations come from change 4; layout and themes follow `openspec/references/architecture.md` and change 1.

## Capabilities

### New Capabilities
- `session-sidebar`: the session list, its grouping, selection, creation, rename, archive/unarchive, delete with confirmation, archived view, keyboard use and paging.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: pure functions for date grouping and selection-after-removal; small store queries (session for a new chat, one row, archived count).
- `parley-app`: `src/sidebar.rs` (state), `src/ui/sidebar.rs` (list, rows, row menu, archived view), `src/ui/confirm.rs` (confirmation dialog, reused later), `App::sidebar().selected()` and the `SessionOpened(Option<id>)` message for change 8, keyboard shortcuts.
- New dependency `jiff` for local calendar days: the standard library has no time zones.
