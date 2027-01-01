# Design

## Context

The protocol trait, `ChatEvent`, error taxonomy, retry wrapper, genai client, `ServiceTarget` building and endpoint settings come from `add-provider-framework`; architecture in `openspec/references/architecture.md`. genai facts were checked against the `genai` 0.7.6 source, API facts against Anthropic's docs of 2027-01-01. No key was available: what only a live test can confirm is listed at the end. API reference: https://platform.claude.com/docs/en/api/messages.

## Goals / Non-Goals

**Goals:** complete text and thinking streaming for current and recent Claude models; signed thinking survives multi-turn chats; correct handling of overload and rate limits; capabilities from the API.

**Non-Goals:** the tool loop (change 17), server tools, prompt caching controls, citations, beta headers; attachment mapping (change 9, through genai `Binary` parts).

## Decisions

### Target and version
The base URL is stored without `/v1`; one entered with it works too. `ServiceTarget { endpoint: "<base_url>/v1/", auth: AuthData::from_single(key), model: ModelIden::new(AdapterKind::Anthropic, id) }`; genai posts to `{endpoint}messages` with headers `x-api-key` and `anthropic-version: 2023-06-01` (hard-coded constant in genai).

Decision: keep `2023-06-01`. It is the version genai's adapter and tests are built for, and it still accepts `temperature` on models that support it. `2026-10-21` would only remove `temperature`/`top_p`/`top_k` and reject `document` blocks in assistant messages and citations in user text, none of which Parley needs. genai merges `ChatOptions.extra_headers` over the adapter's headers, and Parley always sends its own constant (`anthropic::VERSION`) this way; for `2026-10-21` `temperature` must then become unsupported for every model. The models call (below) sends the same version.

### Temperature and max tokens
- `capabilities.temperature` is true for Claude 4.6 and older, maximum 1. Newer models reject any other value than 1. The list does not say so; the rule goes by the version in the model id and matches genai's, which would drop the value otherwise. These models accept a temperature only without thinking, so `Capabilities.temperature_with_thinking` is false: `effective_params` leaves it out when an effort is set, and the parameter form says so.
- `max_tokens` is required by the API and always sent by genai: Parley passes `params.max_tokens`, else the model's `max_tokens` from the models list, else genai's per-family default (4K–128K). Replies stream, so large values are safe.

### Thinking and effort
genai maps its `ReasoningEffort` by tables of model names. They are wrong for current models: Off sends `disabled`, which Opus 5.5/5.6 and Sonnet 5.5/5.6 reject, or nothing for Fable, and an unknown newer Sonnet would get a token budget. So genai gets no effort, or `Zero` if the model id ends in an effort word, which genai would else read and cut off; `anthropic_options` builds `thinking` and `output_config` from the capabilities and sends them as `extra_body`, which genai merges last. `capture_reasoning_content` is always on, because genai keeps signatures only then.

`Capabilities.thinking_types` holds the forms the models list reports (`adaptive`, `enabled`, `disabled`, `between_tools`):

| Model | Unset | Low…Max | Off |
|---|---|---|---|
| `adaptive`, thinks by default (Claude 5 and later) | `thinking: {type: adaptive, display: summarized}`, no effort: thinking is shown, the effort stays the model's | the same + `output_config: {effort}` | `{type: disabled}` if listed, else `{type: between_tools}` if listed (Sonnet 5.5), else not offered (Opus 5.5/5.6, Sonnet 5.6, Fable, Mythos) |
| `adaptive`, does not think by default (Opus 4.6–4.8, Sonnet 4.6) | nothing | as above | `{type: disabled}` |
| `enabled` only (Claude 4.5 and older) | nothing | `{type: enabled, budget_tokens: n}`: low 1 024, medium 8 000, high and above 24 000; `max_tokens` is raised to `n + 4 096` within the model's limit, and `n` leaves at least 1 024 of it | `{type: disabled}` |
| No thinking | nothing | not offered | not offered |

Whether a model thinks by default is not in the list: it follows from the version (5 and later, or no version). Off sends no effort, because `disabled` and `between_tools` are rejected with `xhigh` and `max`.

`Capabilities.reasoning` has the listed effort levels, or `Low, Medium, High` for models with budgets, plus `Off` if `disabled` or `between_tools` is listed. Before the list is loaded and for `capabilities: null` a built-in table by family and version gives the same facts.

### Signed thinking round trip
The API wants a reply back exactly as it came: thinking that was edited, moved or dropped from a turn is a 400. Claude writes text before thinking and thinking between calls (also its progress notes, which are thinking blocks), so the order matters. genai loses it: it collects thinking, text and calls apart, and reports redacted blocks nowhere else.

Stream side: thinking deltas are passed on as they come, with an empty line between blocks. `anthropic::layout::Layout` notes from the raw frames (`with_raw_frame_fn`) where each content block starts, and from genai's events its text. `StreamEnd.captured_content` has all signed blocks in order: `ThoughtSignature` + `ReasoningContent`, redacted ones as `Custom` with the raw block. At the end Parley emits one `ChatEvent::Blocks` with thinking, text and calls in their order, by which `apply` arranges the message. A last block that `max_tokens` cut off has no signature: it is shown, but not sent back. If the signed blocks do not fit otherwise, a warning is logged and no blocks are emitted, so the shown text stays and nothing is sent back. A stopped or failed reply has no blocks either; the API accepts messages without them.

Stored: `MessagePart::Thinking { text, signature, redacted }`; a redacted part has the raw block as `signature` and no text. With omitted thinking the text is empty and the signature is sent back all the same.

Request side: thinking parts are sent only to an Anthropic endpoint and only if the message's model is the request's model. Each signed part becomes `ThoughtSignature(sig)` + `ReasoningContent(text)`, each redacted one `Custom`. Unsigned thinking is never sent, so genai's pairing always holds. genai moves the thinking of a message to its front; where thinking follows something else, `thinking::split` therefore begins another assistant message, which the API combines with the one before. Text blocks are not joined, as for the others. Text of only whitespace is left out: Claude may write it between blocks, but the API rejects it.

### Rejected thinking blocks
Newer models (Opus and Sonnet 5.5+, Haiku 5.5, Fable and Mythos 5.1+) tie a thinking block to everything before it: system prompt, tools and earlier messages. Parley only appends to a conversation, and leaves out the blocks of other models in every request alike, so blocks stay valid in normal use. They become invalid when the system prompt changes (change 12), tools change (17) or an attachment is missing. The API then answers 400 "… The block is bound to a different conversation"; the docs say to recognize it by this text. Handled alike: "Invalid `signature` in `thinking` block" for another reason, "Invalid `data` in `redacted_thinking` block" (not in the docs) and "… blocks in the latest assistant message cannot be modified". Other messages that the docs name come from requests Parley does not build.

Decision: if a request fails this way before the first event, it is sent again at once without the thinking of earlier turns, which the docs allow. The running turn, all after the last message of the user, keeps its thinking, because the API wants it with tool results. Only if there was no earlier thinking, or the request is rejected again, that goes too. The beta option `drop_block` would keep the valid blocks, but needs a beta header and adaptive thinking. Blocks are not removed from the store, so each later message of such a chat costs one or two rejected requests. Blocks from another account are dropped by the API without an error.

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
HTTP errors (genai `HttpError`, with headers) and in-stream `error` bodies are mapped by status, or by `error.type` within a stream: `authentication_error` → `Auth`, `permission_error` → `Permission`, `billing_error` → `Quota(Balance)`, `not_found_error` naming a model → `ModelNotFound`, `request_too_large` → `ContextTooLong`, `invalid_request_error` → `ContextTooLong` for "prompt is too long" and "… exceed context limit" (prompt plus `max_tokens`, before Claude 4.5), `Quota(Balance)` if the credit is used up or a spend limit is reached, else `InvalidRequest`; `rate_limit_error` → `RateLimited { retry_after }`, with `details.error_code: enforced_spend_limit_reached` or `contract_spend_limit_reached` → `Quota(Balance)`; `api_error`/`timeout_error` → `Server`, `overloaded_error` (HTTP 529 or in-stream) → `Overloaded`. A 429 without `retry-after` is not retried. Retries follow change 5 (before the first event only), so a 529 before the reply is retried and an in-stream overload after text is not. An error after the first content block is not retried either, though hidden thinking gives no event: the thinking is paid, may have taken minutes, and shown thinking is handled the same way. User text for `Overloaded`: "Anthropic is overloaded right now. Try again in a moment." The `request-id` response header is logged with HTTP errors, never shown.

### Models (escape hatch)
genai's `all_model_names` for Anthropic reads one page (API default 20) and returns ids only. Parley calls `GET {base_url}/v1/models?limit=1000` itself on the shared `reqwest` client (same headers), following `has_more`/`last_id` with `after_id`. Each model maps `display_name`, `capabilities.image_input` → `images`, `pdf_input` → `pdf`, thinking types → `thinking_types`, these and the effort levels → `reasoning` (see above), `max_tokens` → `max_output_tokens`, `max_input_tokens` → `context_window`, temperature per the rule above, `system_prompt: true`. Parsing is lenient: what is missing or `null` comes from the built-in table. Deprecated models (`lifecycle`) stay listed with "(deprecated)". `verify()` asks for one model. No default model is preselected, as for OpenRouter: the choice decides about cost.

### Tools (on top of change 17)
Change 17 brings the types, the loop and the mapping to genai. Added here:
- Assistant messages: thinking, text and calls in the order of the reply (see above). The model never changes within a turn, so every step's signed thinking goes back.
- All results of a step go into one `ChatRole::Tool` message (except for Ollama, where genai sends only the last of a message), which genai turns into one user message of `tool_result` blocks: results in separate messages teach Claude not to call tools in parallel. Result images follow as a user message, which the API combines with it. genai has no `is_error`; as for the other providers the text begins with "Error: ".
- Ids must match `[a-zA-Z0-9_-]+`, so ids of other providers that do not, or that come twice in a chat, are replaced (`parley_1`).
- One thinking configuration for the whole turn: change 17's snapshot. No `tool_choice`: current models reject `any` and `tool`.
- A call cut off by `max_tokens` is kept by genai with invalid input; change 17 answers it with an error result.
- `Capabilities.tools` is true.
- Sending a request again without thinking keeps that of the running turn first (see "Rejected thinking blocks").

## Risks / Trade-offs

- [genai's Anthropic model rules go stale] → only its default `max_tokens`, before the models list is loaded, and its temperature rule are used; body tests show what is sent.
- [Rules by version (thinks by default, temperature) are wrong for a future model] → an unknown one counts as new: adaptive, no temperature.
- [A chat whose system prompt changed has one rejected request per message] → it works; `drop_block` can replace it once it is out of beta.
- [Long thinking with no text for minutes] → `ping` and empty deltas keep the read timeout alive; on Opus 5.6 and Sonnet 5.6 the summary arrives only after the thinking, so "Thought for N s", which counts from the first thinking text, is too short there.

## Only a live test can confirm

- The `thinking` and `output_config` bodies per model are accepted, and the list's thinking types, effort levels and `lifecycle` match.
- Signed blocks are accepted in a second turn, also with empty text, and in a tool turn, where assistant messages in a row are combined.
- The texts of the 400s for rejected thinking, for used-up credit and for a self-set spend limit, and the shape of the spend-cap 429.
- Real streams have blocks, empty deltas and usage as in the docs, from which the fixtures were written.
