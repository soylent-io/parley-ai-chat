## MODIFIED Requirements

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
