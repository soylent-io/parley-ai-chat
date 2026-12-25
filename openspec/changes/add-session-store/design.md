# Design

## Context

Stack, threads and the domain model are in `openspec/references/architecture.md`. Change 1 provides the platform data dir and settings. This change is consumed by changes 7 (sidebar), 8 (chat view), 9 (attachments) and 14 (search, adds an FTS migration). Requirements are in `specs/session-store/spec.md`.

## Goals / Non-Goals

**Goals:**
- No UI-thread blocking: every store call is async.
- A crash loses at most the last few seconds of a streaming reply and never corrupts the database.
- Attachment files never leak (no orphans after delete) and are never deleted while referenced.

**Non-Goals:**
- Full-text search (change 14), message editing/branching (change 13), export (change 10), tool-call behavior (change 17, M4).
- Sync, encryption at rest, multiple databases or profiles.

## Decisions

### Files and connection
Database `<data dir>/parley.sqlite3`, attachments `<data dir>/attachments/<sha256>` (lowercase hex, no extension). One `rusqlite::Connection` owned by a thread named `store`; `Store` is a `Clone` handle that sends it calls through a channel. Calls run in the order the methods are called, even if the returned future is dropped, so a late partial save cannot overwrite a finished message, and `close()` waits for everything called before. Alternative: `spawn_blocking` with a mutex (the original plan) — rejected, it runs calls in no particular order and leaves nothing to wait for on Quit. PRAGMAs: `journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`, `checkpoint_fullfsync=ON` (macOS: checkpoints reach the disk, not only its cache), `secure_delete=ON`. A synchronous inner API (`StoreInner`) is what tests exercise, against a temp dir (the store needs one for attachments anyway); migration tests use `:memory:`. Writes use immediate transactions. Alternative: a connection pool (`r2d2`) — rejected, one writer and small queries do not need it.

### One process at a time
`Store::open` locks `<data dir>/parley.lock` (`File::try_lock`) for as long as the store is open. Recovery, sweep and migration are only safe alone, and the single-instance check does not guarantee that: it is released early on Quit, and a failed check only logs. Opening waits up to 10 s for an instance that is quitting, then fails with `StoreError::InUse`. File systems without locks are used unlocked.

### Privacy
On Unix the database is created with mode 0600 (its WAL copies that; `tempfile` does the same for attachments), as the data dir may be readable by others. `secure_delete=ON` and a truncating checkpoint after `delete_session` remove deleted text from the files; the checkpoint also makes the delete durable before attachment files are removed. If it fails or another reader blocks it (it does not wait), the files stay until the next sweep, which checkpoints first too.

### Schema (`0001_init.sql`)
- `sessions(id TEXT PK, title TEXT NULL, created_at, updated_at, archived_at NULL, endpoint_id NULL, model NULL, system_prompt NULL)`; partial indexes `(updated_at DESC, id DESC)` for active and `(archived_at DESC, id DESC)` for archived sessions, one per listing order.
- `messages(id TEXT PK, session_id → sessions ON DELETE CASCADE, seq INTEGER, role, parts TEXT /*JSON*/, status, error NULL, input_tokens NULL, output_tokens NULL, model NULL, created_at)`; unique `(session_id, seq)`; partial index on streaming messages, so startup does not scan every message.
- `attachments(id TEXT PK, sha256, file_name, media_type, byte_size, kind, created_at)`; index on `sha256`.
- `message_attachments(message_id → messages ON DELETE CASCADE, attachment_id → attachments, position, PK(message_id, attachment_id))`; index on `attachment_id`.

Tables are `STRICT`. `endpoint_id` is text: change 5 defines the ids.

Timestamps are UTC unix milliseconds from an injected `Clock`; ids are UUID v7 (time-ordered). `title NULL` means untitled (UI shows "New chat"). Enums are stored as lowercase text.

### Message parts as JSON
`parts` is a serde-tagged array: `{"type":"text","text":…}`, `{"type":"thinking","text":…,"signature":…?}`, and the reserved `{"type":"tool_use","id","name","input"}` and `{"type":"tool_result","tool_use_id","content","is_error"}` with `content` an array of `{"type":"text","text"}` and `{"type":"attachment","id"}` (what change 17 needs). `role` includes the reserved `tool`. The tool variants are defined and round-trip-tested here but unused until change 17, which only adds optional fields; this keeps change 17 free of a migration and the enums stable for older builds. Both wire protocols map into these parts in the provider crate; protocol-specific extras (e.g. the Anthropic thinking `signature`, needed to resend thinking blocks) live in optional fields, so new extras need no migration. Usage is stored as input/output tokens, both nullable (OpenAI-compatible servers such as Ollama may omit usage).

### Ordering and `updated_at`
Messages are ordered by `seq` (max + 1 per session, assigned in the insert transaction). `updated_at` moves on message append and on the final update of a message (status leaves `Streaming`), not on rename, archive or settings changes, so the sidebar order reflects chat activity.

### Listing
`list_sessions(filter: Active | Archived, after: Option<Cursor>, limit)` uses keyset paging on `(updated_at, id)` for active and `(archived_at, id)` for archived, both descending. Each `SessionSummary` carries `has_messages` (for change 7's "reuse the empty new chat"). A page carries the cursor of the next one (`None` at the end), so the UI may move or change listed rows. Offset paging rejected: unstable when sessions move while scrolling.

### Migrations
Numbered SQL files embedded with `include_str!`, version in `PRAGMA user_version`, each applied in its own transaction. Opening a database whose version is newer than the app knows fails with `StoreError::NewerSchema` and leaves the file untouched, including a WAL left by a crash (checkpoint on close is off until the version is accepted). The test harness has one fixture per migration: rows as that version wrote them and a check that they survive.

### Attachment files and GC
- `add_attachment(bytes | path, file_name, media_type, kind)` (the caller classifies, change 9): hash with SHA-256, write to `attachments/.tmp-<uuid>` then rename to `<sha256>` (atomic on all platforms; if the target already exists the temp file is discarded), then insert the `attachments` row. Attachment rows are per use (own file name), files are shared by hash. Images in tool results are also listed in the message's attachments: only those links keep a file. Hashing and copying run on tokio's blocking threads, the rename and insert on the store thread.
- `delete_session`: one transaction deletes the session (cascade removes messages and links), deletes this session's `attachments` rows no longer linked to any message (unlinked rows of others may belong to a message being composed), and collects hashes no longer referenced by any row. Files are removed after commit. All of this runs on the store thread, so a concurrent `add_attachment` of the same hash cannot race it.
- `list_attachments(session)` returns the metadata of a session's attachments; messages only carry ids.
- Startup sweep (in `Store::open`, before the handle is returned): delete `.tmp-*` files, files whose hash has no row, and unlinked attachment rows older than 24 h (rows added for a message that was never sent). A crash between commit and file removal is cleaned here.
- A new database next to an existing `attachments/` (the user moved a damaged or newer database away): the directory and a left-over WAL are first renamed to `<name>.<unix ms>`, or the sweep and SQLite would delete what the old database still needs.
- File removal failures are logged (hash only) and retried by the next sweep. On Windows a file opened by another program cannot be deleted; this path covers it.

### Crash recovery
`Store::open` runs `UPDATE messages SET status='stopped' WHERE status='streaming'` and returns the count (logged). Change 8 flushes streaming messages every few seconds via `update_message`, so the last flushed text is kept.

### Errors and logging
`StoreError { Sqlite, Io, NewerSchema{found, supported}, InUse, NotFound }`. Logs contain ids, counts and hashes only, never titles, message text or file names. Errors do not quote stored values either (e.g. unreadable JSON reports only its position).

### Domain types
`parley_core::domain` holds the types; `Session.settings` groups endpoint, model and system prompt, which are set together. Attachment files are in `store::files` rather than a separate `attachments` module, as only the store uses them.

### Opening in the app
`App::boot` opens the store on a blocking thread, so a migration does not delay the window. Until then `App::chats()` is `Opening`. On failure the main window shows only the error, the database path and Quit; Settings is not reachable. There is no retry: restarting does the same. Once open, the app registers `Store::close` as a shutdown hook (change 3), because exiting does not wait for the store thread. It also checkpoints: a WAL left behind would be replayed over a database file the user puts in its place.

### Platforms
Paths come from change 1's data dir (`~/Library/Application Support/io.soylent.parley`, `%APPDATA%\soylent\parley\data`, `$XDG_DATA_HOME/parley`). SQLite and the store behave the same on all three; the only difference is the Windows file-deletion case above.

## Risks / Trade-offs

- [Long transactions block the single connection] → all queries are indexed, and session lists paged; a session's messages load in one call, as the chat view shows them all; delete of a huge session is one short transaction plus file removal outside SQL.
- [JSON parts are opaque to SQL] → change 14 extracts text with `json_each`; nothing else queries parts.
- [Disk full during a streaming flush] → the error is surfaced to the caller; the in-memory message is kept by the UI and retried on the next flush.
