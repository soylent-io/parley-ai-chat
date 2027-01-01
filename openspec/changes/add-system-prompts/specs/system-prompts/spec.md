# Spec Delta

## Purpose

Lets the user keep reusable system prompts, start new chats with a default one, and set a system prompt per session that every provider receives in its own format.

## ADDED Requirements

### Requirement: Prompt library
Settings SHALL list saved prompts by name and let the user add, edit, duplicate and delete them. The library SHALL persist across restarts.

#### Scenario: Add prompt
- **WHEN** the user adds a prompt named "Reviewer" with text and saves
- **THEN** it appears in the library and is still there after a restart

#### Scenario: Delete the default prompt
- **WHEN** the user deletes the prompt that is the default for new chats
- **THEN** after confirmation it is removed and new chats start without a system prompt

### Requirement: Default prompt for new sessions
The user SHALL be able to choose one library prompt, or none, as the default. A new session SHALL start with a copy of the default prompt's text.

#### Scenario: New chat with default
- **WHEN** "Reviewer" is the default and the user starts a new chat
- **THEN** the session's system prompt is the text of "Reviewer"

### Requirement: Per-session system prompt
Each session SHALL have its own system prompt that the user can view and edit from the chat menu, fill from the library, save to the library, or clear. Changes SHALL apply from the next message. Editing or deleting a library prompt MUST NOT change any existing session.

#### Scenario: Edit in a session
- **WHEN** the user changes the session's system prompt and sends a message
- **THEN** the request carries the changed prompt

#### Scenario: Library edit does not touch sessions
- **WHEN** the user edits the library prompt a session was started with
- **THEN** that session's prompt is unchanged

#### Scenario: Prompt indicator
- **WHEN** a session has a non-empty system prompt
- **THEN** the message bar shows a system prompt button that opens the prompt

#### Scenario: No prompt
- **WHEN** a session has no system prompt
- **THEN** the message bar has no system prompt button and the chat menu still offers the prompt

### Requirement: Prompt sent in the provider's format
A non-empty session prompt SHALL be sent with every request in the endpoint's native form: as `systemInstruction` to Gemini, as the top-level `system` field to Anthropic (change 6), and as a leading `system` message to all other endpoints. An empty or whitespace-only prompt MUST NOT be sent.

#### Scenario: Gemini
- **WHEN** a session with a system prompt sends to a Gemini endpoint
- **THEN** the request has the prompt in `systemInstruction` and no system turn in `contents`

#### Scenario: Groq
- **WHEN** the same session switches to a Groq endpoint and sends
- **THEN** the request's first message has role `system` with the prompt

#### Scenario: Cleared prompt
- **WHEN** the user clears the prompt and sends
- **THEN** no system prompt is sent
