# Proposal

## Why

Chats are local-only and must survive restarts and crashes. The sidebar (change 7), chat view (change 8) and attachments (change 9) all need one durable, tested store for sessions, messages and attachment files before any UI is built on it.

## What Changes

- Add a SQLite store in `parley-core` for the domain model in `openspec/references/architecture.md` (Domain model): sessions, messages, attachments and message–attachment links.
- Add versioned, embedded migrations; refuse to open a database with a newer schema.
- Add an async `Store` handle whose calls run in order on the store's own thread (architecture: Threads and data flow).
- Add session CRUD, listing (active / archived, paged), rename, archive, unarchive and delete.
- Add message append and update (for streaming flushes) and ordered message loading.
- Add a content-addressed attachment file store under `<data dir>/attachments/` with garbage collection when a session is deleted.
- Mark messages left `Streaming` by a crash as `Stopped` on startup.
- No UI.

## Capabilities

### New Capabilities
- `session-store`: durable storage of sessions, messages and attachments, schema migrations, archive/delete semantics, attachment file lifecycle and crash recovery.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: `store` module (schema, migrations, `Store` handle, queries), `attachments` module (file store, GC), domain types gain (de)serialization.
- `parley-app`: opens the store at startup in the data dir from change 1 and shows a blocking error if it cannot.
- New dependencies: `rusqlite` (`bundled`), `uuid`, `sha2`, `serde_json`; `tempfile` (dev).
