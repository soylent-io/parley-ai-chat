# Design

## Context

Messages, streaming and request building are from change 8 (`openspec/references/architecture.md` for the domain model). Attachments on user messages come from change 9; the store and attachment GC from change 4. Requirements are in `specs/message-editing/spec.md`.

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

### Replies
The reply to a user message is everything after it up to the next user message (today one assistant message). Edit and Regenerate always remove whole replies, never part of one, so later reply shapes (change 17's tool steps, M4) need no change to these rules.

### Edit flow
"Edit" button beside Copy on every user message (hidden while the session streams). It swaps the message for an inline `text_editor` with the same Enter/Shift-Enter bindings as the composer, the message's attachment chips (removable), and Cancel / "Save & send". Esc cancels. Only one message is edited at a time; opening another discards the first edit.

"Save & send" with N messages after the edited one:
- No later user message (only its own reply) → no confirmation.
- Otherwise → overlay (iced `stack` + `opaque`): "Delete N later messages and resend?" with Cancel / "Delete and resend".

The dialog is the app's `Confirm`, as for deleting a chat; Cancel returns to the open editor.

Then, in one store transaction (`Store::begin_turn` with `NewTurn::edit`, a `MessageEdit`, which also adds the empty reply): update the message text and attachment references, delete all later messages; attachments no longer referenced are GC'd (change 4). The message keeps its id and `created_at`. Then a new reply streams exactly as after Send in change 8 (capability check from change 9 applies). Unchanged text and attachments → behaves like Regenerate for that point.

An editor belongs to its session like a composer draft: it stays when another chat is opened, until the app quits. If storing fails, the text goes back to the editor. An editor already open when a message is sent from the composer stays open; it can be saved once the reply has ended.

Attachments are shown as numbered chips ("Attachment 1 ✕"): the chat pane does not know file names yet. Change 9 replaces the label and adds its capability check to `start_turn`, which edit and regenerate go through.

### Regenerate
Button on the last assistant message when it is `Complete` or `Stopped` (a `Failed` one already has Retry, which does the same). It deletes the last reply (everything after the last user message) and streams a new reply to the unchanged history with the session's current endpoint and model, so after a model switch (change 11) it answers with the new model. No confirmation: only one reply is replaced.

### Pure planning
`chat::plan_edit(messages, &MessageEdit) -> Option<EditPlan { delete_from, confirm }>` (`confirm` is the count to ask about) and `chat::plan_regenerate(messages) -> Option<MessageId>` hold all decisions; `update()` only executes plans. They name the first message to delete instead of all ids, because `begin_turn` always deletes to the end. Both refuse while a message streams; the app also refuses while an `ActiveReply` (change 8) is starting.

Retry and Regenerate are one action and one plan, with the label by the reply's status, so Retry also replaces a reply of several messages as a whole.

### Title
Editing the first user message does not change the title (it may have been renamed, and the auto title is a one-time default).

## Risks / Trade-offs

- [User loses later messages by accident] → confirmation whenever more than the direct reply would be deleted; Cancel keeps everything.
- [Crash or failure between edit and reply] → update and deletions are one transaction before streaming starts; the session then ends with the edited user message, and Send/Retry behavior from change 8 applies.
