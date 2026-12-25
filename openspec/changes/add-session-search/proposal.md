# Proposal

## Why

With hundreds of chats, scrolling the sidebar is not enough to find "that conversation about X". Users need to search titles and message text.

## What Changes

- Add an SQLite FTS5 index over message text (user and assistant text, not thinking), kept current by triggers, built for existing data by a migration. Titles are read directly.
- Add a search field at the top of the sidebar (Cmd/Ctrl-K focuses it).
- Show results instead of the session list: one row per session with title, a snippet with the match highlighted, date and an Archived badge.
- Opening a result selects the session and scrolls the chat to the matching message (needs the chat view from change 8).
- Store and sidebar from changes 4 and 7; FTS5 per `openspec/references/architecture.md` (Stack).

## Capabilities

### New Capabilities
- `session-search`: full-text search over sessions and messages, the search UI in the sidebar and opening results at the match.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: migration `0003_search.sql` (FTS5 table, triggers, backfill), `search` module: words, matching, ranking and excerpts.
- `parley-app`: search field and results in `src/ui/sidebar.rs`; the message `MatchOpened` opens a session at a message, handled in the chat view.
- No new dependencies (`rusqlite` bundled includes FTS5).
