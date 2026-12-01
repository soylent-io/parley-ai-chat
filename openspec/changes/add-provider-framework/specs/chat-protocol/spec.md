# Spec Delta

## Purpose

One streaming contract for sending a conversation to any configured endpoint and receiving the reply, with typed errors that the UI can explain in one sentence. Includes the implementation for the OpenAI, DeepSeek, Qwen, Ollama and Custom presets.

## ADDED Requirements

### Requirement: Streamed replies
A reply SHALL arrive as a stream of events: text deltas, thinking deltas, usage, and a final done event with the stop reason. A stream SHALL end after the done event or after the first error, and MUST NOT emit events after either.

#### Scenario: Normal reply
- **WHEN** an OpenAI endpoint streams "Hel", "lo" and a final usage chunk
- **THEN** the stream yields text "Hel", text "lo", usage, and done with stop reason end of turn

#### Scenario: Reply cut by the token limit
- **WHEN** the server finishes with `finish_reason: "length"`
- **THEN** done carries stop reason max tokens

#### Scenario: Connection drops mid-reply
- **WHEN** the connection closes after some text but before the end of the reply
- **THEN** the stream yields the received text and then a network error

### Requirement: Reasoning as thinking
Reasoning text sent by OpenAI-compatible servers in `reasoning_content` or `reasoning` delta fields, and by Ollama in the message's `thinking` field, SHALL be delivered as thinking deltas, separate from the reply text.

#### Scenario: DeepSeek reasoning
- **WHEN** DeepSeek streams `reasoning_content` deltas followed by `content` deltas
- **THEN** the stream yields thinking deltas first and then text deltas

#### Scenario: Ollama reasoning
- **WHEN** Ollama streams lines with `message.thinking`
- **THEN** they are delivered as thinking deltas

### Requirement: Stop cancels the request
Dropping a reply stream SHALL close the HTTP connection, and no further events SHALL be delivered.

#### Scenario: Stop while streaming
- **WHEN** the user stops a reply while text is arriving
- **THEN** the connection is closed and no further text arrives

### Requirement: Typed errors with user-facing text
Every failure SHALL be classified as authentication, permission, quota, rate limit (with retry-after when given), overloaded, context too long, model not found, invalid request, server, network or protocol error, and SHALL have one short user-facing sentence naming the endpoint, with the provider's own message kept as a detail.

#### Scenario: Rate limited
- **WHEN** a request returns 429 with `retry-after: 20` and the retries are used up
- **THEN** the error is a rate limit with 20 s and the text says to try again in 20 s

#### Scenario: Out of balance
- **WHEN** DeepSeek returns 402
- **THEN** the error is a quota error and is not retried

#### Scenario: Ollama not reachable
- **WHEN** the connection to an Ollama endpoint is refused
- **THEN** the text is "Cannot reach Ollama at http://localhost:11434. Is Ollama running?"

#### Scenario: Key never logged
- **WHEN** any request fails
- **THEN** neither the log nor the error text contains the API key

### Requirement: Automatic retry before the first event
Rate limits with a retry-after of at most 30 s, overloaded and 5xx responses, and connection failures SHALL be retried at most twice, and only before any event of the reply was delivered. A partially delivered reply MUST NOT be retried automatically.

#### Scenario: Transient server error
- **WHEN** the first attempt returns 503 and the second succeeds
- **THEN** the reply streams normally and the user sees no error

#### Scenario: Error after partial text
- **WHEN** a server error arrives after text was delivered
- **THEN** the stream ends with the error and is not retried

### Requirement: Request mapping per preset
Requests SHALL include the system prompt as a leading `system` message, request usage in the stream, use the token-limit and reasoning parameters of the endpoint's preset, and send temperature only to models that accept it. Parameters left unset SHALL be omitted. The model id SHALL be sent exactly as configured.

#### Scenario: OpenAI reasoning model
- **WHEN** a request to an OpenAI reasoning model sets max tokens 4000, reasoning high and a temperature
- **THEN** the body has `max_completion_tokens: 4000` and `reasoning_effort: "high"` and no `temperature`

#### Scenario: Qwen thinking off
- **WHEN** a request to a Qwen endpoint sets reasoning off
- **THEN** the body has `enable_thinking: false`

#### Scenario: DeepSeek thinking off
- **WHEN** a request to DeepSeek sets reasoning off
- **THEN** the body has `thinking: {"type": "disabled"}` and no `reasoning_effort`

#### Scenario: Model id ending in an effort word
- **WHEN** a request to Qwen model `qwen3-max` sets no reasoning
- **THEN** the body has `model: "qwen3-max"` and no effective `reasoning_effort`

#### Scenario: Empty system prompt
- **WHEN** the system prompt is empty or whitespace
- **THEN** no system message is sent
