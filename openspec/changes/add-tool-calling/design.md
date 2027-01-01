# Design

## Context

Tool loop, domain model (`Tool` role, `ToolUse`/`ToolResult` parts) and the protocol sketch are in `openspec/references/architecture.md`. Protocol types come from change 5 (enums `#[non_exhaustive]`, request/capability structs `Default`, so this change only adds), the store (parts as JSON, `Tool` role and tool parts reserved) from change 4, sending/streaming and `ActiveReply` from change 8, the model picker from change 11, edit and regenerate from change 13. Tools come from a `ToolRegistry`; change 18 implements it for MCP. Requirements are in `specs/tool-calling/spec.md`.

Protocols are implemented on `genai` 0.7.x (pinned) behind `ChatProtocol` (maintainer decision). This change maps tools inside that genai-based protocol; nothing outside `parley-providers` sees genai types.

This change covers Gemini, OpenRouter, Groq, Ollama and Custom. Anthropic (change 6) and OpenAI, DeepSeek and Qwen (change 23) come later and bring their own tool mapping, built on the types and the loop from here; facts about them below are kept because the types must fit them.

Facts relied on (checked 2026-12):
- `genai` 0.7.6: `Tool::new(name).with_description(..).with_schema(json)`; `ChatRequest::with_tools`; `ToolCall { call_id, fn_name, fn_arguments: Value, thought_signatures }`; `ToolResponse { call_id, fn_name, content: String }` (text only, no `is_error`, no images); `ContentPart::{Text, Binary, ToolCall, ToolResponse, ThoughtSignature, ReasoningContent, Custom}`; `ChatRole::Tool` messages become an Anthropic user `tool_result` message. Stream: `ChatStreamEvent::ToolCallChunk` carries partial arguments (Anthropic: accumulated partial JSON as `Value::String`); complete calls only via `StreamEnd::captured_tool_calls()` with `ChatOptions::with_capture_tool_calls(true)`; unparseable arguments stay `Value::String(raw)` (no error); `StreamEnd.captured_stop_reason` is `StopReason::ToolCall` for Anthropic `tool_use`. Anthropic thinking is echoed from paired `ReasoningContent` + `ThoughtSignature` parts in the assistant message (a count mismatch drops all thinking blocks; `Custom` parts are echoed raw); the OpenAI-compatible adapter echoes `ReasoningContent` as `reasoning_content` for DeepSeek/Kimi.
- Gemini: calls are `functionCall` parts, results `functionResponse` parts. A call may carry a `thoughtSignature`, which newer models require back with the same call; genai reads it into `ToolCall.thought_signatures` and sends it from there, and puts all results of a step into one `user` turn. Gemini accepts only a subset of JSON Schema (*verify* what genai does with `$schema`, `$ref`, `additionalProperties`, `anyOf`).
- OpenRouter: the models list names `tools` in `supported_parameters` (`models.rs` already reads that field for reasoning).
- Anthropic API: tool names up to 128 chars; all `tool_result` blocks of a step go in the next user message before any text; signed thinking must be echoed with the `tool_use` step; one thinking config per turn including its tool steps; `tool_choice` `any`/`tool` is rejected on current models.
- OpenAI Chat Completions: names `^[a-zA-Z0-9_-]{1,64}$`; `role: tool` content is text only. DeepSeek: with `tools`, earlier `reasoning_content` must be sent back (400 otherwise). Qwen: the tool turn's thinking is sent back. Ollama: `tool_choice` unsupported; `/api/show` lists `tools` in `capabilities` (genai uses Ollama's native API).

## Goals / Non-Goals

**Goals:**
- One provider-neutral tool model; every protocol difference stays in `parley-providers`.
- A tool never runs without the user's consent unless they chose "Always allow" for it.
- The history sent to a provider is always valid, even after Stop, a crash or a model switch.

**Non-Goals:**
- MCP, tool sources and per-session tool selection (change 18); OAuth (change 19).
- Server tools (web search, code execution), `tool_choice`, strict schemas, genai's `eager_input_streaming`.
- Parallel tool execution, branching, editing tool results.

## Decisions

### Types
- `parley-core::tools`: `ToolSpec { name, description, input_schema: Value }` (domain type so the registry can return it; `parley-providers` re-exports it), `Approval { Ask, AlwaysAllow }`, `ToolDef { spec, approval, display_name }`, `ToolOutput { content: Vec<ToolContent>, is_error }`, `ToolContent { Text(String), Image { media_type, bytes } }`, `ToolError` (`#[non_exhaustive]` enum, `Failed(String)`; change 19 adds `AuthRequired`).
- Store parts (change 4 reserved them): `ToolUse { id, name, input, invalid_input: Option<String>, signatures: Vec<String> }` on assistant messages; `ToolResult { tool_use_id, content: Vec<ResultContent>, is_error, outcome }` on one `Tool` message per assistant step, holding the results of all its calls in call order. `ResultContent { Text, Attachment(AttachmentId) }`; images are stored through the attachment store and linked to the tool message, so change 4's GC covers them. `outcome` = `Ok | Error | Denied | Stopped | NotRun | LimitReached` (display only; providers see `is_error` and text). `signatures` are Gemini's thought signatures of the call, opaque and never shown. New optional fields need no migration.
- `parley-providers`: `ChatRequest.tools: Vec<ToolSpec>`, `Capabilities.tools: bool`, `Part::ToolUse`/`Part::ToolResult`, `Role::Tool` in `ChatMessage`, `ChatEvent::ToolCallStart { id, name }` (card appears while arguments stream) and `ChatEvent::ToolCall { id, name, input, invalid_input, signatures }` (complete call), `StopReason::ToolUse`.
- `ToolSpec.name` must match `^[a-zA-Z0-9_-]{1,64}$` (strictest provider); the request builder rejects others with `Unsupported`. Change 18 produces conforming names.

### ToolRegistry
```rust
#[async_trait]
pub trait ToolRegistry: Send + Sync {
    fn tools(&self, session: SessionId) -> Vec<ToolDef>;         // cached, sync
    async fn call(&self, session: SessionId, name: &str, input: Value) -> Result<ToolOutput, ToolError>;
    fn set_approval(&self, name: &str, approval: Approval);       // "Always allow" (persisted by the implementation)
}
```
Cancellation is dropping the `call` future (abort handle). `FakeToolRegistry` (feature `test-support`) returns scripted outputs, errors and delays and records calls. Until change 18 the app uses an empty registry, so no tools are sent.

### Request building (`parley-core::chat::build_request`, pure)
- Tools are sent when `capabilities.tools` and the registry offers any; otherwise `tools` is empty.
- **Orphan closing:** every `ToolUse` without a matching `ToolResult` (crash, Stop before results were written, `max_tokens` mid-call) gets a synthesized result `is_error: true`, "Tool call was not run." Providers reject unanswered calls.
- **Flattening:** when no tools are sent but the history has tool parts, `ToolUse` becomes assistant text `[Called tool <name> with <json, ≤ 2 KB>]` and `ToolResult` becomes user text `[Result of <name>: <text, ≤ 4 KB>]`; Anthropic rejects tool blocks without `tools`, OpenAI-compatible servers without tool support reject `role: tool`.
- Params and model are snapshotted at turn start and reused for every step of the turn (Anthropic: one thinking config per turn; change 11 switches apply from the next user message).

### Mapping to genai (`parley-providers`, pure where possible)
- **Request:** each `ToolSpec` → `Tool::new(name).with_description(..).with_schema(..)`; no `tool_choice`, no `strict`. `ChatOptions` always set `capture_tool_calls`, `capture_reasoning_content`, `capture_content` and `capture_usage`.
- **Assistant message** (from stored parts, in stored order): thinking as today (the protocol decides what to send); text → `Text`; `ToolUse` → `ToolCall { call_id, fn_name, fn_arguments, thought_signatures }` (`invalid_input` sent as `{}`). Signatures go back only to the model that made the call; for others genai's Gemini adapter has a value that skips the check (*verify*). Change 6 adds Anthropic's signed thinking before the calls.
- **Tool message** → one `ChatRole::Tool` message with a `ToolResponse` per result in call order. genai has no `is_error`, so error results are sent as text prefixed `Error: `. Images: genai's `ToolResponse` is text-only, so images follow as one user message with `Binary` image parts and the text "Images returned by <tool>" when `capabilities.images`, else a placeholder text in the result.
- **Reasoning echo** (only when tools are sent): Ollama: on assistant messages of the current turn; OpenRouter, Groq and Custom: never. Change 23 adds DeepSeek and Qwen.
- **Stream:** first `ToolCallChunk` per `call_id` → `ChatEvent::ToolCallStart { id, name }`; later chunks ignored. At `End`, each `captured_tool_calls()` entry → `ChatEvent::ToolCall` before `Done`: object → `input`; `Value::String("")` or `Null` → `{}`; any other non-object → `input: {}`, `invalid_input: Some(raw)`. Stop reason: genai `ToolCall` → `StopReason::ToolUse`; any other reason with captured calls (servers reporting `stop`) → `ToolUse`; `MaxTokens` with calls → `MaxTokens` (calls still emitted; a cut-off call's invalid input is answered with an error result).
- **`Capabilities.tools`:** Gemini from the static table (`gemini-*` chat models true, `gemma-*` *verify*); OpenRouter from `supported_parameters`; Groq from the static table; Ollama from `/api/show` `tools`; Custom and unknown → true (the server's error is shown if wrong).

### Tool loop (`parley-core::chat::tool_loop`, pure state machine; app executes effects)
Turn states: `Streaming(step)` → on `Done`: no tool calls → `Finished`; tool calls → for each call in order: `AwaitingApproval(call)` if policy `Ask` → `Running(call)` → result; after the last call the next `Streaming` step starts with the same snapshot. The step's `Tool` message is inserted with the first result and updated after each further one, so a crash keeps every result already produced. `ActiveReply` (change 8, registered in the `InFlight` registry of change 3) holds the whole turn, so Stop, session switches and Dock mode treat a turn like a reply.
- Assistant text and tool calls of one step are one assistant message (own usage and model).
- Approval: card shows arguments and **Allow once / Always allow for this tool / Deny**. Always allow calls `registry.set_approval` and runs. Deny → result `is_error`, "The user denied this tool call.", outcome `Denied`; the loop continues so the model can react.
- Calls run sequentially in model order (approvals one at a time, deterministic results order).
- Tool errors (`ToolError`, or `ToolOutput.is_error`) → `is_error` result with the error text; the loop continues.
- `invalid_input` → not run, `is_error` "Arguments were not valid JSON: <parse error>".
- A call to a name not offered in this turn → not run, `is_error` "Unknown tool".
- Limit: `tools.max_calls_per_turn` (settings, default 25, 1–200). When reached, remaining calls of the step get `is_error` "Not run: tool call limit reached" (outcome `LimitReached`) and the turn ends with a **Continue** button that starts a new step with a fresh budget.
- `StopReason::MaxTokens` with calls → calls with valid input run, cut-off calls get the invalid-input error, and the loop proceeds.
- Stop: aborts the stream, the pending approval or the running call (dropping the future); every unresolved call of the step gets `is_error` "Stopped by the user" (outcome `Stopped`) and the turn ends. A failed step keeps change 8's Retry, which resends the history and so continues the loop.
- Send is replaced by Stop for the whole turn; the next user message starts a new turn.

### Chat view
- Tool messages are not rendered as rows; each `ToolUse` part renders a card in its assistant message, joined with its result by `tool_use_id`.
- Card (collapsed by default, expanded while awaiting approval): tool display name, status (Waiting for approval · Running… elapsed · Done · Error · Denied · Stopped · Not run), chevron. Expanded: arguments as pretty JSON code block, result text (first 4 KB, "Show all"), image thumbnails (change 9's thumbnail view when present, else file chip), Copy buttons for arguments and result.
- Hint above the composer when the registry offers tools for the session but `capabilities.tools` is false: "<model> does not support tools; tools are off for this chat."
- Running state ticks once per second only while a call runs (idle CPU stays ~0% otherwise).

### Model picker (change 11)
Models whose `capabilities.tools` is true show a small tools icon in the list. When the session has tools available and the selected model lacks tool support, the picker shows "No tools" next to the model and the composer hint applies; the switch is not blocked, earlier tool calls are sent as text (flattening). A running tool turn keeps its model and parameters for all steps (turn snapshot); a switch applies from the next user message.

### Edit and regenerate (change 13)
Change 13 already removes whole replies (everything after a user message up to the next one), so tool steps and `Tool` messages are removed with their reply and no `ToolUse` is left without its result. This change adds: confirmation counts exclude `Tool` messages (they are not rows); deleted `Tool` messages take their result images to attachment GC; "reply active" includes awaiting approval and running a tool; a regenerated reply does not replay earlier calls, its new calls go through approval again (Always allow tools run without asking, documented).

## Risks / Trade-offs

- [Gemini rejects a tool's schema] → the mapping drops what Gemini does not know, tested with schemas as MCP servers send them; change 18 brings real ones.
- [Reasoning echo rules change] → data in the preset quirk table; `#[ignore]` contract tests per preset catch it.
- [genai behavior not confirmed: drop of the stream closing the request, `captured_stop_reason` without extra flags, a user image message after Gemini tool results, Ollama reasoning echo] → each is covered by a wiremock request/stream fixture test or a contract test in tasks.md; a failure is fixed inside the genai mapping (e.g. `Custom` parts) or reported upstream.
- [genai `ToolResponse` has no `is_error`] → error text prefix; models handle it in practice; revisit when genai adds the flag.
- [Custom servers that reject `tools`] → error shown with the provider message; per-session tool toggle (change 18) turns tools off.
- [Sequential execution is slower with many independent calls] → simpler approvals and deterministic order; parallel execution can come later.
- [Large tool outputs grow requests and the database] → size limits are applied by the registry (change 18); display truncates at 4 KB.

## Open Questions

- Default for `tools.max_calls_per_turn` (25 proposed).
