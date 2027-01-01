# chat-view Specification

## Purpose

Lets the user chat with a model in the selected session: send text, read streamed markdown replies, stop, retry and copy.

## Requirements

### Requirement: Message list
The chat pane SHALL show the selected session's messages in order, user and assistant visually distinct. Assistant text SHALL be rendered as markdown with syntax-highlighted code blocks; user text SHALL be shown as typed. Messages and the message field SHALL use larger text than the controls, in a centred column of limited width.

#### Scenario: Open a session
- **WHEN** the user selects a session with earlier messages
- **THEN** its messages are shown in order and the view is scrolled to the latest message

#### Scenario: Markdown reply
- **WHEN** an assistant reply contains a heading, a list and a fenced `rust` code block
- **THEN** they are rendered as heading, list and highlighted code block

### Requirement: Markdown colours follow the theme
Rendered Markdown SHALL be readable in both the light and the dark app theme. Code block syntax colours and backgrounds SHALL follow the app theme (a light code theme in the light app theme, a dark code theme in the dark app theme). Inline code, links, quotes, tables and rules SHALL use colours from the current theme palette. When the app theme changes, already rendered messages SHALL be re-styled without reloading the session.

#### Scenario: Code colours follow the theme
- **WHEN** a reply with a fenced `rust` code block is shown and the app theme switches from dark to light
- **THEN** the code block shows a light background with syntax colours of the light code theme, and switching back restores the dark code theme

#### Scenario: Inline code in the light theme
- **WHEN** a reply contains inline code and the app uses the light theme
- **THEN** the inline code is shown with dark text on a light background, not white text on a dark background

#### Scenario: Theme changes while streaming
- **WHEN** the app theme changes while a reply with a code block is streaming
- **THEN** the code block switches to the new theme's colours and keeps streaming

### Requirement: Thinking text
Thinking text of an assistant message SHALL be shown in a section that is collapsed by default and can be expanded. Whether thinking is sent back to the provider SHALL be decided by the protocol, not the chat view.

#### Scenario: Reply with thinking
- **WHEN** a reply streams thinking text and then answer text
- **THEN** a collapsed "Thinking…" section appears above the answer and expands on click

### Requirement: Composer
The composer SHALL accept multi-line text. Enter SHALL send; Shift-Enter SHALL insert a newline. Whitespace-only input MUST NOT be sent. The message bar SHALL hold the text, the + button, the endpoint and model of the chat, and Send.

#### Scenario: Send with Enter
- **WHEN** the user types "Hello" and presses Enter
- **THEN** the message is added to the list, the composer is cleared and a reply starts streaming

#### Scenario: Newline with Shift-Enter
- **WHEN** the user presses Shift-Enter
- **THEN** a newline is inserted and nothing is sent

### Requirement: Endpoint and model per session
Sending SHALL use the session's endpoint and model. A new session SHALL take the default endpoint and its default model. If the session's endpoint no longer exists, the default endpoint SHALL be used and stored on the session.

#### Scenario: No endpoint configured
- **WHEN** no endpoint exists and the user opens a session
- **THEN** the composer is disabled and an inline prompt offers "Open Settings"

### Requirement: Streaming and stop
Replies SHALL appear incrementally as they stream. While a reply streams in a session, Send SHALL be replaced by Stop. Stop MUST cancel the request and keep the partial text with status Stopped. A reply SHALL keep streaming when the user switches to another session.

#### Scenario: Stop a reply
- **WHEN** the user presses Stop while a reply streams
- **THEN** streaming ends, the partial text stays and the message is marked as stopped

#### Scenario: Switch session while streaming
- **WHEN** a reply streams and the user opens another session and comes back
- **THEN** the reply has continued and shows all text received so far

#### Scenario: Interrupted by quit
- **WHEN** the app quits during a reply and is started again
- **THEN** the message shows the text saved before quitting and is marked as stopped

### Requirement: Failure and retry
A failed reply SHALL show a short error description, the provider's message and a Retry button. Retry SHALL replace the failed message with a new reply to the same history.

#### Scenario: Invalid API key
- **WHEN** the provider answers with an authentication error
- **THEN** the message says the API key was rejected and offers Retry

#### Scenario: Retry succeeds
- **WHEN** the user presses Retry after a network error and the network is back
- **THEN** the failed message is replaced by a streamed reply

### Requirement: Copy
Each message SHALL have a Copy button that copies its text (assistant: markdown source). The buttons of a message SHALL appear while the mouse is over it; those of the last reply SHALL always be shown. Each code block SHALL have a Copy button that copies the code without fences.

#### Scenario: Copy code block
- **WHEN** the user presses Copy on a code block
- **THEN** the clipboard contains exactly the code inside the block

### Requirement: Text selection
The user SHALL be able to select text of messages with the mouse, also across blocks and messages, and copy it with Cmd-C on macOS or Ctrl-C on Windows and Linux. A double click SHALL select a word, a triple click a line, and Shift-click SHALL extend the selection. The copied text SHALL be what is shown, without Markdown syntax: blocks on separate lines, table cells separated by tabs. Selecting a link's text MUST NOT open it. While the mouse is held beyond the top or bottom of the messages during a selection, they SHALL scroll that way and the selection SHALL grow, faster the further away the mouse is, until the first or last message is reached.

#### Scenario: Select across blocks
- **WHEN** the user drags from a paragraph into the code block below it and presses Cmd-C or Ctrl-C
- **THEN** the clipboard has the selected end of the paragraph, a blank line and the selected start of the code

#### Scenario: Select more than fits
- **WHEN** the user drags a selection below the messages and holds the mouse there
- **THEN** the messages scroll down and the selection follows, until the end is reached or the button is released

### Requirement: Auto-scroll
While a reply streams and the view is at the bottom, the view SHALL follow new text. When the user scrolls up, following MUST stop and a "Jump to latest" button SHALL appear; returning to the bottom resumes following.

#### Scenario: Read earlier text while streaming
- **WHEN** the user scrolls up during a reply
- **THEN** the view stays where the user scrolled and "Jump to latest" appears

### Requirement: Auto title
When the first user message of a session is sent and the session still has the default title, the title SHALL be set from that message: first non-empty line, markdown markers removed, at most 60 characters, cut on a word boundary with "…". A title set by the user MUST NOT be changed.

#### Scenario: Long first message
- **WHEN** the first message starts with "How do I configure **rustls** for reqwest when building for Windows ARM64 targets?"
- **THEN** the title is "How do I configure rustls for reqwest when building for…"

### Requirement: Token usage
When the provider reports usage, the assistant message SHALL show the model name and input and output token counts in a muted line.

#### Scenario: Usage reported
- **WHEN** a reply finishes with usage 1234 input and 340 output tokens
- **THEN** the message shows "1.2k in · 340 out" next to the model name

### Requirement: Links
Clicking an `http`, `https` or `mailto` link in a reply SHALL open it with the system's default handler. Other schemes MUST be ignored.

#### Scenario: Open a link
- **WHEN** the user clicks an https link in a reply
- **THEN** it opens in the default browser
