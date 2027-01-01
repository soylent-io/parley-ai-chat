# Design

## Context

The protocol trait, `ChatEvent`, error taxonomy, retry wrapper, genai client, `ServiceTarget` building and endpoint settings come from `add-provider-framework`; architecture in `openspec/references/architecture.md`. genai facts below were checked against the `genai` 0.7.6 source (2026-12-01); items marked *verify* need a fixture or contract test. API reference: https://platform.claude.com/docs/en/api/messages.

## Goals / Non-Goals

**Goals:** complete text and thinking streaming for current and recent Claude models; signed thinking survives multi-turn chats; correct handling of overload and rate limits; capabilities from the API.

**Non-Goals:** tool use (change 17 builds on this mapping), server tools, prompt caching controls, citations, beta headers; attachment mapping (change 9, through genai `Binary` parts).

## Decisions

### Target and version
`ServiceTarget { endpoint: "<base_url>/v1/", auth: AuthData::from_single(key), model: ModelIden::new(AdapterKind::Anthropic, id) }`; genai posts to `{endpoint}messages` with headers `x-api-key` and `anthropic-version: 2023-06-01` (hard-coded constant in genai).

Decision: keep `2023-06-01`. It is the version genai's adapter and tests are built for, and it still accepts `temperature` on models that support it. `2026-10-21` would only remove `temperature`/`top_p`/`top_k` and reject `document` blocks in assistant messages and citations in user text, none of which Parley needs. genai merges `ChatOptions.extra_headers` over the adapter's headers, so a newer version is one constant (`ANTHROPIC_VERSION_OVERRIDE`) away; if set, `temperature` becomes unsupported for every Anthropic model. The models call (below) sends the same version.

### Temperature and max tokens
- `capabilities.temperature` mirrors genai's rule for Anthropic sampling parameters: allowed on Opus < 4.7, Sonnet < 5, Haiku < 5 and unknown families; not on newer Opus/Sonnet/Haiku, Fable, Mythos (genai drops it there with a warning). A wiremock body test pins the two rules together.
- `max_tokens` is required by the API and always sent by genai: Parley passes `params.max_tokens`, else the model's `max_tokens` from the models list, else genai's per-family default (4K–128K). Replies stream, so large values are safe.

### Thinking and effort
Mapping from Parley `ReasoningEffort` to genai `ReasoningEffort`, with `capture_reasoning_content` always on (genai then adds `display: "summarized"` to adaptive thinking and keeps signatures):

| Model (from models-list capabilities) | Unset | Low…Max | Off |
|---|---|---|---|
| Adaptive + effort, thinking on by default (Claude 5 family) | **escape hatch:** `extra_body {"thinking": {"type": "adaptive", "display": "summarized"}}`, no effort (model default effort, thinking shown) | same level → genai sends `thinking: {type: adaptive, display: summarized}` + `output_config.effort` (`xhigh`/`max` fall back to `high` where unsupported) | `Zero` → genai sends `thinking: {type: disabled}` when the models list says `disabled` is supported; else **escape hatch** `extra_body {"thinking": {"type": "between_tools"}}` with no effort; else Off is not offered |
| Adaptive + effort, thinking off by default (Opus 4.6–4.8, Sonnet 4.6) | nothing (no thinking) | as above | nothing |
| Manual thinking only (older models) | nothing | `Budget(n)`: low 1 024, medium 8 000, high and above 24 000, capped at `max_tokens − 1 024`; `max_tokens` raised to `n + 4 096` within the model limit when needed → genai sends `thinking: {type: enabled, budget_tokens}` | nothing |
| No thinking | nothing | not offered | not offered |

`Off` with `xhigh`/`max` never occurs: Off sends no effort. genai merges `extra_body` last with a shallow top-level `extend`, so the escape hatch replaces the whole `thinking` object. Both escape hatches are covered by body tests and the contract test (*verify*).

`Capabilities.reasoning` lists `Off` plus the effort levels the models list reports (`capabilities.effort.{low,medium,high,xhigh,max}`), or `Off, Low, Medium, High` for manual-only models.

### Signed thinking round trip
Stream side: genai emits `ReasoningChunk` per `thinking_delta` and `ThoughtSignatureChunk` per `signature_delta` (a signature may arrive in several chunks). Parley's adapter buffers signature chunks and emits one `ChatEvent::ThinkingSignature(sig)` when the next non-signature event or `End` arrives. The chat view assigns it to the thinking part being built and starts a new thinking part for later thinking deltas. With `display: "omitted"` a block has no text and only a signature, giving a part with empty text. At `End`, `captured_content` lists the signed blocks (`ThoughtSignature`, `ReasoningContent` pairs) and redacted blocks (`Custom` parts holding the raw `redacted_thinking` block): Parley checks the count of signatures against what it emitted (mismatch → warning log, signatures of this reply dropped) and emits `ChatEvent::RedactedThinking(raw_json)` per redacted block, stored as `Part::Thinking { text: "", signature: Some(raw_json), redacted: true }`.

Request side: assistant thinking parts are sent only when the request goes to an Anthropic endpoint and the message's model equals the request's model; otherwise dropped. Each signed part becomes `ContentPart::ThoughtSignature(sig)` + `ContentPart::ReasoningContent(text)` (genai's own order), each redacted part `ContentPart::Custom` with the raw block, all before the text, in stored order. Unsigned thinking is never sent, so genai's pairing (a count mismatch drops all thinking blocks) always holds. This needs change 8's `build_request` to pass thinking parts through instead of dropping them; the protocol decides what to send.

### Stream mapping
genai's Anthropic streamer handles the SSE events; Parley maps its output as in change 5, plus:

| Anthropic event | genai | Parley |
|---|---|---|
| `message_start` / `message_delta` usage | merged into `StreamEnd.captured_usage` (`output_tokens_details.thinking_tokens` → reasoning tokens) | `Usage` at end |
| `message_delta.stop_reason` | `captured_stop_reason` | `end_turn`→`EndTurn`, `max_tokens`/`model_context_window_exceeded`→`MaxTokens`, `stop_sequence`→`StopSequence`, `refusal`→`Refusal` |
| `ping` | `Heartbeat` | none (genai's read timeout is reset by the bytes) |
| `error` | `Error::ChatResponse { body }`, stream ends | classified from `error.type` |
| unknown event or block type | logged by genai, skipped | none |
| stream ends without `message_stop` | no `End` | `Network(Closed)` |

### Errors
HTTP errors (genai `HttpError` inside `WebStream`, with headers) and in-stream `error` bodies map by `error.type`: `authentication_error` → `Auth`, `permission_error` → `Permission`, `billing_error` → `Quota`, `not_found_error` → `ModelNotFound`, `request_too_large` → `ContextTooLong`, `invalid_request_error` → `ContextTooLong` when the message mentions the context window or prompt length, else `InvalidRequest`, `rate_limit_error` → `RateLimited { retry_after }`, `api_error`/`timeout_error` → `Server`, `overloaded_error` (HTTP 529 or in-stream) → `Overloaded`. A 429 without `retry-after` (spend cap) is not retried. Retries follow change 5 (before the first event only), so a 529 before the reply is retried and an in-stream overload after text is not. User text for `Overloaded`: "Anthropic is overloaded right now. Try again in a moment." The `request-id` response header is logged with HTTP errors, never shown in the main sentence.

### Models (escape hatch)
genai's `all_model_names` for Anthropic reads one page (API default 20) and returns ids only. Parley calls `GET {base_url}/v1/models?limit=1000` itself on the shared `reqwest` client (same headers), following `has_more`/`last_id` with `after_id`. Each model maps `display_name`, `capabilities.image_input` → `images`, `pdf_input` → `pdf`, thinking types and effort levels → `reasoning` (see above), `max_tokens` → `max_output_tokens`, temperature per the rule above, `system_prompt: true`. Parsing is lenient (`#[serde(default)]`); `capabilities: null` → static fallback. Deprecated models stay listed with "(deprecated)". `verify()` = first page.

### Tools (on top of change 17)
Change 17 brings the types, the loop and the mapping to genai. Added here:
- Assistant messages: each signed thinking part → `ReasoningContent(text)` + `ThoughtSignature(sig)` before the step's `ToolCall`s (empty text allowed for omitted thinking); unsigned thinking is dropped so the pairs always match; redacted thinking → `Custom`. The model never changes within a turn, so every step's signed thinking goes back.
- genai turns `ChatRole::Tool` messages into `tool_result` blocks of a user message. They must come before any text; result images follow as a user message (*verify* that two user messages in a row are accepted). If needed, a `Custom` part can carry a hand-built `tool_result` with `is_error` and images.
- One thinking configuration for the whole turn: change 17's snapshot. No `tool_choice`: current models reject `any` and `tool`.
- A call cut off by `max_tokens` is kept by genai with invalid input; change 17 answers it with an error result.
- `Capabilities.tools` is true.

## Risks / Trade-offs

- [genai's Anthropic model rules (effort, sampling, default max tokens) go stale] → Parley's capabilities come from the models API; body tests show what genai sends; genai upgrades are their own change.
- [Signature buffering diverges from genai's captured blocks] → checked at `End`; on mismatch signatures are dropped for that reply (the model loses prior thinking context, no request fails).
- [Signatures from one model rejected by another] → only resent to the same model; switching models (change 11) drops them.
- [Redacted blocks are emitted at the end, not in their original position] → only matters inside a tool turn (change 17), where they are rare; noted there.
- [Long thinking with no text for minutes] → `ping` bytes keep the read timeout alive; thinking deltas show progress.
