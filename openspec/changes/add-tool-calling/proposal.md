# Proposal

## Why

MCP comes after the first release (milestone M4 in `openspec/references/execution-plan.md`). Before any MCP server can be used, models must be able to call tools: every provider's protocol needs tool definitions and streamed tool calls, the store needs tool messages, and the app needs a tool loop with user approval. MCP itself (change 18) then only supplies the tools.

## What Changes

- `ToolSpec` (name, description, JSON Schema) in `ChatRequest.tools`; `Capabilities.tools`; `ChatEvent::ToolCallStart` and `ChatEvent::ToolCall` assembled from streamed argument deltas; `StopReason::ToolUse` (tool loop design in `openspec/references/architecture.md`).
- Mapping to `genai` 0.7 inside the genai-based protocol: `Tool`, captured `ToolCall`s from the stream (`ToolCallChunk` for early cards), `ToolResponse` tool messages, Gemini's thought signatures and OpenRouter's reasoning details kept with their calls. Covers the providers the app has: Gemini, OpenRouter, Groq, Ollama and Custom. Anthropic's tool mapping comes with change 6, that of OpenAI, DeepSeek and Qwen with change 23.
- Store: uses the `Tool` role and `ToolUse`/`ToolResult` parts reserved by change 4; images in tool results are attachments of the tool message.
- `ToolRegistry` trait in `parley-core` with a scripted fake; MCP implements it in change 18.
- Tool loop in the app: approval prompt (Allow once / Always allow for this tool / Deny), per-turn tool-call limit with Continue, Stop cancels the stream, a pending approval or a running tool, tool errors become `is_error` results.
- Chat view: collapsible tool call cards (name, arguments, result, status) and a hint when the model does not support tools (tools then are not sent).
- Model picker (change 11): tools mark per model, "No tools" mark; a tool turn keeps its model.
- Edit and regenerate (change 13) extended to replies with tool steps.
- Linear history only.

## Capabilities

### New Capabilities
- `tool-calling`: tool definitions and calls with every provider, tool messages, the approval-gated tool loop, and tool call display.

### Modified Capabilities
- `model-selection`: tool-capable models marked; tool turns keep their model.
- `message-editing`: edit and regenerate replace whole replies including tool calls and results.

## Impact

- `parley-core`: `tools` module (`ToolSpec`, `ToolRegistry`, `ToolOutput`, `Approval`, fake behind `test-support` feature), `chat::build_request` (tool parts, orphan closing, flattening), `chat::tool_loop` (pure turn state machine).
- `parley-core::llm`: `ChatRequest.tools`, `Capabilities.tools`, new `ChatEvent`/`StopReason` variants.
- `parley-providers`: genai mapping module `tools.rs`; wiremock fixtures in the presets' folders under `tests/fixtures/`.
- `parley-app`: `src/ui/chat/tool_card.rs`, turn handling in the chat state, setting `tools.max_calls_per_turn`.
- `parley-app`: model picker marks (`src/ui/models.rs`, in the message bar); `chat::plan_edit`/`plan_regenerate` counting and tests (change 13).
- Builds on changes 4, 5, 8, 11, 13; independent of change 9. No new dependencies (genai comes with change 5).
