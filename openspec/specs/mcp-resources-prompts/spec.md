# mcp-resources-prompts Specification

## Purpose

Lets the user add MCP server resources to a message as context and run MCP server prompts from the composer, in any chat and with any provider.

## Requirements

### Requirement: Browse resources
The composer SHALL offer "Add context", listing the resources and resource templates of the servers enabled for the session, with a filter. Opening a stopped server SHALL start it, subject to the command confirmation of MCP servers.

#### Scenario: Browse a server
- **WHEN** the user opens "Add context" and selects a running server with 3 resources and 1 template
- **THEN** the 3 resources are listed with name, URI and media type, followed by the template

#### Scenario: Server disabled for the chat
- **WHEN** a server is turned off in the chat's Tools panel
- **THEN** its resources are not listed in that chat

### Requirement: Resource templates
Choosing a template SHALL show one field per template variable. When the server supports completion, typing in a field SHALL suggest values, taking earlier fields into account. The filled template SHALL be expanded per RFC 6570 and read.

#### Scenario: Template with completion
- **WHEN** the user fills `repo` in template `github://{owner}/{repo}/readme` after `owner` is `rust-lang`
- **THEN** suggestions for `repo` are requested with `owner = rust-lang` as context and shown below the field

### Requirement: Attach resources as context
A chosen resource SHALL be read immediately and shown as a chip in the composer. Text contents SHALL be sent as a text part naming the URI and media type; binary contents SHALL be handled like file attachments (classification, limits, image downscaling, capability check). Each chip, in the composer and in the history, SHALL show the server and URI. Contents SHALL NOT be re-read on later turns.

#### Scenario: Text resource
- **WHEN** the user attaches a text resource `file:///notes.md` and sends "Summarize"
- **THEN** the request contains the resource text wrapped with its URI and media type before "Summarize"

#### Scenario: Image resource
- **WHEN** the user attaches a PNG blob resource
- **THEN** it becomes an image attachment and is sent only to models that accept images

#### Scenario: Too large
- **WHEN** a text resource is larger than 1 MB
- **THEN** it is not attached and the message names its size and the limit

### Requirement: Resources in tool results
Resource links and embedded resources in tool results SHALL be listed on the tool card with Attach and Open. Attach SHALL add the resource to the composer (reading it for links). Open SHALL open `http` and `https` URIs in the browser and show other resources in a preview.

#### Scenario: Attach a resource link
- **WHEN** a tool result contains a `resource_link` and the user presses Attach on the card
- **THEN** the resource is read from that server and appears as a chip in the composer

### Requirement: List refresh
Resource, template and prompt lists SHALL be refreshed after the server reports a list change.

#### Scenario: Prompt added
- **WHEN** a running server reports that its prompt list changed
- **THEN** the `/` menu shows the new prompt the next time it opens

### Requirement: Prompt menu
Typing `/` as the first character in an empty composer SHALL open a menu of prompts from the session's enabled servers, named `<server>:<prompt>` and filtered as the user types. Stopped servers SHALL appear as one entry that starts them.

#### Scenario: Open the menu
- **WHEN** the user types `/rev` in an empty composer
- **THEN** prompts whose name or title contains "rev" are listed with their server

#### Scenario: Esc
- **WHEN** the menu is open and the user presses Esc
- **THEN** the menu closes and the typed text stays

### Requirement: Prompt arguments
A prompt with arguments SHALL show a form with required arguments marked and optional ones omitted when empty, with completion where the server supports it. Running SHALL be possible only when all required arguments are filled.

#### Scenario: Missing required argument
- **WHEN** a required argument is empty
- **THEN** Run is disabled

### Requirement: Prompt result review
A prompt's result SHALL be shown for review before anything is sent. A result with a single user message SHALL be inserted into the composer (text, with images and resources as chips). A result with several messages or assistant messages SHALL be inserted as messages in the given order; a reply SHALL start only when the last inserted message is a user message.

#### Scenario: Single-message prompt
- **WHEN** a prompt returns one user message and the user presses Insert
- **THEN** its text is in the composer and nothing is sent until the user sends

#### Scenario: Conversation prompt
- **WHEN** a prompt returns user, assistant and user messages and the user presses Insert messages
- **THEN** the three messages are added to the session and a reply streams

#### Scenario: Ends with assistant
- **WHEN** a prompt's last message is an assistant message
- **THEN** the messages are inserted and no reply is requested
