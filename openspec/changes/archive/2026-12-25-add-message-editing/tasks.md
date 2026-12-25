# Tasks

## 1. Planning and store

- [x] 1.1 Add `chat::plan_edit` (first message to delete, count of deleted messages to confirm when a later user message exists, refuse while a reply is active); verify table-driven unit tests for last, middle and first message and unchanged text
- [x] 1.2 Add `chat::plan_regenerate` (everything after the last user message, last message `Complete`/`Stopped`/`Failed`, refuse while a reply is active); verify unit tests for each status and position
- [x] 1.3 Extend `begin_turn` so that it updates a message and deletes later messages in one transaction, then runs attachment GC; verify in-memory SQLite tests incl. an attachment referenced only by a deleted message and one still referenced elsewhere

## 2. UI

- [x] 2.1 Add Edit on user messages with the inline editor (composer key bindings, removable chips, Cancel/Esc, "Save & send", one edit at a time); verify `iced_test` tests for open, cancel and switching edits
- [x] 2.2 Add the confirmation overlay (the app's `Confirm` dialog) with the count; verify `update()` tests for confirm and cancel
- [x] 2.3 Execute plans and start the reply via the change 8 send path (change 9 adds its capability check there); verify `update()` tests with a fake `ChatProtocol` asserting the request history after edit and regenerate
- [x] 2.4 Add Regenerate on the last assistant message; verify `iced_test` tests that it shows only on the last complete/stopped reply and is hidden while a reply is active

## 3. Docs

- [x] 3.1 Document edit, regenerate and the no-branching rule in `docs/chat.md`; verify that each step has a test in `chat/tests/editing.rs`
- [ ] 3.2 Walk through "Edit and regenerate" in `docs/chat.md` by hand in the running app (maintainer)
