# Spec Delta

## MODIFIED Requirements

### Requirement: Composer
The composer SHALL accept multi-line text. Enter SHALL send; Shift-Enter SHALL insert a newline. Whitespace-only input MUST NOT be sent. The message bar SHALL hold the text, the + button, a system prompt button while the chat has a system prompt, the endpoint and model of the chat, and Send.

#### Scenario: Send with Enter
- **WHEN** the user types "Hello" and presses Enter
- **THEN** the message is added to the list, the composer is cleared and a reply starts streaming

#### Scenario: Newline with Shift-Enter
- **WHEN** the user presses Shift-Enter
- **THEN** a newline is inserted and nothing is sent
