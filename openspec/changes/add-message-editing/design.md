# Design

## Context

Messages, streaming and request building are from change 8, tool turns (assistant steps with `ToolUse` parts and `Tool` messages) from change 17 (`openspec/references/architecture.md` for the domain model). Attachments on user messages come from change 9; the store and attachment GC from change 4. Requirements are in `specs/message-editing/spec.md`.

## Goals / Non-Goals

**Goals:**
- Fix a message or get a new reply without leaving the session.
- One simple model: the session is always a single list of messages.

**Non-Goals:**
- Branching or keeping earlier reply versions (listed under "Later ideas" in the execution plan).
- Editing assistant messages.
- Undo after an edit or regenerate.
- Adding new attachments while editing (existing ones can be removed).

## Decisions

### Turns
A turn is a user message plus all following assistant and `Tool` messages up to the next user message (change 17). Edit and Regenerate always remove whole turns, so no `ToolUse` is left without its `ToolResult` and no result without its call. Counts shown to the user include user and assistant messages only; `Tool` messages are not rows in the chat (change 17).

### Edit flow
Pencil button on every user message (hidden while the session streams). It swaps the message for an inline `text_editor` with the same Enter/Shift-Enter bindings as the composer, the message's attachment chips (removable), and Cancel / "Save & send". Esc cancels. Only one message is edited at a time; opening another discards the first edit.

"Save & send" with N messages after the edited one:
- No later user message (only its own reply, including tool steps) → no confirmation.
- Otherwise → overlay (iced `stack` + `opaque`): "Delete N later messages and resend?" with Cancel / "Delete and resend".

Then, in one store transaction: update the message text and attachment references, delete all later messages (incl. `Tool` messages and their result images); attachments no longer referenced are GC'd (change 4). The message keeps its id and `created_at`. Then a new reply streams exactly as after Send in change 8 (capability check from change 9 applies). Unchanged text and attachments → behaves like Regenerate for that point.

### Regenerate
Button on the last assistant message when the turn has ended and the message is `Complete` or `Stopped` (a `Failed` one already has Retry, which continues the turn). It deletes all assistant and `Tool` messages of the last turn and streams a new reply to the unchanged history up to its user message with the session's current endpoint and model, so after a model switch (change 11) it answers with the new model. No confirmation: only one reply is replaced. Its tool calls are not replayed; the new reply's calls go through change 17's approval rules again (tools set to Always allow run without asking, documented).

### Pure planning
`chat::plan_edit(messages, edited_id, new_text, kept_attachments) -> EditPlan { update, delete_ids, needs_confirm }` and `chat::plan_regenerate(messages) -> Option<Vec<delete_id>>` hold all decisions; `update()` only executes plans. Both refuse while a turn is active (streaming, awaiting approval or running a tool).

### Title
Editing the first user message does not change the title (it may have been renamed, and the auto title is a one-time default).

## Risks / Trade-offs

- [User loses later messages by accident] → confirmation whenever more than the direct reply would be deleted; Cancel keeps everything.
- [Crash or failure between edit and reply] → update and deletions are one transaction before streaming starts; the session then ends with the edited user message, and Send/Retry behavior from change 8 applies.
