# Design

## Context

Tool loop, domain model (`Tool` role, `ToolUse`/`ToolResult` parts) and the protocol sketch are in `openspec/references/architecture.md`. Protocol types come from change 5 (enums `#[non_exhaustive]`, request/capability structs `Default`, so this change only adds), the store (parts as JSON, `Tool` role and tool parts reserved) from change 4, sending/streaming and `ActiveReply` from change 8, the model picker from change 11, edit and regenerate from change 13. Tools come from a `ToolRegistry`; change 18 implements it for MCP. Requirements are in `specs/tool-calling/spec.md`.

Protocols are implemented on `genai` 0.7.x (pinned) behind `ChatProtocol` (maintainer decision). This change maps tools inside that genai-based protocol; nothing outside `parley-providers` sees genai types.

This change covers Gemini, OpenRouter, Groq, Ollama and Custom. Anthropic (change 6) and OpenAI, DeepSeek and Qwen (change 23) come later and bring their own tool mapping, built on the types and the loop from here; facts about them below are kept because the types must fit them.

Facts relied on (checked 2026-12):
- `genai` 0.7.6: `Tool::new(name).with_description(..).with_schema(json)`; `ChatRequest::with_tools`; `ToolCall { call_id, fn_name, fn_arguments: Value, thought_signatures }`; `ToolResponse { call_id, fn_name, content }` (sent as text, no `is_error`, no images). `ChatStreamEvent::ToolCallChunk` carries a partial call from OpenAI-compatible servers and a complete one from Gemini and Ollama. Calls merged from chunks come only via `StreamEnd::captured_content` with `ChatOptions::with_capture_tool_calls(true)`; arguments that are not JSON stay `Value::String(raw)`. `StopReason::ToolCall` stands for `tool_calls`, `tool_use` and `function_call`.
- Gemini: the schema goes unchanged into `parametersJsonSchema`, which takes JSON Schema including `$ref`, `additionalProperties` and `anyOf`, so nothing is removed from it. A call may carry a `thoughtSignature`, which newer models require back with the same call. genai gives each chunk its own signature, but `StreamEnd` adds all signatures of the reply to the first call without one, so calls are built from the chunks. Signatures of calls also arrive as thought signature chunks. For Gemini 3 and later genai adds the value that skips the check to the first unsigned call of a step. Results of a step that follow each other go into one `user` turn.
- Call ids: Gemini often sends none; genai then makes `call#<name>#<n>`, counting from 0 again in each chunk, and does not send such ids back. For a missing id of an OpenAI-compatible server it makes `call_<index>`, which repeats in each step; a server may also send an empty id. So ids are made unique within a step, and a result belongs to a call of the message before it, never to one found by id in the whole history.
- Ollama (native API): genai sends only the last `ToolResponse` of a message, so each result is its own message. It sends neither the tool's name nor an id, and drops reasoning from requests: the reasoning of a turn cannot be sent back.
- OpenRouter: the models list names `tools` in `supported_parameters`. Its `reasoning_details` must be sent back unchanged for Gemini 3 and other reasoning models between tool steps; genai captures them as `Custom` parts (with `capture_reasoning_content`) and sends such parts back.
- OpenAI-compatible: genai adds `strict: false` to each function and no `tool_choice`.
- `gemma-4-*` supports function calling in the Gemini API (checked 2027-01); older Gemma models do not.
- Anthropic API: tool names up to 128 chars; all `tool_result` blocks of a step go in the next user message before any text; signed thinking must be echoed with the `tool_use` step; one thinking config per turn including its tool steps; `tool_choice` `any`/`tool` is rejected on current models.
- OpenAI Chat Completions: names `^[a-zA-Z0-9_-]{1,64}$`; `role: tool` content is text only. DeepSeek: with `tools`, earlier `reasoning_content` must be sent back (400 otherwise). Qwen: the tool turn's thinking is sent back. Ollama: `/api/show` lists `tools` in `capabilities`.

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
- `parley-core::tools`: `ToolSpec { name, description, input_schema: Value }` (domain type so the registry can return it), `Approval { Ask, AlwaysAllow }`, `ToolDef { spec, approval, display_name }`, `ToolOutput { content: Vec<ToolContent>, is_error }`, `ToolContent { Text(String), Image { media_type, bytes } }`, `ToolError` (`#[non_exhaustive]` enum, `Failed(String)`; change 19 adds `AuthRequired`).
- Store parts (change 4 reserved them): `ToolUse { id, name, input, invalid_input: Option<String>, signatures: Vec<String> }` on assistant messages; `ToolResult { tool_use_id, content: Vec<ResultContent>, is_error, outcome }` on one `Tool` message per assistant step, holding the results of all its calls in call order. `ResultContent { Text, Attachment(AttachmentId) }`; images are stored through the attachment store and linked to the tool message, so change 4's GC covers them. `outcome` = `Ok | Error | Denied | Stopped | NotRun | LimitReached` (display only; providers see `is_error` and text). `signatures` is what the provider needs back with the call, opaque and never shown: Gemini's thought signatures, or for OpenRouter the step's `reasoning_details` as JSON texts on its first call. New optional fields need no migration.
- `parley-core::llm` (the contract `parley-providers` implements): `ChatRequest.tools: Vec<ToolSpec>`, `Capabilities.tools: bool` (true by default, also for model lists cached before this change), `Part::ToolUse`/`Part::ToolResult`, `Role::Tool` in `ChatMessage`, `ChatEvent::ToolCallStart { id, name }` (the card appears while arguments stream; kept in the view only, so a stored message never has an incomplete call) and `ChatEvent::ToolCall { id, name, input, invalid_input, signatures }` (complete call), `StopReason::ToolUse`.
- `ToolSpec.name` must match `^[a-zA-Z0-9_-]{1,64}$` (strictest provider); the request builder rejects others with `Unsupported`. Change 18 produces conforming names.

### ToolRegistry
```rust
#[async_trait]
pub trait ToolRegistry: Send + Sync {
    fn tools(&self, session: SessionId) -> Arc<[ToolDef]>;       // cached, sync; also called while drawing
    async fn call(&self, session: SessionId, name: &str, input: Value) -> Result<ToolOutput, ToolError>;
    fn set_approval(&self, name: &str, approval: Approval);       // "Always allow" (persisted by the implementation)
}
```
Cancellation is dropping the `call` future (abort handle). `FakeToolRegistry` (feature `test-support`) returns scripted outputs, errors and delays and records calls. Until change 18 the app uses an empty registry, so no tools are sent.

### Request building (`parley-core::chat::build_request`, pure)
- Tools are sent when `capabilities.tools` and the registry offers any; otherwise `tools` is empty.
- **Orphan closing:** every `ToolUse` without a matching `ToolResult` (crash, Stop before results were written, `max_tokens` mid-call) gets a synthesized result `is_error: true`, "Tool call was not run." Providers reject unanswered calls.
- Names of calls in the history are made valid (other characters → `_`, 64 at most, empty → `unknown`): models make up names, and a provider that refuses one would refuse the chat from then on.
- **Flattening:** when no tools are sent but the history has tool parts, `ToolUse` becomes assistant text `[Called tool <name> with <json, ≤ 2 KB>]` and `ToolResult` becomes user text `[Result of <name>: <text, ≤ 4 KB>]`; Anthropic rejects tool blocks without `tools`, OpenAI-compatible servers without tool support reject `role: tool`.
- Params and model are snapshotted at turn start and reused for every step of the turn (Anthropic: one thinking config per turn; change 11 switches apply from the next user message).

### Mapping to genai (`parley-providers`, pure where possible)
- **Request:** each `ToolSpec` → `Tool::new(name).with_description(..).with_schema(..)`; no `tool_choice`. With tools, `ChatOptions` also set `capture_tool_calls`, and for OpenRouter `capture_reasoning_content`.
- **Assistant message:** text → `Text`; `ToolUse` → `ToolCall { call_id, fn_name, fn_arguments, thought_signatures }` (`invalid_input` sent as `{}`). `build_request` keeps signatures only for the model that made the call. genai's made-up Gemini ids (`call#name#0`) are replaced for other providers. For OpenRouter they go back as `Custom` parts. Change 6 adds Anthropic's signed thinking before the calls.
- **Tool message** → one `ChatRole::Tool` message per result, in call order, each with the call's name. genai has no `is_error`, so error results are sent as text prefixed `Error: `. Images follow all results of the step, per result in a user message with `Binary` parts and the text "Images returned by <tool>:" (Ollama gets the texts of a message apart from its images), when `capabilities.images`, else a placeholder text in the result.
- **Reasoning echo:** only OpenRouter's `reasoning_details`; Gemini's is in the signatures; Ollama's is not possible with genai; Groq and Custom get none. Change 23 adds DeepSeek and Qwen.
- **Stream:** first `ToolCallChunk` of a call → `ChatEvent::ToolCallStart { id, name }`. At `End` each call → `ChatEvent::ToolCall` before `Done`, for Gemini and Ollama from the chunks, otherwise from the captured calls: object → `input`; `""` or `Null` → `{}`; anything else → `input: {}`, `invalid_input: Some(raw)`; so is `""` for the last call of a reply that ended with `MaxTokens`. Stop reason: genai `ToolCall` → `StopReason::ToolUse`; any other reason with calls (servers reporting `stop`) → `ToolUse`; `MaxTokens` with calls stays `MaxTokens` (a cut-off call's invalid input is answered with an error result).
- **`Capabilities.tools`:** Gemini from the static table (`gemini-*` chat models and `gemma-4-*` true, older Gemma false); OpenRouter from `supported_parameters`; Groq true except `groq/compound*` and `allam-*`; Ollama from `/api/show` `tools`; Custom and unknown → true (the server's error is shown if wrong).

### Tool loop (`parley-core::chat::tool_loop`, pure state machine; app executes effects)
Turn states: `Streaming(step)` → on `Done`: no tool calls → `Finished`; tool calls → for each call in order: `AwaitingApproval(call)` if policy `Ask` → `Running(call)` → result; after the last call the next `Streaming` step starts with the same snapshot. Calls behind the current one show "Waiting". The step's `Tool` message is inserted with the first result and updated after each further one, so a crash keeps every result already produced. `ActiveReply` (change 8, registered in the `InFlight` registry of change 3) holds the whole turn, so Stop, session switches and Dock mode treat a turn like a reply.
- Assistant text and tool calls of one step are one assistant message (own usage and model).
- Approval: card shows arguments and **Allow once / Always allow for this tool / Deny**. Always allow calls `registry.set_approval` and runs. Deny → result `is_error`, "The user denied this tool call.", outcome `Denied`; the loop continues so the model can react. Decisions in the first half second after a card starts to ask, is uncovered (preview, dialog) or is moved by a click in the chat are ignored, so a double click does not answer it. Late events that move the cards (a file dialog closes, a notice appears, the list snaps to its end) count too; the click that activates the window does not. A tool that is gone when the user allows it is not run ("Unknown tool").
- Calls run sequentially in model order (approvals one at a time, deterministic results order).
- Tool errors (`ToolError`, or `ToolOutput.is_error`) → `is_error` result with the error text; the loop continues.
- `invalid_input` → not run, `is_error` "Arguments were not valid JSON: <parse error>".
- Each step offers what the registry has when it starts (change 18: changes apply from the next step). A call to a name not offered in its step, or gone since → not run, `is_error` "Unknown tool".
- Limit: `tools.max_calls_per_turn` (settings, default 25, 1–200). Every call counts, also denied and invalid ones, so a model that only makes mistakes ends too. When reached, remaining calls of the step get `is_error` "Not run: tool call limit reached" (outcome `LimitReached`) and the turn ends with a **Continue** button that starts a new step with a fresh budget. Continue is also offered when Parley ended between the results and the next step.
- `StopReason::MaxTokens` with calls → calls with valid input run, cut-off calls get the invalid-input error, and the loop proceeds.
- Stop: aborts the stream, the pending approval or the running call (dropping the future); every unresolved call of the step gets `is_error` "Stopped by the user" (outcome `Stopped`) and the turn ends. A failed step keeps change 8's Retry, which replaces only the failed step, resends the history and so continues the loop.
- Send is replaced by Stop for the whole turn; the next user message starts a new turn.

### Chat view
- Tool messages are not rendered as rows; each `ToolUse` part renders a card in its assistant message, joined with its result by `tool_use_id`.
- Card (collapsed by default, expanded while awaiting approval): tool display name, status (Waiting for approval · Running… elapsed · Done · Error · Denied · Stopped · Not run), chevron. Expanded: arguments as pretty JSON code block, result text (arguments and result up to 4 KB each, then "Show all"; while the card asks, the name and the arguments are shown in full), image thumbnails (change 9's thumbnail view when present, else file chip), Copy buttons for arguments and result. Characters that hide or reorder text are shown as codes, so that the user sees what they allow.
- Hint above the composer when the registry offers tools for the session but `capabilities.tools` is false: "<model> does not support tools; tools are off for this chat."
- The text of a card can be selected like the text around it; its buttons do not start a selection.
- Running state ticks once per second only while a call runs (idle CPU stays ~0% otherwise).

### Model picker (change 11)
Models whose `capabilities.tools` is true are marked "Tools" in the list. When the session has tools available and the selected model lacks tool support, the picker shows "No tools" next to the model and the composer hint applies; the switch is not blocked, earlier tool calls are sent as text (flattening). A running tool turn keeps its model and parameters for all steps (turn snapshot); a switch applies from the next user message.

### Edit and regenerate (change 13)
Change 13 already removes whole replies (everything after a user message up to the next one), so tool steps and `Tool` messages are removed with their reply and no `ToolUse` is left without its result. This change adds: confirmation counts exclude `Tool` messages (they are not rows); deleted `Tool` messages take their result images to attachment GC; "reply active" includes awaiting approval and running a tool; a regenerated reply does not replay earlier calls, its new calls go through approval again (Always allow tools run without asking, documented).

### Export
Markdown and PDF name the tools a reply called; `Tool` messages appear only with their images. JSON has everything.

## Risks / Trade-offs

- [Gemini rejects a tool's schema] → the schema is sent unchanged and the provider's error is shown; the live test uses a schema as MCP servers send them; change 18 brings real ones.
- [Ollama models lose their reasoning between tool steps] → not possible with genai; they see their calls and the results. Revisit with a newer genai.
- [Reasoning echo rules change] → data in the preset quirk table; `#[ignore]` contract tests per preset catch it.
- [genai behavior not confirmed: drop of the stream closing the request, `captured_stop_reason` without extra flags, a user image message after Gemini tool results] → each is covered by a wiremock request/stream fixture test or a contract test in tasks.md; a failure is fixed inside the genai mapping (e.g. `Custom` parts) or reported upstream.
- [genai `ToolResponse` has no `is_error`] → error text prefix; models handle it in practice; revisit when genai adds the flag.
- [Custom servers that reject `tools`] → error shown with the provider message; per-session tool toggle (change 18) turns tools off.
- [Sequential execution is slower with many independent calls] → simpler approvals and deterministic order; parallel execution can come later.
- [Large tool outputs grow requests and the database] → size limits are applied by the registry (change 18); display truncates at 4 KB.

## Open Questions

None; the default of `tools.max_calls_per_turn` is 25.
