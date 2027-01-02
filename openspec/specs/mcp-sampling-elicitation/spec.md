# mcp-sampling-elicitation Specification

## Purpose

Lets MCP servers ask for a model completion (sampling) or for input from the user (elicitation) while they work, always visible to the user and under the user's control.

## Requirements

### Requirement: Input requests in both protocol generations
Sampling and elicitation requests SHALL be handled the same way whether a server sends them as requests (MCP 2025-11-25 and earlier) or returns them as `input_required` results of a tool call, resource read or prompt run (MCP 2026-07-28). After the answers are collected, the original request SHALL be retried with them, at most 10 times.

#### Scenario: Elicitation during a tool call (2026-07-28)
- **WHEN** a tool call returns `input_required` with an elicitation request and the user accepts the form
- **THEN** the tool call is retried with the form content and the same `requestState`, and its result is used

### Requirement: Refused requests
Only capabilities enabled for a server SHALL be declared to it, and other requests SHALL be refused. Where the protocol has no way to answer a request with an error (MCP 2026-07-28), the error SHALL end the tool call instead. A server SHALL be limited to 30 requests of any kind per minute and 10 open ones; others SHALL be refused.

#### Scenario: Sampling turned off
- **WHEN** a server's sampling setting is Off
- **THEN** sampling is not declared to that server

#### Scenario: Denied during a tool call (2026-07-28)
- **WHEN** a tool call returns `input_required` with a sampling request and the user denies it
- **THEN** the call ends with the error and is not retried

### Requirement: Where requests appear
A request SHALL appear on the tool card that triggered it, and otherwise, also for a resource read or a prompt run, in a "Server requests" sheet over the window, always naming the server. When the window is closed the request SHALL wait until it is opened, and on macOS the Dock icon SHALL ask for attention. An update SHALL NOT restart the app while a request is open.

#### Scenario: Request outside a chat
- **WHEN** a server with no running call sends an elicitation request
- **THEN** the "Server requests" sheet opens with the request and the server name

#### Scenario: Window closed
- **WHEN** a request arrives while the window is closed in Dock mode
- **THEN** the Dock icon bounces and the request is shown when the window reopens

#### Scenario: Server gives up
- **WHEN** the server cancels a request that waits for the user
- **THEN** the card says so and can only be dismissed

### Requirement: Sampling approval
With policy Ask, a sampling request SHALL show the server, the chosen endpoint and model, the system prompt, the messages and the max tokens, all editable, with Approve once, Always allow for this server and Deny. Max tokens SHALL NOT exceed the requested value or the server's limit. Deny SHALL return an error to the server. With policy Always allow the request SHALL run without the card and without a review of the reply.

#### Scenario: Edit before approving
- **WHEN** the user edits a message on the card and presses Approve once
- **THEN** the edited message is sent to the model

#### Scenario: Deny
- **WHEN** the user presses Deny
- **THEN** no model is called and the server receives an error

### Requirement: Sampling model selection
The model SHALL be the server's fixed sampling model if set; otherwise, with policy Ask, the first model hint matching a configured model, else the current chat's model, else the default endpoint and model. The user SHALL be able to change it on the card. With policy Always allow, model hints SHALL be ignored: the user does not see the choice, and another model could cost more or belong to another provider.

#### Scenario: Hint matches
- **WHEN** the request hints `claude-sonnet` and an Anthropic endpoint lists `claude-sonnet-5-5`
- **THEN** the card proposes that endpoint and model

#### Scenario: Hint with Always allow
- **WHEN** a server with policy Always allow hints a configured model other than the chat's
- **THEN** the request runs with the chat's model

### Requirement: Sampling execution and review
An approved sampling request SHALL run through the chosen endpoint without tools. With policy Ask, the reply SHALL be shown for review, editable, with Send and Discard before it is returned. Sampling requests SHALL be limited to 10 per minute per server and 5 per tool call. Usage SHALL be shown on the triggering tool card. Prompts, replies and the content of forms SHALL NOT be logged.

#### Scenario: Review the reply
- **WHEN** the model's reply arrives
- **THEN** it is shown on the card and returned to the server only after Send

#### Scenario: Rate limit
- **WHEN** a server sends an 11th sampling request within a minute
- **THEN** it is rejected without asking the user

#### Scenario: Stop
- **WHEN** the user presses Stop while a sampling reply streams
- **THEN** the model request is cancelled and the server receives an error

### Requirement: Elicitation forms
Form requests SHALL be rendered from the supported schema subset (string with length and format, number, integer, boolean, single and multi-select enums) with defaults prefilled and validation before Accept. Accept SHALL send the values; Decline and Cancel SHALL send no values. Every form SHALL warn not to enter passwords, API keys or payment details. A schema outside the subset SHALL be declined with a message to the user.

#### Scenario: Valid form
- **WHEN** a form asks for an email and a priority from `low`, `high` and the user enters a valid email and picks `high`
- **THEN** Accept sends `{email, priority: "high"}`

#### Scenario: Invalid value
- **WHEN** the email field contains `foo`
- **THEN** an error is shown under the field and Accept is disabled

#### Scenario: Cancel with Esc
- **WHEN** the user presses Esc on a form
- **THEN** the server receives cancel and no values

### Requirement: Elicitation URLs
URL requests SHALL show the full URL with its host emphasized, warn for non-HTTPS URLs and internationalized hosts (showing the Punycode form), and SHALL NOT contact the URL before the user presses Open in browser. After opening, the user SHALL be able to continue or cancel.

#### Scenario: Open after consent
- **WHEN** the user presses Open in browser
- **THEN** the URL opens in the default browser and the server receives accept

#### Scenario: Lookalike domain
- **WHEN** the URL host is an internationalized domain
- **THEN** the card shows its Punycode form and a warning
