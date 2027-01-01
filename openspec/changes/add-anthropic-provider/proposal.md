# Proposal

## Why

Anthropic is the one preset that does not speak OpenAI Chat Completions. genai's Anthropic adapter covers the Messages wire format and streaming; Parley still has to configure it per request (thinking, effort, max tokens), round-trip signed thinking blocks, map overloads and errors to its taxonomy, and get model capabilities that genai does not expose.

## What Changes

- The Anthropic preset in `parley-providers`, implemented with genai's `AdapterKind::Anthropic` behind `ChatProtocol` from `add-provider-framework` (see `openspec/references/architecture.md`).
- API version: genai's `anthropic-version: 2023-06-01`, sent by Parley through `ChatOptions.extra_headers`, so that a newer one is a change of one constant. Temperature is offered only on models that accept it.
- Thinking and effort built by Parley from the models list and sent through `extra_body` (adaptive thinking + `output_config.effort` on newer models, `budget_tokens` on older ones), with summarized thinking requested whenever thinking runs. genai's own rules go by model name and are wrong for current models.
- Signed thinking round trip: at the end of a reply `ChatEvent::Blocks` has its thinking blocks and their place among text and calls; they, are stored as thinking parts, and are resent as genai `ThoughtSignature` + `ReasoningContent` pairs to the same model; redacted blocks as genai `Custom` parts. If Anthropic rejects them because the conversation before them changed, the request is sent again without them, those of a running tool turn last.
- Overloaded (HTTP 529 and in-stream `overloaded_error`), rate limits and Anthropic error types mapped to the shared taxonomy.
- Models list with capabilities from a thin hand-written `GET /v1/models` (all pages), because genai's model listing returns only ids of the first page.
- Tool calls on Anthropic, on top of change 17: definitions, streamed calls, results, and signed thinking sent back before the calls of a step.
- The Anthropic preset becomes selectable in Settings → Providers.

## Capabilities

### New Capabilities
- `anthropic-protocol`: talking to the Anthropic Messages API: request configuration, streaming events, thinking, errors and models.

### Modified Capabilities
- `provider-endpoints`: the Anthropic preset; the form says what a preset costs, as not every provider has a free tier.
- `chat-protocol`: what differs for Anthropic in the request mapping, and the resend without rejected thinking.

## Impact

- `crates/parley-providers/src/anthropic/` (`mod.rs`, `options.rs`, `thinking.rs`, `models.rs`), fixtures under `tests/fixtures/anthropic/`.
- `parley-core`: `ChatEvent::Blocks`, `Capabilities.thinking_types` and `temperature_with_thinking`; the stored thinking part gets an optional `redacted`.
- Preset table and `protocol_for` gain the Anthropic entry; no new dependencies.
