# Tasks

## 1. Request configuration

- [x] 1.1 Add the Anthropic preset (`AdapterKind::Anthropic`, endpoint `<base_url>/v1/`) to the preset table and `protocol_for`, with `anthropic::VERSION` sent through `extra_headers`; verify unit tests for the target and a wiremock test asserting `x-api-key` and `anthropic-version: 2023-06-01`
- [x] 1.2 Implement pure `anthropic_options(&Params, &Capabilities, model)`: temperature only without thinking, `max_tokens` (session, models list, genai default), reasoning mapping per the table in design.md (`thinking` and `output_config` as `extra_body` from `Capabilities.thinking_types`, budgets with `max_tokens` raise); verify table-driven tests for each row and level
- [x] 1.3 Assert genai's request bodies: wiremock body tests for adaptive + effort, model default with summarized thinking, manual budget, Off via `disabled`, Off via `between_tools`, temperature sent and dropped, top-level `system`; verify fixtures under `crates/parley-providers/tests/fixtures/anthropic/`

## 2. Thinking round trip

- [x] 2.1 Add `ChatEvent::Blocks` from `StreamEnd.captured_content` (unsigned thinking → warning, no blocks) and `redacted` on the stored thinking part; `apply` replaces the streamed thinking; verify fixture tests for one block, two blocks, split signature chunks, omitted thinking (empty text + signature) and a redacted block
- [x] 2.2 Map stored thinking parts to genai `ThoughtSignature` + `ReasoningContent` pairs and `Custom` parts only for the same model on an Anthropic endpoint; verify unit tests for same model, other model, unsigned thinking and redacted thinking, and a wiremock body test showing the resent `thinking` block with its `signature`
- [x] 2.3 Send a request once more without thinking blocks when Anthropic rejects them as bound to a different conversation; verify wiremock tests for the second request and for the same error again

## 3. Streaming and errors

- [x] 3.1 Map genai's Anthropic stream output (usage incl. thinking tokens, stop reasons incl. `refusal` and `model_context_window_exceeded`, `Heartbeat`, unknown events, missing `message_stop` → `Network(Closed)`); verify SSE fixture tests for text only, thinking + text, refusal, max tokens, an unknown event and a truncated stream
- [x] 3.2 Classify Anthropic errors by `error.type` from `HttpError` bodies and in-stream `ChatResponse` bodies (529/`overloaded_error`, 429 with and without `retry-after`, `billing_error`, context-length `invalid_request_error`), logging `request-id`; verify wiremock tests for each, including 529-529-200 succeeding and an in-stream overload after text ending with the user text from the spec
- [x] 3.3 Add the Anthropic user-message texts to `ProviderError::user_message`; verify table-driven tests

## 4. Tools

- [x] 4.1 Map change 17's tool parts for Anthropic (thinking, text and calls in the order of the reply, `tool_result` before text, `Capabilities.tools` true); verify unit tests on the built genai request and wiremock body tests for one step with two results, thinking with its signature before `tool_use`, and a user image message after results
- [x] 4.2 Verify stream fixtures under `crates/parley-providers/tests/fixtures/anthropic/tools/`: one call, two parallel calls, thinking + call, empty input, invalid JSON, a call cut by `max_tokens`
- [x] 4.3 Add a live contract test with one tool call with thinking over two steps; verify it skips without a key (the live run is open: see the execution plan)
- [x] 4.4 Keep the thinking blocks of a running tool turn when a request is sent again without the others (2.3); verify a wiremock test

## 5. Models and endpoint

- [x] 5.1 Implement the hand-written `GET /v1/models?limit=1000` with `after_id` pagination and capability mapping (lenient parsing, `null` → static fallback, deprecated label) and `verify()`; verify wiremock tests with two pages, a model with `capabilities: null` and a 401
- [x] 5.2 Enable the Anthropic preset in Settings → Providers; verify an `update()` test adding an Anthropic endpoint with a fake protocol and an `iced_test` view test showing the preset
- [x] 5.3 Add `#[ignore]` live contract tests (short reply with summarized thinking, a second turn resending the signed block, Off on a model that thinks by default, list models; the tool call is 4.3) using `ANTHROPIC_API_KEY` via the change 5 test helper; verify they skip without a key and print no key values (the live run is open: see the execution plan)
- [x] 5.4 Add the Anthropic section (key URL, thinking display, effort, overload behaviour, which models accept temperature) to `docs/providers.md`; verify it matches the settings form
