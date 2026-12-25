# Tasks

## 1. Schema and migrations

- [x] 1.1 Add `rusqlite` (bundled), the migration runner (`PRAGMA user_version`, one transaction per file) and `0001_init.sql` per design.md; verify a test opens a fresh `:memory:` DB, reaches the latest version and has the tables, indexes and `foreign_keys=ON`
- [x] 1.2 Refuse a newer schema version with `StoreError::NewerSchema`; verify a test with a temp file at a higher `user_version` expects the error and an unchanged file (same bytes)
- [x] 1.3 Add the migration test harness that applies all migrations from every earlier version (empty at first, ready for change 14); verify it runs in `cargo test`

## 2. Domain types and store API

- [x] 2.1 Add serde (de)serialization for `Session`, `Message`, `MessagePart`, `MessageStatus`, `Usage`, `Attachment`, `AttachmentKind`; verify round-trip unit tests including a thinking part with `signature`, the reserved `Tool` role with `ToolUse`/`ToolResult` parts, and a `Failed` status with error text
- [x] 2.2 Implement `StoreInner` session operations (create, get, rename, update settings, archive, unarchive, delete row) with an injected `Clock`; verify unit tests per scenario in `specs/session-store/spec.md` (rename and archive keep `updated_at`)
- [x] 2.3 Implement `list_sessions` with keyset paging for active and archived, `has_messages` included; verify unit tests paging 120 sessions in pages of 50 with equal timestamps, and stability when a session is touched between pages
- [x] 2.4 Implement message append (seq assignment, `updated_at` bump), `update_message` (parts, status, usage; bumps `updated_at` only when leaving `Streaming`) and ordered `list_messages` with attachment ids; verify unit tests for ordering, bump rules and `NotFound`
- [x] 2.5 Add the async `Store` handle (`Clone`, calls run in order on its own thread) wrapping `StoreInner`; verify a tokio test running concurrent appends to two sessions gets consistent `seq` values
- [x] 2.6 Document the store API and its ordering/`updated_at` rules in rustdoc; verify `cargo doc -p parley-core` builds without warnings

## 3. Attachment files and GC

- [x] 3.1 Implement `add_attachment` (SHA-256, temp file + rename, dedup by hash, row insert) and `attachment_path`; verify tempdir tests that the same bytes added twice give two rows and one file
- [x] 3.2 Implement `delete_session` with orphan-row and orphan-file removal after commit; verify tempdir tests: shared file kept while another session references it, removed with the last reference, no file removed when the transaction fails (injected failure)
- [x] 3.3 Implement the startup sweep (temp files, unreferenced files, unlinked rows older than 24 h) and log-and-continue on file removal errors; verify tempdir tests for each case using a fake clock and a directory in the file's place to simulate a removal failure (portable, also as root)

## 4. Startup and crash recovery

- [x] 4.1 Implement `Store::open(data_dir)` (create dirs, PRAGMAs, migrate, `Streaming` → `Stopped`, sweep); verify a test that writes a streaming message, reopens and reads it as `Stopped` with its text
- [x] 4.2 Open the store in `parley-app` at startup and show a blocking error with the path when it fails (e.g. newer schema); verify an `update()` unit test with a fake opener returning an error
- [x] 4.3 Assert no message text, title or file name appears in logs; verify a test capturing `tracing` output across create, append, delete and sweep
- [x] 4.4 Document where chats and attachments are stored per platform in `docs/data.md`; verify paths match the data dir code from change 1
