# anthropic-protocol Specification

## Purpose

Connects Parley to Anthropic's Messages API so Claude models stream replies, including their thinking, with the same events and errors as the other providers.

## Requirements

### Requirement: Anthropic endpoint
The Anthropic preset SHALL be available in Settings → Providers with base URL `https://api.anthropic.com` and a required key. Requests SHALL send the key in `x-api-key` and an `anthropic-version` header.

#### Scenario: Add Anthropic
- **WHEN** the user adds an Anthropic endpoint with a valid key
- **THEN** verification succeeds and all Claude models of the account are listed for the default model

#### Scenario: Wrong key
- **WHEN** Anthropic answers 401 `authentication_error`
- **THEN** the endpoint is not saved and the form says the key was rejected

### Requirement: Streamed text and thinking
Text and thinking content blocks SHALL be delivered as text and thinking deltas in order. Usage SHALL report input tokens and the final output tokens. The stop reason SHALL come from `message_delta`, and the reply SHALL end at `message_stop`. `ping` events and unknown event or block types MUST NOT produce output or errors.

#### Scenario: Reply with thinking
- **WHEN** the stream contains a thinking block followed by a text block
- **THEN** thinking deltas arrive before text deltas, followed by usage and done with stop reason end of turn

#### Scenario: Unknown event
- **WHEN** the stream contains an event type Parley does not know
- **THEN** it is ignored and the reply continues

#### Scenario: Refusal
- **WHEN** `message_delta` carries stop reason `refusal`
- **THEN** done carries stop reason refusal

### Requirement: Max tokens always set
Every request SHALL include `max_tokens`: the session's value if set, raised if a thinking token budget needs more, else the model's limit from the models list, else a per-model default.

#### Scenario: No value set
- **WHEN** a request without max tokens goes to a model whose listed limit is 128,000
- **THEN** the body has `max_tokens: 128000`

#### Scenario: Value too low for the thinking budget
- **WHEN** a request to a model with only manual thinking sets max tokens 500 and effort high
- **THEN** `max_tokens` is raised so that the budget and an answer fit

### Requirement: Thinking control
Whenever thinking runs, the system SHALL request summarized thinking so it can be shown. A reasoning effort SHALL map to `output_config.effort` on models with adaptive thinking and to a thinking token budget below `max_tokens` on models with only manual thinking. Reasoning off SHALL use the lowest setting the model accepts and SHALL NOT be offered when the model accepts none. Temperature SHALL be sent only to models that accept it, and only when thinking does not run.

#### Scenario: Adaptive model with effort
- **WHEN** a request to a model with adaptive thinking sets effort high
- **THEN** the body has `thinking: {type: "adaptive", display: "summarized"}` and `output_config: {effort: "high"}`

#### Scenario: Model default, thinking shown
- **WHEN** a request without effort goes to a model that thinks by default
- **THEN** the body has `thinking: {type: "adaptive", display: "summarized"}` and no `output_config.effort`

#### Scenario: Manual-only model
- **WHEN** a request to a model that supports only manual thinking sets effort medium
- **THEN** the body has `thinking: {type: "enabled", budget_tokens: 8000}` and `max_tokens` above the budget

#### Scenario: Temperature with thinking
- **WHEN** a request to a model that accepts a temperature sets both a temperature and an effort
- **THEN** the body has no `temperature`

#### Scenario: Off where disabled is rejected
- **WHEN** reasoning is off for a model that rejects `disabled` but accepts `between_tools`
- **THEN** the body has `thinking: {type: "between_tools"}` and no effort

### Requirement: Thinking blocks resent to the same model
Thinking blocks with signatures, and redacted thinking blocks, from earlier assistant replies SHALL be sent back unchanged when the next request uses the same model on an Anthropic endpoint, and SHALL be dropped otherwise. They SHALL keep their place between the text and the tool calls of the reply. If Anthropic rejects them, the request SHALL be sent again without the thinking blocks of earlier turns, and without any if there are none or it is rejected again.

#### Scenario: Same model
- **WHEN** the history contains a reply with a signed thinking block from the requested model
- **THEN** the request contains that thinking block with its signature before the reply text

#### Scenario: Model changed
- **WHEN** the reply came from a different model
- **THEN** its thinking block is not sent

#### Scenario: Conversation changed
- **WHEN** Anthropic answers 400 because a thinking block is bound to a different conversation
- **THEN** the same request is sent without thinking blocks and its reply streams normally

#### Scenario: Conversation changed during a tool turn
- **WHEN** the rejected request has thinking blocks of earlier turns and of the running turn
- **THEN** the next request has those of the running turn only, and a third one has none if that is rejected too

#### Scenario: Blank text
- **WHEN** an earlier reply has a text block of only whitespace
- **THEN** that block is not sent

### Requirement: Overload and rate limits
HTTP 529 and in-stream `overloaded_error` SHALL be reported as overloaded; 429 SHALL be reported as a rate limit with its `retry-after`, or as used-up credit if it names a spend limit. A 429 without `retry-after` MUST NOT be retried. The others SHALL be retried automatically only before the first event, per the shared retry rules.

#### Scenario: Overloaded before reply
- **WHEN** the first two attempts return 529 and the third succeeds
- **THEN** the reply streams normally

#### Scenario: Overloaded mid-reply
- **WHEN** an `overloaded_error` event arrives after text was delivered
- **THEN** the stream ends with an overloaded error and the text "Anthropic is overloaded right now. Try again in a moment."

#### Scenario: Overloaded during hidden thinking
- **WHEN** an `overloaded_error` event arrives after a content block began, but before anything was shown
- **THEN** the stream ends with the overloaded error and the request is not sent again

### Requirement: Models with capabilities
The models list SHALL include all pages of `GET /v1/models` and SHALL take image and PDF input, thinking modes, effort levels and the max token limit from each model's reported capabilities.

#### Scenario: Capabilities from the API
- **WHEN** the models list reports a model with image input and effort levels low to max
- **THEN** that model's capabilities allow images and offer those reasoning levels

#### Scenario: More than one page
- **WHEN** the account has more models than one page holds
- **THEN** all of them are listed

### Requirement: Tool calls
Tool definitions, calls and results SHALL be sent and read in Anthropic's native form, with the `tool_result` blocks of a step in the next user message before any text. Signed thinking blocks of each assistant step SHALL be sent back unchanged and in their place among its text and tool calls for the rest of the turn. Call ids of other providers that Anthropic does not accept SHALL be replaced.

#### Scenario: Anthropic request with tools
- **WHEN** a request to an Anthropic model is built with one tool
- **THEN** the body has `tools: [{name, description, input_schema}]` and no `tool_choice`

#### Scenario: Anthropic tool use
- **WHEN** the stream has a `tool_use` block whose `input_json_delta` fragments are `{"q":` and `"rust"}` and stop reason `tool_use`
- **THEN** the stream yields a tool call start, a tool call with input `{"q":"rust"}`, and done with stop reason tool use

#### Scenario: Results sent back to Anthropic
- **WHEN** an assistant step called two tools and both results are stored
- **THEN** the next request has one user message with two `tool_result` blocks in call order

#### Scenario: Thinking before a tool call
- **WHEN** an Anthropic step streamed signed thinking and a tool call, and the tool result is sent
- **THEN** the next request's assistant message has the thinking block with its signature followed by the `tool_use` block

#### Scenario: Thinking between tool calls
- **WHEN** a step has thinking before each of two tool calls, and the results are sent
- **THEN** each thinking block is sent back directly before its `tool_use` block
