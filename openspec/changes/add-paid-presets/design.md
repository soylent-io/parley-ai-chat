# Design

## Context

`ChatProtocol`, the genai client, `chat_options()`, the error taxonomy, the preset table, Settings → Providers and the test helpers come from change 5 (`add-provider-framework`); architecture in `openspec/references/architecture.md`. This change adds three rows and their quirks; it does not change the trait. Attachment rows for change 9 are listed here so both changes agree.

genai facts were checked against the `genai` 0.7.6 source (crates.io, 2026-12-01). Items marked *verify* must be confirmed by tests.

## Goals / Non-Goals

**Goals:** OpenAI, DeepSeek and Qwen behave like the free presets: same settings flow, same error sentences, reasoning control where the model has it.

**Non-Goals:** OpenAI Responses-only features (stored responses, built-in tools), Qwen's DashScope-native API, cost display, a US Model Studio region (open question).

## Decisions

### Presets

| Preset | genai `AdapterKind`, default base URL | What genai already does | What Parley adds |
|---|---|---|---|
| OpenAI | `AdapterKind::from_model(id)` → `OpenAI` or `OpenAIResp` (genai routes Responses-only models, e.g. some `gpt-5*`, to the Responses API), `https://api.openai.com/v1` | `max_completion_tokens` for `gpt-5*`, `gpt-6*`, `o*`; drops `temperature`/`top_p` on reasoning models; `reasoning_effort` keywords (`none`…`max`, `minimal`); `stream_options.include_usage` when `capture_usage` | nothing; system prompt goes as role `system` (genai never sends `developer`; OpenAI still accepts `system`) |
| DeepSeek | `DeepSeek` (OpenAI pass-through with managed thinking), `https://api.deepseek.com` | Off → `thinking: {type: disabled}`; a level → `thinking: {type: enabled}` + `reasoning_effort`; parses `reasoning_content` | clamp levels to `low`/`high`/`max` via capabilities |
| Qwen | `QwenCloud` (International, `https://dashscope-intl.aliyuncs.com/compatible-mode/v1`) or `Aliyun` (China, `https://dashscope.aliyuncs.com/compatible-mode/v1`); plain OpenAI pass-through | parses `reasoning_content`, usage | no `reasoning_effort` (DashScope uses `enable_thinking`); `extra_body: {"enable_thinking": bool}` when the session sets reasoning |

`PresetInfo` rows: key required; `key_url` `https://platform.openai.com/api-keys`, `https://platform.deepseek.com/api_keys`, `https://modelstudio.console.alibabacloud.com/` (region-specific console, *verify*); `free_hint` "Paid API, billed by usage."

**Qwen regions.** Keys are region-bound, so `Endpoint.qwen_region` (`International` | `China`) picks base URL and adapter kind, and changing the region clears the verified state.

**Model ids ending in an effort word.** `qwen3-max` would be sent as `qwen3` with `reasoning_effort: "max"` by genai's suffix parsing; change 5's escape hatch (`extra_body {"model": "<id>", "reasoning_effort": null}` when no effort is set) covers it. Fixtures pin it for Qwen and OpenAI.

### Errors
Additions to change 5's classifier: OpenAI 429 with `error.code` `insufficient_quota` → `Quota(Balance)`; DeepSeek 402 "Insufficient Balance" → `Quota(Balance)`. User texts: "Your OpenAI account has no credit left." / "Your DeepSeek balance is used up." Other codes follow the shared table.

### Models and capabilities
- OpenAI: `models()` via `GET {base}models`; non-chat ids (embedding, tts, whisper, dall-e, moderation, image, realtime, transcribe) filtered. Capability rows: reasoning levels for `o*` and `gpt-5*` (Low/Medium/High; `XHigh`/`Max` where genai sends them and the model accepts them, *verify*), no temperature on reasoning models (genai drops it anyway), images and PDFs for `gpt-4o*`, `gpt-4.1*`, `gpt-5*`, `o3`, `o4-mini`.
- DeepSeek: list via `GET {base}models`; `deepseek-chat` without reasoning control, `deepseek-reasoner` and newer thinking models Off/Low/High/Max; text only.
- Qwen: list via `GET {base}models` (whether it lists all models of the key is open); thinking models (`qwen3*`, `qwq*`) Off/On (On sent as `enable_thinking: true`, shown as Medium); images for `qwen-vl*`, `qwen*-vl*`, `qvq*`; no PDFs.

Attachment rows for change 9: OpenAI images as `image_url` data URLs and PDFs as `file` parts on the models above; DeepSeek text only; Qwen images only.

### Tools (on top of change 17)
- `Capabilities.tools`: OpenAI chat models and DeepSeek true, Qwen from the static table.
- Reasoning sent back, only when tools are sent: DeepSeek gets `ReasoningContent` on every assistant message (stored thinking, `""` when none; it answers 400 without), Qwen on those of the current turn, OpenAI never.
- *Verify*: OpenAI models that genai routes to the Responses API (`gpt-5*`) handle `ToolResponse`.

### Settings
The three presets appear in the preset list after the free ones with their "Paid API" line. The Qwen form shows a region picker (International, China) that sets the base URL.

### Testing
wiremock request tests: OpenAI `gpt-5*` with `max_completion_tokens` and no `temperature`, DeepSeek thinking enabled/disabled, Qwen `enable_thinking`, `qwen3-max` id kept with no effort. Stream fixtures: OpenAI text with usage, DeepSeek `reasoning_content` then `content`, Qwen reasoning. Error fixtures: OpenAI `insufficient_quota`, DeepSeek 402. Contract tests with the change 5 `.env` helper.

## Risks / Trade-offs

- [Static capability rows go stale] → only a fallback; the server's error is shown when a guess is wrong.
- [Qwen region confusion] → the verify error for a key of the other region names the region.

## Open Questions

- Does genai send `reasoning_content: ""` for an empty `ReasoningContent` part, and does DeepSeek accept it for assistant messages without stored reasoning, such as another model's? Verify with the contract test; fall back to flattening those messages.
- Whether a US region of Model Studio should be a third Qwen choice (URL and key scope to confirm).
- Whether Qwen's compatible-mode `/models` lists all models available to the key; the free-text model field covers it meanwhile.
- Whether `OpenAIResp` streams reasoning summaries as `ReasoningChunk` for OpenAI reasoning models; if not, OpenAI replies show no thinking, which matches Chat Completions today.
