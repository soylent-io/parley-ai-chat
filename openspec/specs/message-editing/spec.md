# message-editing Specification

## Purpose

Lets the user correct an earlier user message and resend it, or ask for a new version of the last reply, while the conversation stays a single linear list.

## Requirements

### Requirement: Edit a user message
Every user message SHALL offer Edit, except while a reply is active in that session. Editing SHALL show the text in an inline editor with the message's attachments (removable), Cancel and "Save & send". Cancel or Esc MUST leave the session unchanged.

#### Scenario: Cancel an edit
- **WHEN** the user edits a message and presses Esc
- **THEN** the message and all later messages are unchanged

#### Scenario: Edit while streaming
- **WHEN** a reply is streaming in the session
- **THEN** Edit is not offered

### Requirement: Resend after edit
"Save & send" SHALL update the message text and attachments, delete all later messages including tool calls and tool results, and stream a new reply. When a later user message would be deleted, the app MUST first ask for confirmation naming the count of user and assistant messages to delete; tool messages SHALL NOT be counted.

#### Scenario: Edit the last question
- **WHEN** the user edits the last user message, which has one reply, and presses "Save & send"
- **THEN** the reply is deleted without confirmation and a new reply streams

#### Scenario: Edit an earlier question
- **WHEN** the user edits the first of three exchanges and presses "Save & send"
- **THEN** the app asks "Delete 5 later messages and resend?" and, on confirm, only the edited message remains before the new reply

#### Scenario: Edit the last question after a tool turn
- **WHEN** the last user message's reply used two tool steps and the user edits that message and presses "Save & send"
- **THEN** all assistant and tool messages after it are deleted without confirmation and a new reply streams

#### Scenario: Decline confirmation
- **WHEN** the user cancels the confirmation
- **THEN** no message is changed or deleted and the editor stays open

### Requirement: Regenerate the last reply
The last assistant message SHALL offer Regenerate when it is complete or stopped and no reply is active. Regenerate SHALL replace the whole last reply, including its tool calls and tool results, with a new reply to the same history, using the session's current endpoint and model, without confirmation. Tool calls of the new reply SHALL follow the normal approval rules; earlier calls SHALL NOT be replayed.

#### Scenario: Regenerate
- **WHEN** the user presses Regenerate on the last reply
- **THEN** that reply is removed and a new one streams in its place

#### Scenario: Regenerate a reply with tool calls
- **WHEN** the last reply called a tool with policy Ask and then answered, and the user presses Regenerate
- **THEN** the tool call, its result and the answer are removed, a new reply streams, and a tool call in it asks for approval again

#### Scenario: Earlier replies
- **WHEN** an assistant message is not the last message
- **THEN** it offers no Regenerate

### Requirement: Linear history
Edit and Regenerate SHALL NOT keep earlier versions or create branches; replaced messages, tool calls, tool results and their unreferenced attachments are deleted. No tool call SHALL remain without its result.

#### Scenario: No versions kept
- **WHEN** the user regenerates a reply twice
- **THEN** the session contains only the latest reply
