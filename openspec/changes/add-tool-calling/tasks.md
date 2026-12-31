# Tasks

## 1. Types and registry

- [ ] 1.1 Add `parley-core::tools` (`ToolSpec`, `ToolDef`, `Approval`, `ToolOutput`, `ToolContent`, `ToolError`, `ToolRegistry`) and `FakeToolRegistry` behind feature `test-support`; use the reserved `Tool` role and tool parts from change 4, adding `invalid_input`, `ResultContent` and `outcome`; verify serde round-trip tests for each part and a fake test with scripted output, error and delay
- [ ] 1.2 Add `ChatRequest.tools`, `Capabilities.tools`, `Part::ToolUse`/`ToolResult`, `Role::Tool`, `ChatEvent::ToolCallStart`/`ToolCall`, `StopReason::ToolUse` in `parley-providers` (re-export `ToolSpec`); reject names outside `^[a-zA-Z0-9_-]{1,64}$` with `Unsupported`; verify unit tests for valid and invalid names

## 2. Request building

- [ ] 2.1 Extend `chat::build_request`: tools only when `capabilities.tools` and the registry offers tools, orphan closing with "Tool call was not run.", flattening when no tools are sent, turn snapshot of model and params; verify table-driven tests for each rule, incl. a stopped step and a model switch to a model without tools
- [ ] 2.2 Map requests to genai (`Tool`s, capture options, assistant parts with paired `ReasoningContent`/`ThoughtSignature`, unsigned thinking dropped, redacted thinking as `Custom`, `ToolCall` parts, `invalid_input` as `{}`, `ToolResponse`s with `Error: ` prefix, result images as a following user message or placeholder, reasoning echo per preset only when tools are sent); verify table-driven unit tests on the built genai `ChatRequest`
- [ ] 2.3 Verify the wire bodies genai produces from 2.2 with wiremock request matchers: Anthropic (thinking + signature before `tool_use`, `tool_result` blocks before text, a user image message after tool results accepted), OpenAI (`tool_calls`, `role: tool`), DeepSeek (`reasoning_content` incl. empty), Qwen and Ollama native; fix deviations inside the mapping (e.g. `Custom` parts)

## 3. Streaming

- [ ] 3.1 Map genai stream events: first `ToolCallChunk` per call id → `ToolCallStart`, captured calls at `End` → `ToolCall` before `Done` (object, empty → `{}`, non-object → `invalid_input`), stop reason mapping incl. `stop` with calls and `MaxTokens`; verify unit tests on synthetic genai events
- [ ] 3.2 Verify end to end with wiremock SSE/NDJSON fixtures under `tests/fixtures/{anthropic,openai,ollama}/tools/`: Anthropic one call, two parallel calls, thinking + call, empty input, invalid JSON, call cut by `max_tokens`; OpenAI parallel calls; DeepSeek with reasoning; Qwen; Ollama native complete calls; and that dropping the stream mid-call closes the connection
- [ ] 3.3 `Capabilities.tools` per preset (static table, Ollama `/api/show` `tools`, Anthropic true); verify table tests and an Ollama wiremock test with and without `tools`
- [ ] 3.4 Add `#[ignore]` live contract tests with one echo tool for Anthropic, OpenAI, DeepSeek (thinking on, two steps), Qwen and Ollama using the change 5 `.env` helper; verify they skip without keys and print no key values
- [ ] 3.5 Document the stream contract additions (`ToolCallStart`, `ToolCall`, orphan rule) in rustdoc; verify `cargo doc -p parley-providers` builds without warnings

## 4. Tool loop

- [ ] 4.1 Add pure `chat::tool_loop` (states, sequential calls, approval outcomes, deny text, invalid and unknown calls, error results, per-turn limit with Continue, Stop outcomes); verify table-driven transition tests for every scenario in `specs/tool-calling/spec.md`
- [ ] 4.2 Wire the loop into `ActiveReply` in `parley-app`: steps as separate assistant messages, `Tool` message inserted with the first result and updated per result, next step with the snapshot, abort handles for stream and running call, Send→Stop for the whole turn; verify `update()` tests with a fake `ChatProtocol` and `FakeToolRegistry` for a two-step turn, deny, failure, limit + Continue, Stop at approval, Stop while running, Retry of a failed step and a session switch mid-turn
- [ ] 4.3 Add setting `tools.max_calls_per_turn` (default 25, 1–200) to the Settings window; verify a settings round-trip test and clamping tests

## 5. Chat view

- [ ] 5.1 Add `src/ui/chat/tool_card.rs` (collapsed card with name and status, expanded arguments/result with 4 KB "Show all", thumbnails or chips for images, Copy buttons, approval buttons, elapsed time ticking only while running); hide `Tool` rows; verify `iced_test` tests for every status and an `update()` test that Copy writes the arguments
- [ ] 5.2 Show the "does not support tools" hint above the composer; verify `iced_test` tests with tools available on a model with and without tool support
- [ ] 5.3 Measure idle CPU with a finished tool turn open (`PARLEY_BACKGROUND=1`); verify ~0% and record the number in the PR
- [ ] 5.4 Document tool calls, approvals, the limit and Stop in `docs/tools.md`; verify each step against the running app with the fake registry enabled in a debug build

## 6. Model picker and editing

- [ ] 6.1 Add the tools icon and "No tools" mark to change 11's picker from `capabilities.tools`; verify `update()` tests for the scenarios in `specs/model-selection/spec.md` incl. a switch during a tool turn
- [ ] 6.2 Extend change 13's `plan_edit`/`plan_regenerate` (counts without `Tool` messages, active reply includes approval and running tool); verify unit tests for a reply with two tool steps (no orphan `ToolUse`/`ToolResult`) and `update()` tests with `FakeToolRegistry` that a regenerated tool reply asks for approval again
