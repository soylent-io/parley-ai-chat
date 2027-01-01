# chat-protocol Specification

## Purpose

One streaming contract for sending a conversation to any configured endpoint and receiving the reply, with typed errors that the UI can explain in one sentence. Includes the implementation for the Ollama, Gemini, OpenRouter, Groq and Custom presets.

## Requirements

### Requirement: Streamed replies
A reply SHALL arrive as a stream of events: text deltas, thinking deltas, usage, and a final done event with the stop reason. A stream SHALL end after the done event or after the first error, and MUST NOT emit events after either.

#### Scenario: Normal reply
- **WHEN** a Groq endpoint streams "Hel", "lo" and a final usage chunk
- **THEN** the stream yields text "Hel", text "lo", usage, and done with stop reason end of turn

#### Scenario: Reply cut by the token limit
- **WHEN** Gemini finishes with `finishReason: "MAX_TOKENS"`
- **THEN** done carries stop reason max tokens

#### Scenario: Connection drops mid-reply
- **WHEN** the connection closes after some text but before the end of the reply
- **THEN** the stream yields the received text and then a network error

### Requirement: Reasoning as thinking
Reasoning text sent by OpenAI-compatible servers in `reasoning_content` or `reasoning` delta fields, by Gemini as `thought` parts, and by Ollama in the message's `thinking` field, SHALL be delivered as thinking deltas, separate from the reply text.

#### Scenario: Gemini thought summaries
- **WHEN** a Gemini thinking model streams parts with `thought: true` followed by text parts
- **THEN** the stream yields thinking deltas first and then text deltas

#### Scenario: Ollama reasoning
- **WHEN** Ollama streams lines with `message.thinking`
- **THEN** they are delivered as thinking deltas

### Requirement: Gemini thought signatures
The last thought signature of a Gemini reply SHALL be delivered once before the done event, and SHALL be sent back with that assistant message on later requests to the same model. It MUST NOT be sent to another model.

#### Scenario: Same model
- **WHEN** a conversation continues on the Gemini model that produced a signed reply
- **THEN** the request carries the signature on that reply's text part

#### Scenario: Model switched
- **WHEN** the conversation continues on another model
- **THEN** the signature is not sent

### Requirement: Stop cancels the request
Dropping a reply stream SHALL close the HTTP connection, and no further events SHALL be delivered.

#### Scenario: Stop while streaming
- **WHEN** the user stops a reply while text is arriving
- **THEN** the connection is closed and no further text arrives

### Requirement: Typed errors with user-facing text
Every failure SHALL be classified as authentication, permission, quota (daily limit or balance), rate limit (with retry-after when given), overloaded, context too long, too large for a per-minute token limit, model not found, blocked, invalid request, server, network or protocol error, and SHALL have one short user-facing sentence naming the endpoint, with the provider's own message kept as a detail.

#### Scenario: Rate limited
- **WHEN** a request returns 429 with `retry-after: 20` and the retries are used up
- **THEN** the error is a rate limit with 20 s and the text says to try again in 20 s

#### Scenario: Gemini daily free limit
- **WHEN** Gemini returns 429 `RESOURCE_EXHAUSTED` with a per-day quota violation for `gemini-2.5-flash`
- **THEN** the error is a daily quota error, it is not retried, and the text is "Daily free limit reached for gemini-2.5-flash; it resets at midnight Pacific time"

#### Scenario: Gemini per-minute limit
- **WHEN** Gemini returns 429 `RESOURCE_EXHAUSTED` with a per-minute quota violation and `retryDelay: "5s"`
- **THEN** the request is retried after 5 s

#### Scenario: Blocked by safety filters
- **WHEN** Gemini ends a reply with `finishReason: "SAFETY"` after some text
- **THEN** the stream yields the text and then a blocked error whose text says Gemini blocked the reply

#### Scenario: Blocked prompt
- **WHEN** Gemini answers with `promptFeedback.blockReason` and no candidates
- **THEN** the stream yields a blocked error and no text

#### Scenario: Negative OpenRouter balance
- **WHEN** OpenRouter returns 402
- **THEN** the error is a balance quota error, is not retried, and the text says the negative balance blocks free models too

#### Scenario: Ollama not reachable
- **WHEN** the connection to an Ollama endpoint is refused
- **THEN** the text is "Cannot reach Ollama at http://localhost:11434. Is Ollama running?"

#### Scenario: Key never logged
- **WHEN** any request fails
- **THEN** neither the log nor the error text contains the API key

### Requirement: Automatic retry before the first event
Rate limits with a retry-after of at most 30 s, overloaded and 5xx responses, and connection failures SHALL be retried at most twice, and only before any event of the reply was delivered. Quota errors and partially delivered replies MUST NOT be retried automatically. In addition, a request that Anthropic rejects because of its thinking blocks SHALL be sent again without them, in at most two steps. A reply of which only hidden thinking arrived counts as begun.

#### Scenario: Transient server error
- **WHEN** the first attempt returns 503 and the second succeeds
- **THEN** the reply streams normally and the user sees no error

#### Scenario: Error after partial text
- **WHEN** a server error arrives after text was delivered
- **THEN** the stream ends with the error and is not retried

#### Scenario: Rejected thinking
- **WHEN** Anthropic answers 400 because a thinking block belongs to a different conversation
- **THEN** the request is sent again without the rejected thinking blocks, also if both retries were used

### Requirement: Request mapping per preset
Requests SHALL carry the system prompt in the preset's form (Gemini `systemInstruction`, Anthropic `system`, otherwise a leading `system` message), request usage in the stream, use the reasoning parameters of the endpoint's preset, and send temperature only to models that accept it. Parameters left unset SHALL be omitted, unless the scenarios say otherwise. The model id SHALL be sent exactly as configured.

#### Scenario: Gemini 3 reasoning
- **WHEN** a request to a Gemini 3 model sets reasoning high
- **THEN** the body has `generationConfig.thinkingConfig.thinkingLevel: "HIGH"` and no `thinkingBudget`

#### Scenario: Gemini 2.5 Flash thinking off
- **WHEN** a request to `gemini-2.5-flash` sets reasoning off
- **THEN** the body has `generationConfig.thinkingConfig.thinkingBudget: 0`

#### Scenario: Gemini model without thinking
- **WHEN** a request goes to a Gemini model whose list entry has no thinking support
- **THEN** the body has no `thinkingConfig`

#### Scenario: OpenRouter reasoning
- **WHEN** a request to an OpenRouter model with reasoning support sets reasoning low
- **THEN** the body has `reasoning: {"effort": "low"}` and no top-level `reasoning_effort`

#### Scenario: Model id ending in an effort word
- **WHEN** a request to OpenRouter model `qwen/qwen3-max` sets no reasoning
- **THEN** the body has `model: "qwen/qwen3-max"` and no effective `reasoning_effort`

#### Scenario: Empty system prompt
- **WHEN** the system prompt is empty or whitespace
- **THEN** no system prompt is sent

#### Scenario: Anthropic parameters left unset
- **WHEN** a request to an Anthropic model that thinks by default sets neither max tokens nor reasoning
- **THEN** the body has the required `max_tokens`, and `thinking` with summarized display so that the thinking is shown
