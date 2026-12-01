# Design

## Context

Stack, data flow, the `ChatProtocol` sketch and the preset table are in `openspec/references/architecture.md`. Settings storage and the Settings view come from change 1. This change defines the trait and types in `parley-core::llm` and implements them on `genai` for the OpenAI, DeepSeek, Qwen, Ollama and Custom presets; Anthropic follows in change 6, attachment mapping in change 9, tools in change 17.

genai facts below were checked against the `genai` 0.7.6 source (crates.io, 2026-12-01). Items marked *verify* are behaviour the source suggests but tests must confirm.

## Goals / Non-Goals

**Goals:**
- One streaming contract for all providers; UI and core never see HTTP or genai types.
- Every failure ends as a typed error with a short, actionable sentence.
- Keys only in the keychain; nothing secret in logs, config or fixtures.
- genai stays replaceable: everything genai-specific sits in `parley-providers`, and each workaround is a named escape hatch.

**Non-Goals:**
- Tool use (change 17; see extension points), embeddings, structured output, prompt-cache controls.
- Per-session model/parameter UI and the model list cache (change 11).
- Attachment mapping (change 9): parts other than text are rejected with `Unsupported` here.

## Decisions

### Trait and types (`parley-core::llm`)
`ChatProtocol` as sketched, object-safe with `async-trait` (endpoints are held as `Arc<dyn ChatProtocol>`). `stream()` returns `BoxStream<'static, Result<ChatEvent, ProviderError>>`; a stream ends after `Done` or after the first `Err`.

- `ChatEvent`: `TextDelta(String)`, `ThinkingDelta(String)`, `ThinkingSignature(String)` (used from change 6), `Usage(Usage)`, `Done { stop_reason }`.
- `StopReason`: `EndTurn`, `MaxTokens`, `StopSequence`, `ContentFilter`, `Refusal`, `Other(String)`.
- `Usage { input_tokens, output_tokens, reasoning_tokens }`, all `Option<u32>`.
- `ChatRequest { model, system: Option<String>, messages: Vec<ChatMessage>, params: Params }`; `ChatMessage { role, parts: Vec<Part> }`; `Part` = `Text`, `Thinking { text, signature, redacted }`, `Attachment(ResolvedAttachment)`.
- `Params { temperature: Option<f32>, max_tokens: Option<u32>, reasoning: Option<ReasoningEffort> }`; `None` = provider default. `ReasoningEffort` = `Off | Low | Medium | High | XHigh | Max`.
- `Capabilities { images, pdf, temperature, system_prompt, reasoning: Vec<ReasoningEffort>, max_output_tokens: Option<u32> }` (empty `reasoning` = no control). `ModelInfo { id, display_name, capabilities: Option<Capabilities> }`.
- `capabilities(model)` is sync: capabilities cached from the last `models()` call, else the static per-preset table (`preset::known_models`, id prefix match), else a conservative default (text only, temperature allowed, no reasoning control).

A factory `protocol_for(&Endpoint, Option<ApiKey>, &Shared) -> Arc<dyn ChatProtocol>` is the only place that picks an implementation. `Shared` holds the `reqwest::Client` and the `genai::Client`.

Extension points for change 17 (tool calling): `ChatEvent`, `StopReason`, `Part` and `Role` are `#[non_exhaustive]`; `ChatRequest`, `Params` and `Capabilities` derive `Default` and are built with `..Default::default()` outside their constructors, so `ChatRequest.tools`, `Capabilities.tools` and the tool events and parts are added without touching callers. No tool code here.

### genai client and targets
- Dependency `genai = "=0.7.6"`: patch releases add `AdapterKind` and `Error` variants, so the version is pinned exactly; upgrades are dedicated changes. Default features (`rustls-tls` with the OS trust store via `rustls-platform-verifier`, `system-proxy` for macOS/Windows proxy settings).
- One `genai::Client` built with `ClientBuilder::with_reqwest(shared)`, where `shared` is Parley's `reqwest` 0.13 client (connect timeout 10 s, user agent `parley/<version>`). Same `reqwest` major as genai, so transport errors downcast to `reqwest::Error`.
- Every call passes an explicit `genai::ServiceTarget { endpoint: Endpoint::from_owned(base_url), auth, model: ModelIden::new(kind, model_id) }`. No env-var auth, no `ServiceTargetResolver`, no model-name prefix inference: the endpoint's preset alone decides the adapter. `base_url` is normalized to end with `/` (genai joins paths with `Url::join`).
- Auth: `AuthData::from_single(key)` when a key exists. A keyless Custom endpoint uses `AuthData::RequestOverride { url: <base>chat/completions, headers: {} }` for chat so no empty `Authorization` header is sent (*verify*); Ollama needs no auth.

| Preset | genai `AdapterKind` | What genai already does | What Parley adds |
|---|---|---|---|
| OpenAI | `AdapterKind::from_model(id)` → `OpenAI` or `OpenAIResp` (genai routes Responses-only models, e.g. some `gpt-5*`, to the Responses API) | `max_completion_tokens` for `gpt-5*`, `gpt-6*`, `o*`; drops `temperature`/`top_p` on reasoning models; `reasoning_effort` keywords (`none`…`max`, `minimal`); `stream_options.include_usage` when `capture_usage` | nothing; system prompt goes as role `system` (genai never sends `developer`; OpenAI still accepts `system`) |
| DeepSeek | `DeepSeek` (OpenAI pass-through with managed thinking) | Off → `thinking: {type: disabled}`; a level → `thinking: {type: enabled}` + `reasoning_effort`; parses `reasoning_content` | clamp levels to `low`/`high`/`max` via capabilities |
| Qwen | `QwenCloud` (International) or `Aliyun` (China); plain OpenAI pass-through | parses `reasoning_content`, usage | do not set `reasoning_effort` (DashScope uses `enable_thinking`); send `extra_body: {"enable_thinking": bool}` when the session sets reasoning |
| Ollama | `Ollama` (native `/api/chat`, NDJSON) | `think` bool/level from `reasoning_effort`, `thinking` field → reasoning, images in `images`, usage from `eval_count` | capabilities via hand-written `POST /api/show` |
| Custom | `OpenAI` | as OpenAI, without OpenAI-only model rules | keyless auth override |

### Request options
Pure `chat_options(&ChatRequest, &Capabilities, &PresetInfo) -> genai::ChatOptions`:
- always `capture_usage`, `capture_content`, `capture_reasoning_content` (needed for Anthropic signatures, change 6), `stream_read_timeout = 300 s` (no body bytes for 300 s → error; reasoning models can be silent for minutes), `stream_header_timeout = 120 s`;
- `temperature` only when set and `capabilities.temperature`; `max_tokens` when set; `reasoning_effort` per the table (`Off` → `Zero`), clamped to the model's levels;
- `extra_body` for the Parley additions in the table and the escape hatch below.

`to_genai_request(&ChatRequest) -> genai::ChatRequest`: system prompt via `with_system` (trimmed, omitted when empty; when `capabilities.system_prompt` is false it is prepended to the first user message instead), text parts as `ContentPart::Text`, thinking parts handled by change 6, attachment parts → `Unsupported` until change 9.

**Escape hatch: model ids ending in an effort word.** When `reasoning_effort` is unset, genai's OpenAI adapter reads a trailing `-zero|-none|-low|-medium|-high|-xhigh|-max|-minimal` from the model id as an effort and strips it (`ReasoningEffort::from_model_name`); only a few ids are protected. `qwen3-max` would be sent as model `qwen3` with `reasoning_effort: "max"`. Parley detects such ids (same keyword list, pure function) and, when the session sets no reasoning, sends `extra_body: {"model": "<id>", "reasoning_effort": null}`. genai merges `extra_body` last with a shallow top-level `extend`, so the id is restored and the stray effort becomes `null`, which OpenAI-compatible servers treat as absent (*verify* per preset with a fixture and a contract test; report upstream to make suffix parsing opt-in). When the session sets a reasoning level, genai keeps the id as is.

### Stream mapping
`exec_chat_stream` returns before any HTTP happens; the request runs on first poll. genai `ChatStreamEvent` → `ChatEvent`:

| genai | Parley |
|---|---|
| `Start`, `Heartbeat` | none |
| `Chunk` | `TextDelta` (empty dropped) |
| `ReasoningChunk` | `ThinkingDelta` (empty dropped) |
| `ThoughtSignatureChunk` | `ThinkingSignature` (change 6) |
| `ToolCallChunk` | ignored until change 17 |
| `End(StreamEnd)` | `Usage` from `captured_usage` (`prompt_tokens`, `completion_tokens`, `completion_tokens_details.reasoning_tokens`), then `Done { stop_reason }` from `captured_stop_reason`: `Completed`→`EndTurn`, `MaxTokens`→`MaxTokens`, `StopSequence`→`StopSequence`, `ContentFilter`→`ContentFilter`, `Other("refusal")`→`Refusal`, other→`Other` |
| stream ends without `End` | `Network(Closed)` |

genai emits `End` only after `[DONE]` (OpenAI-compatible) or the final `done: true` line (Ollama); a server that closes without `[DONE]` therefore yields `Network(Closed)` with the partial text kept.

### Cancellation
Stop drops the Parley stream, which drops genai's `ChatStream` and its `reqwest` response, closing the connection (*verify* with a slow test server). No event is emitted after the drop.

### Error taxonomy
`ProviderError { kind, provider_message: Option<String>, status: Option<u16>, retry_after: Option<Duration> }` in `parley-core::llm`:

| Kind | From | Retried automatically |
|---|---|---|
| `Auth` | 401; genai `RequiresApiKey`, `Resolver` | no |
| `Permission` | 403 | no |
| `Quota` | 402 (DeepSeek "Insufficient Balance"), 429 with OpenAI `insufficient_quota` | no |
| `RateLimited` | 429 (`retry-after` seconds or HTTP date, `retry-after-ms`) | yes, if `retry_after` ≤ 30 s |
| `Overloaded` | 529, 503 | yes |
| `ContextTooLong` | 400/413 whose code/message says context length | no |
| `ModelNotFound` | 404 on chat, or a model-not-found code | no |
| `InvalidRequest` | other 4xx | no |
| `Server` | 500, 502, 504 | yes |
| `Network(Connect \| Dns \| Tls \| Timeout \| Closed)` | `reqwest::Error` (`is_connect`, `is_timeout`), `genai::webc::StreamTimeout`, stream end without `End` | `Connect`/`Dns` only |
| `Protocol` | `StreamParse`, `StreamResponseNotSse`, other genai errors | no |
| `Unsupported` | request part Parley or genai cannot send (`MessageContentTypeNotSupported`) | no |

Pure `classify(&genai::Error) -> ProviderError`: HTTP errors before the stream come back as `Error::WebStream { error }` whose boxed source is `Error::HttpError { status, body, headers }`, so the classifier walks the boxed source chain (downcast to `genai::Error`, `genai::webc::Error`, `reqwest::Error`, `StreamTimeout`) before using `Error::status()`/`headers()`. Mid-stream provider errors arrive as `Error::ChatResponse { body }` and are classified from the body. Bodies are parsed leniently: `{"error":{"message","type","code"}}` (OpenAI-compatible), `{"type":"error","error":{"type","message"}}` (Anthropic), `{"error":"..."}` (Ollama), else raw text truncated to 300 chars. `x-should-retry: false` disables the retry.

Retries wrap the genai call inside `stream()` and happen only before the first `ChatEvent` reached the caller (no duplicated text): at most 2, waiting `retry_after` or 1 s then 2 s with jitter. After a partial reply the error ends the stream; the chat view keeps the partial text.

`ProviderError::user_message(&EndpointContext) -> String` is a pure function giving one sentence per kind, naming the endpoint, e.g. "OpenAI rejected the API key. Check it in Settings → Providers." Endpoint hints: `Network(Connect)` on an Ollama endpoint → "Cannot reach Ollama at http://localhost:11434. Is Ollama running?"; `RateLimited` → "…try again in N s". The provider message is kept separately for a smaller detail line. Change 8 shows these; it does not re-map kinds. genai error `Display` text is never shown or logged verbatim, since it can contain request payloads.

### Models and verify
`models()`: genai `Client::all_model_names(kind, ProviderConfig { endpoint, auth })` (`GET {base}models` for OpenAI-compatible, `GET /api/tags` for Ollama), sorted; non-chat ids (embedding, tts, whisper, dall-e, moderation, image) filtered for the OpenAI preset. **Escape hatch:** Ollama capabilities come from a thin hand-written `POST {base}api/show` (`capabilities` contains `vision`, `thinking`; also `tools` for change 17), 4 in parallel on the shared `reqwest` client; failures fall back to the static table. `verify()` = `models()` (cheapest authenticated call; for Ollama it proves the server runs). When `/models` is missing (404) on a Custom endpoint, verify falls back to a 1-token chat request to the configured default model.

### Endpoints and presets
`Endpoint` per architecture, stored as `[[endpoints]]` in `settings.toml` (id, name, protocol, preset, base_url, default_model, needs_key, `qwen_region` for Qwen) plus `default_endpoint = <id>`. Presets are a static table in `parley-providers::preset` (`PresetInfo { id, name, protocol, adapter, default_base_url, key: Required | Optional | None, key_url, quirks }`), base URLs per architecture. Qwen regions: International (Singapore) `https://dashscope-intl.aliyuncs.com/compatible-mode/v1` (`QwenCloud`) and China (Beijing) `https://dashscope.aliyuncs.com/compatible-mode/v1` (`Aliyun`); keys are region-bound, so changing the region clears the verified state. The base URL stays editable for every preset (proxies, gateways).

### Secrets
`SecretStore` trait in `parley-platform` (`get`, `set`, `delete` by endpoint id; blocking, called on `spawn_blocking`); `KeyringStore` uses service `io.soylent.parley`, account = endpoint id; `MemorySecretStore` for tests. `ApiKey` is a newtype whose `Debug`/`Display` print `***`; it becomes `AuthData` only inside `parley-providers` (genai redacts `AuthData` in `Debug`). Keys are read once per endpoint and held in memory until the endpoint changes, which avoids repeated keychain prompts.

| | macOS | Windows | Linux |
|---|---|---|---|
| Backend | Keychain (`apple-native`) | Credential Manager (`windows-native`) | Secret Service over D-Bus (`linux-native-sync-persistent` / `sync-secret-service`) |
| Notes | Unsigned dev builds may get an access prompt after rebuilds | Per-user, no prompt | No Secret Service (minimal WMs): save fails with "No keyring service found (Secret Service). Install and unlock a keyring such as GNOME Keyring or KWallet."; no plain-text fallback |

System proxy settings are read by `reqwest`'s `system-proxy` feature on macOS and Windows; on Linux the `HTTP(S)_PROXY` variables apply.

Removing an endpoint deletes its keychain item. A missing item for a key-requiring endpoint shows "Key missing" on the endpoint and fails requests with `Auth`.

### Settings → Providers
A section of the Settings view (change 1). List: name, preset, base URL host, status (Verified / Key missing / Error text), default marker. Add: pick a preset → form prefilled (name, base URL, Qwen region picker, key field masked, "Get a key" link) → Verify. Save runs verify first; on `Auth`/`Permission`/`Quota` it does not save; on `Network` it offers "Save anyway" (offline setup, Ollama not started yet). After a successful verify the model list loads into a searchable pick list for the default model; a text field accepts any model id when the list is empty or missing. The first saved endpoint becomes the default. Edit allows name, URL, region, replacing the key (the stored key is never shown, only "Key stored"); Remove asks for confirmation and deletes the keychain item. Logic lives in `update()` with a fake `SecretStore` and a fake `ChatProtocol`.

### Testing against genai
wiremock serves each preset at a local base URL. Request tests assert the JSON body and headers genai sends (model id, token-limit field, reasoning fields, `extra_body` merges, no `Authorization` for keyless endpoints). Stream tests feed recorded SSE (OpenAI-compatible) and NDJSON (Ollama) bodies back through genai and assert the resulting `ChatEvent` sequence. Fixtures live in `crates/parley-providers/tests/fixtures/<preset>/`.

## Risks / Trade-offs

- [genai behaviour changes between versions] → exact pin; fixture tests cover every mapping Parley relies on; upgrades are their own change.
- [genai gaps (suffix parsing, missing `[DONE]` tolerance, no Qwen thinking flag)] → escape hatches via `extra_body` and thin hand-written calls inside `parley-providers`; upstream issues filed.
- [Binary size: genai compiles all its adapters, no per-adapter features] → measured by the footprint check (change 1); a miss is a warning per `openspec/config.yaml`.
- [Static capability table goes stale] → only a fallback; Ollama and Anthropic report capabilities; unknown models default to text-only and the server's own error is shown when a guess is wrong.
- [300 s read timeout hides a dead connection for long] → Stop always works; the timeout only matters when nobody is watching.
- [Keychain prompts on macOS for unsigned builds] → read once per run; signed releases (change 15) keep a stable identity.

## Open Questions

- Whether a US region of Model Studio should be a third Qwen choice (URL and key scope to confirm).
- Whether Qwen's compatible-mode `/models` lists all models available to the key; the free-text model field covers it meanwhile.
- Whether `OpenAIResp` streams reasoning summaries as `ReasoningChunk` for OpenAI reasoning models; if not, OpenAI replies show no thinking, which matches Chat Completions today.
