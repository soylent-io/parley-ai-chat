# Design

## Context

Stack, data flow, the `ChatProtocol` sketch and the preset table are in `openspec/references/architecture.md`. Settings storage and the Settings view come from change 1. This change defines the trait and types in `parley-core::llm` and implements them on `genai` for the first-release presets, all usable at no cost: Ollama (local), Gemini (free tier), OpenRouter (`:free` models, with sign-in), Groq (free tier) and Custom (LM Studio, llama.cpp, any OpenAI-compatible server). Paid presets come after the first release: Anthropic in change 6, OpenAI, DeepSeek and Qwen in change 23. Attachment mapping is change 9, tools change 17.

genai facts below were checked against the `genai` 0.7.6 source (crates.io, 2026-12-01); provider facts against the Gemini, OpenRouter and Groq docs (2026-12-04). Items marked *verify* are behaviour the source or docs suggest but tests must confirm.

## Goals / Non-Goals

**Goals:**
- One streaming contract for all providers; UI and core never see HTTP or genai types.
- Every failure ends as a typed error with a short, actionable sentence, including free-tier limits.
- Keys only in the keychain; nothing secret in logs, config or fixtures.
- genai stays replaceable: everything genai-specific sits in `parley-providers`, and each workaround is a named escape hatch.

**Non-Goals:**
- Paid presets (changes 6, 23), tool use (change 17), embeddings, structured output, prompt-cache controls.
- Per-session model/parameter UI and the model list cache (change 11).
- Attachment mapping (change 9): parts other than text are rejected with `Unsupported` here.
- Hard-coded free-tier numbers: limits change often and differ per account; Parley links to each provider's page and reports the limit the server returns.

## Decisions

### Trait and types (`parley-core::llm`)
`ChatProtocol` as sketched, object-safe with `async-trait` (endpoints are held as `Arc<dyn ChatProtocol>`). `stream()` returns `BoxStream<'static, Result<ChatEvent, ProviderError>>`; a stream ends after `Done` or after the first `Err`.

- `ChatEvent`: `TextDelta(String)`, `ThinkingDelta(String)`, `ThinkingSignature(String)`, `Usage(Usage)`, `Done { stop_reason }`.
- `StopReason`: `EndTurn`, `MaxTokens`, `StopSequence`, `Refusal`, `Other(String)`. A content-filter stop is not a stop reason; it ends the stream with a `Blocked` error (see Error taxonomy).
- `Usage { input_tokens, output_tokens, reasoning_tokens }`, all `Option<u32>`.
- `ChatRequest { model, system: Option<String>, messages: Vec<ChatMessage>, params: Params }`; `ChatMessage { role, parts: Vec<Part> }`; `Part` = `Text`, `Thinking { text, signature, redacted, model }`, `Attachment(ResolvedAttachment)`.
- `Params { temperature: Option<f32>, max_tokens: Option<u32>, reasoning: Option<ReasoningEffort> }`; `None` = provider default. `ReasoningEffort` = `Off | Low | Medium | High | XHigh | Max`.
- `Capabilities { images, pdf, temperature, max_temperature: Option<f32>, system_prompt, reasoning: BTreeSet<ReasoningEffort>, thinking_output, max_output_tokens: Option<u32>, context_window: Option<u32> }` (empty `reasoning` = no control; `thinking_output` = the model can return thinking text). `ModelInfo { id, display_name, free: bool, capabilities: Option<Capabilities> }`.
- `capabilities(model)` is sync: capabilities cached from the last `models()` call, else the static per-preset table (`preset::known_models`, id prefix match), else a conservative default (text only, temperature allowed, no reasoning control).

A factory `protocol_for(&Endpoint, Option<ApiKey>, &Shared) -> Arc<dyn ChatProtocol>` is the only place that picks an implementation. `Shared` holds the `reqwest::Client` and the `genai::Client`.

Extension points for change 17 (tool calling): `ChatEvent`, `StopReason`, `Part` and `Role` are `#[non_exhaustive]`; `ChatRequest`, `Params` and `Capabilities` derive `Default` and are built with `..Default::default()` outside their constructors, so `ChatRequest.tools`, `Capabilities.tools` and the tool events and parts are added without touching callers. Paid presets (6, 23) add rows to the preset table and quirk functions, not new trait methods. No tool code here.

### genai client and targets
- Dependency `genai = "=0.7.6"`: patch releases add `AdapterKind` and `Error` variants, so the version is pinned exactly; upgrades are dedicated changes. Default features (`rustls-tls` with the OS trust store via `rustls-platform-verifier`, `system-proxy` for macOS/Windows proxy settings).
- One `genai::Client` built with `ClientBuilder::with_reqwest(shared)`, where `shared` is Parley's `reqwest` 0.13 client (connect timeout 10 s, user agent `parley/<version>`). Same `reqwest` major as genai, so transport errors downcast to `reqwest::Error`.
- Every call passes an explicit `genai::ServiceTarget { endpoint: Endpoint::from_owned(base_url), auth, model: ModelIden::new(kind, model_id) }`. No env-var auth, no `ServiceTargetResolver`, no model-name prefix inference: the endpoint's preset alone decides the adapter. `base_url` is normalized to end with `/` (genai joins paths by string concatenation and `Url::join`).
- Auth: `AuthData::from_single(key)` when a key exists. A keyless Custom endpoint uses `AuthData::RequestOverride { url: <base>chat/completions, headers: {} }` for chat so no empty `Authorization` header is sent (*verify*); Ollama needs no auth.
- genai logs adapter errors with `tracing::error!`, including response bodies; Parley's log filter sets `genai=off`.

| Preset | genai `AdapterKind`, default base URL | What genai already does | What Parley adds |
|---|---|---|---|
| Ollama | `Ollama` (native `/api/chat`, NDJSON), `http://localhost:11434/` | `think` bool/level from `reasoning_effort`, `thinking` field → reasoning, images in `images`, usage from `eval_count` | capabilities via hand-written `POST /api/show` |
| Gemini | `Gemini` (native `models/{id}:streamGenerateContent?alt=sse`), `https://generativelanguage.googleapis.com/v1beta/` | `x-goog-api-key` header; system messages → `systemInstruction`; `temperature`/`maxOutputTokens` in `generationConfig`; `thinkingLevel` (Gemini 3+, Gemma 4) or `thinkingBudget` (2.5) from `reasoning_effort`; `includeThoughts` when reasoning is captured; `thought: true` parts → `ReasoningChunk`; `thoughtSignature` → `ThoughtSignatureChunk`, sent back on the next part; `finishReason` → `StopReason` (`SAFETY`, `RECITATION`, `PROHIBITED_CONTENT`, `BLOCKLIST`, `SPII`, … → `ContentFilter`) | always an explicit effort (see Gemini below); `capture_reasoning_content` only for thinking models; paginated models list; error and safety mapping; signature round trip |
| OpenRouter | `OpenRouter` (OpenAI pass-through), `https://openrouter.ai/api/v1/` | Chat Completions; `delta.reasoning` and `reasoning_details` → `ReasoningChunk` | reasoning via `extra_body {"reasoning": {"effort"}}`; models list with free filter; sign-in; key check |
| Groq | `Groq` (OpenAI pass-through), `https://api.groq.com/openai/v1/` | Chat Completions; `reasoning_effort` keywords; `delta.reasoning` → `ReasoningChunk`; usage from `x_groq.usage` in the final chunk | reasoning levels per model from the static table; `reasoning_format: "parsed"` for models that otherwise inline `<think>` tags; models list |
| Custom | `OpenAI`, user-entered | as OpenAI, without OpenAI-only model rules (those apply only to the `OpenAI`/`OpenAIResp` kinds) | keyless auth override |

### Request options
Pure `chat_options(&ChatRequest, &Capabilities, &PresetInfo) -> genai::ChatOptions`:
- always `capture_usage`, `stream_read_timeout = 300 s` (no body bytes for 300 s → error; reasoning models can be silent for minutes), `stream_header_timeout = 120 s` (30 min for Ollama and Custom);
- `capture_reasoning_content` on Gemini when `capabilities.thinking_output` (the other adapters return thinking without it; Gemini returns 400 when `thinkingConfig.includeThoughts` reaches a model without thinking);
- `temperature` only when set and `capabilities.temperature`, clamped to `max_temperature`; `max_tokens` when set, clamped to `max_output_tokens`; reasoning per preset below, clamped to the model's levels;
- `extra_body` for the Parley additions in the table and the escape hatch below.

`to_genai_request(&ChatRequest, &Capabilities, &PresetInfo) -> genai::ChatRequest`: system prompt via `with_system` (trimmed, omitted when empty; when `capabilities.system_prompt` is false it is prepended to the first user message instead), text parts as `ContentPart::Text`, attachment parts → `Unsupported` until change 9. Earlier thinking parts are not sent back, except Gemini signatures of the same model (below): genai would send them to OpenAI-compatible servers as `reasoning_content`, which Groq rejects with 400.

Reasoning per preset:
- **Ollama:** genai `reasoning_effort` (`Off` → `Zero` → `think: false`); levels from `/api/show` (`thinking` → Off/On as Off/Medium, `gpt-oss` models Low/Medium/High).
- **Gemini:** see below.
- **OpenRouter:** genai `reasoning_effort` stays unset; `extra_body: {"reasoning": {"effort": "none"|"low"|"medium"|"high"|"xhigh"|"max"}}`, limited to the entry's `supported_efforts`, offered when the model's list entry has a `reasoning` object or `supported_parameters` contains `reasoning`. OpenRouter documents the `reasoning` object; a top-level `reasoning_effort` is not documented for it.
- **Groq:** genai `reasoning_effort` (`Off` → `none`); levels per model from the static table (`openai/gpt-oss-*`: Low/Medium/High; `qwen/qwen3.8-*`: Off/Low/Medium/High; `qwen/qwen3-*`: Off only, unset = model default; `meta-models/muse-spark-*`: Low to XHigh). Groq rejects values outside a model's set with 400, shown as `InvalidRequest`. Models marked `think_tags` in the table get `extra_body {"reasoning_format": "parsed"}` so reasoning arrives in `reasoning` instead of `<think>` text (*verify*; Groq says `reasoning_format` and `include_reasoning` are mutually exclusive, so only one is sent).
- **Custom:** genai `reasoning_effort` when the user's model accepts it; no control unless the static table knows the model.

**Escape hatch: model ids ending in an effort word (OpenAI-compatible presets).** When `reasoning_effort` is unset, genai's OpenAI adapter reads a trailing `-zero|-none|-low|-medium|-high|-xhigh|-max|-minimal` from the model id as an effort and strips it (`ReasoningEffort::from_model_name`). An OpenRouter id such as `qwen/qwen3-max` would be sent as `qwen/qwen3` with `reasoning_effort: "max"`. Parley detects such ids (same keyword list, pure function) and, when it sets no genai effort, sends `extra_body: {"model": "<id>", "reasoning_effort": null}`. genai merges `extra_body` last with a shallow top-level `extend`, so the id is restored and the stray effort becomes `null`, which OpenAI-compatible servers treat as absent (*verify* with a fixture and a contract test; report upstream to make suffix parsing opt-in). `:free` ids end in `:free`, so they are not affected.

### Gemini
- **Thinking.** genai's Gemini adapter also strips an effort suffix from the model id when no effort is set, and there the id is in the URL, so the `extra_body` hatch cannot restore it. Parley therefore always sets an effort for Gemini: unset → `Zero`, for which genai sends no `thinkingConfig` (model default, dynamic thinking). Levels:

  | Parley | Gemini 3+ and Gemma 4 (`thinkingLevel`) | Gemini 2.5 (`thinkingBudget`) |
  |---|---|---|
  | Default | nothing sent | nothing sent |
  | Off | not offered (Gemini 3 cannot turn thinking off; `MINIMAL` is "near-off") | `Budget(0)`; not offered for `*-pro` (2.5 Pro rejects 0) |
  | Low / Medium / High | `LOW` / `MEDIUM` / `HIGH` | genai budgets 1000 / 8000 / 24000 |

  Offered only when the models list says `thinking: true`. Gemini 3 Pro models accept only some levels (e.g. `low`, `high`); a rejected level comes back as 400 `INVALID_ARGUMENT` and is shown with Gemini's message. Gap: Gemini added `XHIGH`, genai 0.7.6 maps `XHigh`/`Max` to `HIGH`/24000, so Parley does not offer them for Gemini. A hatch via `extra_body` would have to replace the whole `generationConfig` (shallow merge), so it is not used.
- **Thought summaries.** With `capture_reasoning_content`, genai sends `includeThoughts: true` (not while thinking is off, where Gemini rejects it: effort Off, or 2.5 Flash-Lite without an effort); summary parts arrive as `ThinkingDelta`. Summaries can be empty.
- **Thought signatures.** genai emits `ThoughtSignatureChunk` for every `thoughtSignature`. Parley keeps the last one of the reply and emits it once as `ChatEvent::ThinkingSignature` before `Done`; change 8 stores it in the assistant message's `Part::Thinking { signature, model }`. On later requests to the same model id, Parley sends `ContentPart::ThoughtSignature(sig)` before the assistant text, and genai attaches it to that text part. For another model it is dropped. Gemini requires signatures only for function calls; for text it recommends sending them back.
- **System prompt.** genai joins system messages into `systemInstruction.parts[].text`. Gemma models on the Gemini API reject system instructions (*verify*), so the static table sets `system_prompt: false` for `gemma-*` and the prompt is prepended to the first user message.
- **Safety blocks.** A reply stopped with a content-filter `finishReason` ends with `Blocked` (partial text kept). A blocked prompt returns `promptFeedback.blockReason` and no candidates; genai 0.7.6 turns that chunk into `Error::ChatResponse` with body `{"finishReason": null, "usageMetadata": null}` and loses the reason. Parley reads it from the raw frame (`with_raw_frame_fn`); a chunk without a `blockReason` or error is skipped.
- **Stream end.** Gemini has no `[DONE]`; genai ends on the chunk with `finishReason`, and also emits `End` when the stream closes without one. `End` without `captured_stop_reason` on Gemini → `Network(Closed)`.

### Stream mapping
`exec_chat_stream` returns before any HTTP happens; the request runs on first poll. genai `ChatStreamEvent` → `ChatEvent`:

| genai | Parley |
|---|---|
| `Start`, `Heartbeat` | none |
| `Chunk` | `TextDelta` (empty dropped) |
| `ReasoningChunk` | `ThinkingDelta` (empty dropped) |
| `ThoughtSignatureChunk` | buffered; one `ThinkingSignature` before `Done` (Gemini; Anthropic in change 6) |
| `ToolCallChunk` | ignored until change 17 |
| `End(StreamEnd)` | `Usage` from `captured_usage` (`prompt_tokens`, `completion_tokens`, `completion_tokens_details.reasoning_tokens`), then `Done { stop_reason }` from `captured_stop_reason`: `Completed`→`EndTurn`, `MaxTokens`→`MaxTokens`, `StopSequence`→`StopSequence`, `ContentFilter("refusal")`→`Refusal`, other `ContentFilter(raw)`→ error `Blocked` instead of `Done`, other→`Other` |
| stream ends without `End` | `Network(Closed)` |

genai emits `End` after `[DONE]` (OpenAI-compatible), the final `done: true` line (Ollama) or the `finishReason` chunk (Gemini); a server that closes early therefore yields `Network(Closed)` with the partial text kept. This includes a Custom server that never sends `[DONE]`: the terminator is part of the API, and LM Studio, llama.cpp and vLLM send it. OpenRouter keep-alive SSE comments (`: OPENROUTER PROCESSING`) are skipped by the SSE parser (*verify* with a fixture).

### Cancellation
Stop drops the Parley stream, which drops genai's `ChatStream` and its `reqwest` response, closing the connection (*verify* with a slow test server). No event is emitted after the drop.

### Error taxonomy
`ProviderError { kind, provider_message: Option<String>, status: Option<u16>, retry_after: Option<Duration>, resets_at: Option<ResetHint> }` in `parley-core::llm`:

| Kind | From | Retried automatically |
|---|---|---|
| `Auth` | 401; Gemini 400 with `ErrorInfo.reason` `API_KEY_INVALID`; genai `RequiresApiKey`, `Resolver` | no |
| `Permission` | 403 (Gemini: blocked or leaked key, verification; Groq/OpenRouter: key disabled); Gemini 400 `FAILED_PRECONDITION` (free tier not available in the user's country) | no |
| `Quota(Balance)` | 402 (OpenRouter: negative balance blocks free models too); 402 with `retry-after` is OpenRouter's spending-in-flight limit → `RateLimited` | no |
| `Quota(Daily)` | Gemini 429 `RESOURCE_EXHAUSTED` whose `QuotaFailure` violation has a per-day `quotaId` (e.g. `…PerDay…`); OpenRouter 429 whose `X-RateLimit-Reset` is more than 60 s away | no |
| `RateLimited` | 429 otherwise; delay from `retry-after` (seconds or HTTP date), `retry-after-ms`, Gemini `RetryInfo.retryDelay` (`"43s"`), OpenRouter `X-RateLimit-Reset` (ms epoch) | yes, if `retry_after` ≤ 30 s |
| `Overloaded` | 498 (Groq flex), 503, 529 | yes |
| `ContextTooLong` | 400/413/5xx whose message says context length or input token count | no |
| `TooLargeForLimit` | Groq 413 whose message names a tokens-per-minute limit (free tier) | no |
| `ModelNotFound` | 404 on chat, or a model-not-found code; OpenRouter "no endpoints found" (*verify* wording) | no |
| `Blocked` | content-filter stop; Gemini blocked prompt | no |
| `InvalidRequest` | other 4xx | no |
| `Server` | 500, 502, 504 (Gemini 500 `INTERNAL` can mean a too-long context; the provider message says so) | yes |
| `Network(Connect \| Dns \| Tls \| Timeout \| Closed)` | `reqwest::Error` (`is_connect`, `is_request` for a connection lost before an answer, `is_timeout`), `genai::webc::StreamTimeout`, stream end without `End` | `Connect`/`Dns` only |
| `Protocol` | `StreamParse`, `StreamResponseNotSse`, other genai errors | no |
| `Unsupported` | request part Parley or genai cannot send (`MessageContentTypeNotSupported`) | no |

Pure `classify(&genai::Error, &PresetInfo, model) -> ProviderError`: HTTP errors before the stream come back as `Error::WebStream { error }` whose boxed source is `Error::HttpError { status, body, headers }`, so the classifier walks the boxed source chain (downcast to `genai::Error`, `genai::webc::Error`, `reqwest::Error`, `StreamTimeout`) before using `Error::status()`/`headers()`. Mid-stream provider errors arrive as `Error::ChatResponse { body }` (Gemini `error` chunks; OpenAI-compatible `error` frames) and are classified from the body. Bodies are parsed leniently: Google `{"error":{"code","message","status","details":[…]}}` (also wrapped in a one-element array), OpenAI-compatible `{"error":{"message","type","code","metadata"}}` (Groq, OpenRouter, Custom), `{"error":"..."}` (Ollama), else raw text truncated to 300 chars. `x-should-retry: false` disables the retry. The per-day `quotaId` pattern is pinned by a fixture recorded from a live response (*verify*).

Retries wrap the genai call inside `stream()` and happen only before the first `ChatEvent` reached the caller (no duplicated text): at most 2, waiting `retry_after` or 1 s then 2 s with jitter. After a partial reply the error ends the stream; the chat view keeps the partial text.

`ProviderError::user_message(&EndpointContext) -> String` is a pure function giving one sentence per kind, naming the endpoint and model, e.g. "Gemini rejected the API key. Check it in Settings → Providers." Hints:
- `Quota(Daily)` on Gemini: "Daily free limit reached for <model>; it resets at midnight Pacific time." On OpenRouter: "Daily limit for free models reached on OpenRouter; it resets at <local time>."
- `RateLimited`: "<endpoint> is rate limiting requests; try again in N s."
- `Quota(Balance)` on OpenRouter: "Your OpenRouter balance is too low; a negative balance blocks free models too." (402 also means a paid request the balance does not cover)
- `Permission` from Gemini `FAILED_PRECONDITION`: "Gemini's free tier is not available in your region."
- `TooLargeForLimit`: "This conversation is larger than Groq's per-minute token limit for <model>."
- `Blocked`: "Gemini blocked this reply (SAFETY)." / "Gemini blocked this message."
- `Network(Connect)` on Ollama: "Cannot reach Ollama at http://localhost:11434. Is Ollama running?"

The provider message is kept separately for a smaller detail line. Change 8 shows these; it does not re-map kinds. genai error `Display` text is never shown or logged verbatim, since it can contain request payloads.

### Models and verify
genai's `all_model_names` returns ids only and reads one page, so Parley uses thin hand-written list calls on the shared `reqwest` client (module `models`):

| Preset | `models()` | Capabilities from the list | `verify()` |
|---|---|---|---|
| Ollama | `GET {base}api/tags` + `POST {base}api/show` per model, 4 in parallel; failures fall back to the default; models without `completion` (embedding) left out | `capabilities` contains `vision`, `thinking` (and `tools` for change 17) | `GET /api/tags` (proves the server runs) |
| Gemini | `GET {base}models?pageSize=1000` with `x-goog-api-key`, following `nextPageToken`; keep models whose `supportedGenerationMethods` contains `generateContent`; id = `name` without `models/` | `inputTokenLimit`, `outputTokenLimit`, `thinking`, `maxTemperature`; images and PDF for `gemini-*`, static table for others | `GET {base}models?pageSize=1` |
| OpenRouter | `GET {base}models?limit=1000`, following `links.next` | `architecture.input_modalities` (`image`, `file`), `supported_parameters` (`temperature`, `reasoning`), `reasoning` object, `top_provider.max_completion_tokens`, `context_length`; `free` when the id ends in `:free` or all of `pricing.prompt`, `completion`, `request` and `image` are zero | `GET {base}key` (needs the key; the models list may not) |
| Groq | `GET {base}models` (Bearer); drop `active: false` and non-chat ids (`whisper`, `tts`, `guard`) | `context_window`, `max_completion_tokens` (*verify* in the list response); images and reasoning from the static table | `GET {base}models` |
| Custom | `GET {base}models` (`data[].id`) | static table, else default | models; on 404/405 a 1-token chat to the default model, or success if none is entered yet |

Default model when an endpoint is added: Gemini → the newest stable `gemini-*-flash-lite` from the list (highest version, no `-preview`/`-exp`), since it has the highest free limits; Flash and Pro have much lower free limits. OpenRouter → no default until the user picks one; the picker opens with "Free models only" on. Groq, Ollama, Custom → first model of the list. The user can always type an id.

### OpenRouter sign-in
"Sign in with OpenRouter" on the OpenRouter form, next to the key field (pasting a key still works). OAuth PKCE (OpenRouter docs, `guides/overview/auth/oauth`), in `parley-providers::openrouter_auth` with the listener in `parley-platform::loopback`:
1. Bind `tokio::net::TcpListener` on `127.0.0.1:0`. Callback URL `http://localhost:<port>/callback` (OpenRouter documents localhost on any port; whether `127.0.0.1` is accepted is open). Browsers may resolve `localhost` to `::1`, so Parley also binds `[::1]:<port>` when IPv6 loopback exists.
2. `code_verifier` = 64 random bytes base64url; `code_challenge` = base64url(SHA-256(verifier)); random `state`.
3. Open `https://openrouter.ai/auth?callback_url=…&code_challenge=…&code_challenge_method=S256&state=…&key_label=Parley` with `parley-platform::opener::open_url` (`opener` crate; change 8 reuses it). If opening fails, the URL is shown with Copy. The form shows "Waiting for browser…" with Cancel; timeout 5 min.
4. The listener accepts one `GET /callback?code=…&state=…`, checks `state`, answers with a small "You can close this tab" page and closes.
5. `POST https://openrouter.ai/api/v1/auth/keys` with `{"code", "code_verifier", "code_challenge_method": "S256"}` → `{"key"}`. 403 → "Sign-in expired or was rejected; try again" (codes expire after 10 min).
6. The key is saved like a pasted key (keychain, then verify). Sign-out = remove key.

Pure parts (challenge, URL building, callback parsing, state check) are unit-tested; the listener is tested with a local HTTP client; the exchange with wiremock.

| | macOS | Windows | Linux |
|---|---|---|---|
| Browser | `open` via `opener` | `ShellExecuteW` via `opener` | `xdg-open` (portal under Flatpak) via `opener` |
| Loopback listener | no firewall prompt for loopback | no Windows Firewall prompt for loopback binds | no prompt |

### Endpoints and presets
`Endpoint` per architecture, stored as `[[endpoints]]` in `settings.toml` (id, name, protocol, preset, base_url, default_model, needs_key) plus `default_endpoint = <id>`. Presets are a static table in `parley-providers::preset` (`PresetInfo { id, name, adapter, default_base_url, key: Required | Optional | None, key_url, limits_url, terms_url, free_hint, quirks }`). The base URL stays editable for every preset (proxies, gateways). Changes 6 and 23 add rows.

| Preset | Key | `key_url` | `limits_url` / `terms_url` |
|---|---|---|---|
| Ollama | none | — | `https://ollama.com` |
| Gemini | required (Google AI Studio key) | `https://aistudio.google.com/apikey` | `https://aistudio.google.com/docs/rate-limits` / `https://aistudio.google.com/docs/terms` |
| OpenRouter | required (pasted or from sign-in) | `https://openrouter.ai/settings/keys` | `https://openrouter.ai/docs/api/reference/limits` / `https://openrouter.ai/privacy` |
| Groq | required | `https://console.groq.com/keys` | `https://console.groq.com/docs/rate-limits` / `https://groq.com/terms-of-use` |
| Custom | optional | — | — |

URLs are checked when docs are written (task 5.3), not by tests.

### Secrets
`SecretStore` trait in `parley-platform` (`get`, `set`, `delete` by endpoint id; blocking, called on `spawn_blocking`); `KeyringStore` uses service `io.soylent.parley`, account = endpoint id; `MemorySecretStore` for tests. `ApiKey` is `Redacted<String>` (prints `<redacted>`); it becomes `AuthData` or a header only inside `parley-providers` (genai redacts `AuthData` in `Debug`). Keys are read once per endpoint and held in memory until the endpoint changes, which avoids repeated keychain prompts.

| | macOS | Windows | Linux |
|---|---|---|---|
| Backend | Keychain (`apple-native`) | Credential Manager (`windows-native`) | Secret Service over D-Bus (`linux-native-sync-persistent` / `sync-secret-service`) |
| Notes | Unsigned dev builds may get an access prompt after rebuilds | Per-user, no prompt | No Secret Service (minimal WMs): save fails with "No keyring service found (Secret Service). Install and unlock a keyring such as GNOME Keyring or KWallet."; no plain-text fallback |

System proxy settings are read by `reqwest`'s `system-proxy` feature on macOS and Windows; on Linux the `HTTP(S)_PROXY` variables apply. Loopback and local-network addresses never go through a proxy.

Removing an endpoint deletes its keychain item. A missing item for a key-requiring endpoint shows "Key missing" on the endpoint and fails requests with `Auth`.

### Settings → Providers
A section of the Settings view (change 1). List: name, preset, base URL host, status (Verified / Key missing / Error text), default marker. Add: pick a preset → form prefilled (name, base URL, key field masked, "Get a key" link, OpenRouter "Sign in with OpenRouter") → Verify. Save runs verify first; on `Auth`/`Permission`/`Quota` it does not save; on any other failure (network, server, unexpected reply) it offers "Save anyway" (offline setup, Ollama not started yet). After a successful verify the model list loads into a searchable pick list for the default model, with a "Free" badge on OpenRouter models marked `free` and a "Free models only" toggle (on by default for OpenRouter); a text field accepts any model id when the list is empty or missing. The first saved endpoint becomes the default. Edit allows name, URL, replacing the key (the stored key is never shown, only "Key stored"); Remove asks for confirmation and deletes the keychain item.

**Free options hint.** Above the preset choice, one line per preset from `free_hint`, with "Limits" and "Terms" links to `limits_url`/`terms_url`, no numbers:
- Ollama: runs models on this computer; free and private.
- Gemini: free tier with a Google AI Studio key; limits are per model and much lower for Flash and Pro than Flash-Lite. On the free tier Google may use prompts and replies to improve its products.
- OpenRouter: models ending in `:free` cost nothing, with a daily request limit. Free models' providers may log or use prompts.
- Groq: free tier with per-minute and per-day limits.
- Custom: any OpenAI-compatible server, e.g. LM Studio or llama.cpp on this computer.

Logic lives in `update()` with a fake `SecretStore`, a fake `ChatProtocol` and a fake sign-in flow.

### Implementation decisions
Taken while implementing, without the maintainer:
- **Preset table:** `limits_url`/`terms_url` became a list of labelled links, since Ollama has one page that is neither. `quirks` became the `KNOWN_MODELS` table.
- **Exhaustive matches:** `PresetId`, `Protocol` and `ReasoningEffort` are not `#[non_exhaustive]`, so a preset added by a later change does not compile until every place handles it.
- **"Free models only"** appears whenever the list has free models, today only on OpenRouter.
- **System proxies** are not used for loopback and local-network addresses; reqwest does not exempt them and on macOS ignores the user's exception list.
- **Timeouts:** 120 s, and 300 s without data, but 30 min each for Ollama and Custom, which may load a model and read the whole prompt first.
- **Sign-in address** is always shown while waiting: on Linux a failing `xdg-open` is not reported.
- **No model list and no model id** (Custom): not verified; the message asks to check the URL or enter a model id.
- **Known gap:** genai 0.7.6 drops a stream chunk with `"error": null`, so a server that sends the field in every chunk fails. No such server is known; fix it in genai.
- **`http://` with a key** is accepted for any host: servers in a VPN or a home network often have no TLS, and the user typed the address.
- **`Role`** is the domain model's type.
- **An endpoint is saved just before its key** is stored (after a sign-in or on Save) and restored if that fails; Cancel removes a new one with its key. So a quit leaves no key without its endpoint. A shutdown hook waits for running key changes. If storing fails during that wait, the endpoint stays and shows "Key missing"; saving it again without a key repairs a Custom one.
- **Declined sign-in:** OpenRouter leaves out `state`, so the callback only gets a "not completed" page and Parley keeps waiting until Cancel or the timeout.
- **Unusable `[[endpoints]]` entries** (e.g. a preset of a newer version) are skipped but kept in the file on save.
- **Default model missing from the list:** a preselected one is replaced, an id the user typed is kept, and for one picked or saved earlier the user has to choose again or "Save anyway".
- **Protocol objects are not cached by the app:** `Services::protocol` creates one per call; change 8 decides who keeps it (it holds the listed capabilities).
- **Endpoint id:** random UUID. A `default_endpoint` that no longer exists falls back to the first endpoint. An endpoint entry that cannot be read is skipped, the others stay.
- **`needs_key`:** true for a preset that requires a key and for a Custom endpoint saved with one. Without its key such an endpoint fails with `Auth` before any request.
- **`::` in model ids:** genai also cuts a namespace off the start of an id; the `extra_body.model` hatch restores it too.
- **Errors within Ollama replies** (`{"error": …}` line): genai ignores them; read from the raw frame like the Gemini block reason.
- **Early close:** genai reports a normal end when Gemini or Ollama closes early. Without a stop reason (Ollama: and without usage) it is `Network(Closed)`.
- **Ollama without thinking levels** gets `think: true` for any effort but Off.
- **Gemini ids without a version** (`gemini-flash-latest`) get no effort control: whether a level or a budget applies is unknown.
- **Redirects are not followed:** `x-goog-api-key` would go to the new host. Of `links.next` only the query is used, below the endpoint's base URL.
- **List and verify calls** time out after 30 s and are not retried.
- **Provider messages** are cut to 300 characters, HTML is dropped, the endpoint's key is replaced by `***`.
- **Log:** a separate filter keeps `genai` out even if `RUST_LOG` names it.
- **Local reset time** is formatted with `jiff` (24 h).
- **Sign-in key:** stored as soon as it arrives; cancelling a new endpoint deletes it again. "Remove key" acts at once.
- **Saving without a default model** asks for one and offers "Save anyway", e.g. for an Ollama server without models.
- **Keychain access:** `KeyringStore` caches keys for the run; Settings reads keys when it opens, only to show "Key missing". Removing an endpoint whose key cannot be deleted removes it and shows the error.
- **`parley-providers` depends on `parley-platform`** for the loopback listener.
- **License:** `webpki-root-certs` (CDLA-Permissive-2.0, data) is an exception in `deny.toml`; reqwest's `rustls` feature brings it in.

### Testing against genai
wiremock serves each preset at a local base URL. Request tests assert the JSON body, URL and headers genai sends (model id, token-limit field, reasoning fields, `extra_body` merges, `x-goog-api-key`, no `Authorization` for keyless endpoints). Stream tests feed recorded SSE (Gemini, OpenAI-compatible) and NDJSON (Ollama) bodies back through genai and assert the resulting `ChatEvent` sequence. Error fixtures: Gemini 400 `API_KEY_INVALID`, 429 per-minute (`RetryInfo` 5 s → retried) and per-day (`QuotaFailure` per-day `quotaId` → `Quota(Daily)` with the Pacific-midnight text), `SAFETY` finish, blocked prompt, 503; OpenRouter 402, 429 with `X-RateLimit-Reset`, mid-stream `error` frame; Groq 413 TPM, 429 `retry-after`. Fixtures live in `crates/parley-providers/tests/fixtures/<preset>/`; live-recorded ones have keys and ids removed.

## Risks / Trade-offs

- [genai behaviour changes between versions] → exact pin; fixture tests cover every mapping Parley relies on; upgrades are their own change.
- [genai gaps (suffix parsing, lost Gemini block reason, no Gemini `XHIGH`, one-page model lists)] → escape hatches via `extra_body`, an explicit Gemini effort and thin hand-written calls inside `parley-providers`; upstream issues filed.
- [Free tiers change limits and terms without notice] → no numbers in the UI; errors report what the server says; links go to the provider's pages.
- [Free tiers may use prompts] → stated in the hint before the user adds the endpoint; Ollama and Custom keep data local.
- [Binary size: genai compiles all its adapters, no per-adapter features] → accepted cost, not measured.
- [Static capability table goes stale] → only a fallback; Gemini, OpenRouter and Ollama report capabilities; unknown models default to text-only and the server's own error is shown when a guess is wrong.
- [300 s read timeout hides a dead connection for long] → Stop always works; the timeout only matters when nobody is watching.
- [Keychain prompts on macOS for unsigned builds] → read once per run; signed releases (change 15) keep a stable identity.

## Open Questions

All need live keys or a real browser sign-in:
- Whether OpenRouter accepts `http://127.0.0.1:<port>/callback` (docs only name localhost); if so, use it and drop the `[::1]` bind.
- Exact Gemini per-day `quotaId` values and OpenRouter's per-day 429 body; pinned once a live response is recorded.
- Whether Groq still puts streamed usage only in `x_groq.usage` (genai reads only that path for Groq). Its list documents `context_window`; `max_completion_tokens` is read if present.
- Whether to send OpenRouter's optional app attribution headers (`HTTP-Referer`, `X-Title`) once the project has a public URL.
