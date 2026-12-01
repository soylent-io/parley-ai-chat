# Tasks

## 1. Planning and store

- [ ] 1.1 Add `chat::plan_edit` (update, delete ids incl. `Tool` messages, `needs_confirm` when a later user message exists, count of user and assistant messages, refuse while a turn is active); verify table-driven unit tests for last, middle and first message, unchanged text, and a turn with two tool steps
- [ ] 1.2 Add `chat::plan_regenerate` (whole last turn after its user message, last message `Complete`/`Stopped`, refuse while a turn is active); verify unit tests for each status and position and a last turn with tool steps (no orphan `ToolUse`/`ToolResult` remains)
- [ ] 1.3 Add a store call that updates a message and deletes later messages in one transaction, then runs attachment GC; verify in-memory SQLite tests incl. an attachment referenced only by a deleted message and one still referenced elsewhere

## 2. UI

- [ ] 2.1 Add Edit on user messages with the inline editor (composer key bindings, removable chips, Cancel/Esc, "Save & send", one edit at a time); verify `iced_test` tests for open, cancel and switching edits
- [ ] 2.2 Add the confirmation overlay (`stack` + `opaque`) with the count; verify `update()` tests for confirm and cancel
- [ ] 2.3 Execute plans and start the reply via the change 8 send path (capability check included); verify `update()` tests with a fake `ChatProtocol` and `FakeToolRegistry` asserting the request history after edit and regenerate, incl. a regenerated tool turn asking for approval again
- [ ] 2.4 Add Regenerate on the last assistant message; verify `iced_test` tests that it shows only on the last complete/stopped reply and is hidden while a turn is active

## 3. Docs

- [ ] 3.1 Document edit, regenerate and the no-branching rule in `docs/chat.md`; verify each step against the running app
