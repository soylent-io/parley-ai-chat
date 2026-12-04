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
Database `<data dir>/parley.sqlite3`, attachments `<data dir>/attachments/<sha256>` (lowercase hex, no extension). One `rusqlite::Connection` behind `Arc<Mutex<_>>`; `Store` is `Clone` and each method is `async`, running its closure on `spawn_blocking`. PRAGMAs: `journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`. A synchronous inner API (`StoreInner`) is what tests exercise against `:memory:`. Alternative: a connection pool (`r2d2`) — rejected, one writer and small queries do not need it.

### Schema (`0001_init.sql`)
- `sessions(id TEXT PK, title TEXT NULL, created_at, updated_at, archived_at NULL, endpoint_id NULL, model NULL, system_prompt NULL)`; index `(archived_at, updated_at DESC, id)`.
- `messages(id TEXT PK, session_id → sessions ON DELETE CASCADE, seq INTEGER, role, parts TEXT /*JSON*/, status, error NULL, input_tokens NULL, output_tokens NULL, model NULL, created_at)`; unique `(session_id, seq)`.
- `attachments(id TEXT PK, sha256, file_name, media_type, byte_size, kind, created_at)`; index on `sha256`.
- `message_attachments(message_id → messages ON DELETE CASCADE, attachment_id → attachments, position, PK(message_id, attachment_id))`.

Timestamps are UTC unix milliseconds from an injected `Clock`; ids are UUID v7 (time-ordered). `title NULL` means untitled (UI shows "New chat"). Enums are stored as lowercase text.

### Message parts as JSON
`parts` is a serde-tagged array: `{"type":"text","text":…}`, `{"type":"thinking","text":…,"signature":…?}`, and the reserved `{"type":"tool_use","id","name","input"}` and `{"type":"tool_result","tool_use_id","content","is_error"}`. `role` includes the reserved `tool`. The tool variants are defined and round-trip-tested here but unused until change 17, which only adds optional fields; this keeps change 17 free of a migration and the enums stable for older builds. Both wire protocols map into these parts in the provider crate; protocol-specific extras (e.g. the Anthropic thinking `signature`, needed to resend thinking blocks) live in optional fields, so new extras need no migration. Usage is stored as input/output tokens, both nullable (OpenAI-compatible servers such as Ollama may omit usage).

### Ordering and `updated_at`
Messages are ordered by `seq` (max + 1 per session, assigned in the insert transaction). `updated_at` moves on message append and on the final update of a message (status leaves `Streaming`), not on rename, archive or settings changes, so the sidebar order reflects chat activity.

### Listing
`list_sessions(filter: Active | Archived, after: Option<Cursor>, limit)` uses keyset paging on `(updated_at, id)` for active and `(archived_at, id)` for archived, both descending. Each `SessionSummary` carries `has_messages` (for change 7's "reuse the empty new chat"). Offset paging rejected: unstable when sessions move while scrolling.

### Migrations
Numbered SQL files embedded with `include_str!`, version in `PRAGMA user_version`, each applied in its own transaction. Opening a database whose version is newer than the app knows fails with `StoreError::NewerSchema` and leaves the file untouched.

### Attachment files and GC
- `add_attachment(bytes | path, file_name, media_type)`: hash with SHA-256, write to `attachments/.tmp-<uuid>` then rename to `<sha256>` (atomic on all platforms; if the target already exists the temp file is discarded), then insert the `attachments` row. Attachment rows are per use (own file name), files are shared by hash.
- `delete_session`: one transaction deletes the session (cascade removes messages and links), deletes `attachments` rows no longer linked to any message, and collects hashes no longer referenced by any row. Files are removed after commit. All of this runs while holding the connection mutex, so a concurrent `add_attachment` of the same hash cannot race it.
- Startup sweep (in `Store::open`, before the handle is returned): delete `.tmp-*` files, files whose hash has no row, and unlinked attachment rows older than 24 h (rows added for a message that was never sent). A crash between commit and file removal is cleaned here.
- File removal failures are logged (hash only) and retried by the next sweep. On Windows a file opened by another program cannot be deleted; this path covers it.

### Crash recovery
`Store::open` runs `UPDATE messages SET status='stopped' WHERE status='streaming'` and returns the count (logged). Change 8 flushes streaming messages every few seconds via `update_message`, so the last flushed text is kept.

### Errors and logging
`StoreError { Sqlite, Io, NewerSchema{found, supported}, NotFound }`. Logs contain ids, counts and hashes only, never titles, message text or file names.

### Platforms
Paths come from change 1's data dir (`~/Library/Application Support/io.soylent.parley`, `%APPDATA%\soylent\parley\data`, `$XDG_DATA_HOME/parley`). SQLite and the store behave the same on all three; the only difference is the Windows file-deletion case above.

## Risks / Trade-offs

- [Long transactions block the single connection] → all queries are indexed and paged; delete of a huge session is one short transaction plus file removal outside SQL.
- [JSON parts are opaque to SQL] → change 14 extracts text with `json_each`; nothing else queries parts.
- [Disk full during a streaming flush] → the error is surfaced to the caller; the in-memory message is kept by the UI and retried on the next flush.
