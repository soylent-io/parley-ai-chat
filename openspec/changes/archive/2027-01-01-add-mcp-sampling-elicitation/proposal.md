# Proposal

## Why

Some MCP servers need something back from the client while they work: a model completion (sampling) or input from the user (elicitation: a form, or an out-of-band step in the browser). Without them those servers fail or degrade. Both are required for milestone M4, after the first release (`openspec/references/execution-plan.md`).

## What Changes

- Input requests from servers in both protocol generations: server-initiated requests (MCP 2025-11-25 and earlier) and `input_required` results (MRTR, 2026-07-28) on `tools/call`, `prompts/get` and `resources/read`, routed to one broker.
- Sampling: capability declared per server (without tool use or context inclusion); an approval card showing the server, messages, system prompt, max tokens and the chosen model, editable before sending; Approve once / Always allow for this server / Deny; model chosen from `modelPreferences` hints with the user's override; run through `ChatProtocol` without tools; the reply shown for review before it is returned; per-server rate and token limits; usage shown on the tool card.
- Elicitation: form mode rendered from the requested JSON Schema subset with validation and defaults, Accept / Decline / Cancel; URL mode with the full URL, highlighted domain and explicit consent before opening the browser; warning not to enter secrets in forms.
- Requests appear on the tool card (or picker/prompt sheet) that triggered them; otherwise in a "Server requests" sheet; with the window closed (Dock mode) the Dock icon asks for attention and the request waits.
- Roots are a non-goal (deprecated in MCP 2026-07-28).

## Capabilities

### New Capabilities
- `mcp-sampling-elicitation`: answering MCP server requests for model completions and user input, with user review, limits and security checks.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-mcp`: `input` module (MRTR driver, `ClientHandler` request handlers, `InputBroker` channel to the app), `sampling` (request mapping, model selection, limits), `elicitation` (schema → form spec, validation, URL checks); per-server client capabilities.
- `parley-core`: `McpServer` gains `sampling: Off | Ask | AlwaysAllow`, `sampling_model: Auto | Fixed { endpoint_id, model }`, `sampling_max_tokens`, `elicitation: bool`; `ToolResult` gains optional `inputs` (kind, outcome, model, usage) for display.
- `parley-app`: `src/ui/chat/input_request.rs` (sampling and elicitation cards, reused in the requests sheet), Dock attention request via `parley-platform`.
- `rmcp` feature `elicitation`; sampling types are `#[deprecated]` in `rmcp` (used with `#[allow(deprecated)]`). Dependency: `idna` (Punycode display).
