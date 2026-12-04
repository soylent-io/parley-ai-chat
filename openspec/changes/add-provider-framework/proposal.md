# Proposal

## Why

Every chat feature needs to send a conversation to a model and stream the reply back. The first release ships only providers usable at no cost: Ollama, Gemini's free tier, OpenRouter's free models, Groq's free tier and any OpenAI-compatible local server. They differ in wire format and quirks (Gemini's native API and thought signatures, free-tier limits reported in different ways, OpenRouter sign-in, no key for Ollama). The maintainer chose `genai` for the wire protocols; Parley still needs its own protocol trait, error taxonomy and endpoint settings so the UI never sees HTTP or genai types, and so genai can be bypassed per provider where it falls short.

## What Changes

- `parley-core::llm`: the `ChatProtocol` trait and its types (`ChatRequest`, `ChatEvent`, `Capabilities`, `ModelInfo`, `ProviderError` with `user_message()`), shape in `openspec/references/architecture.md`.
- New crate `parley-providers` implementing `ChatProtocol` on `genai` `=0.7.6`: one `genai::Client` on Parley's shared `reqwest` client, an explicit `ServiceTarget` per request, `ChatOptions` per preset, mapping of genai stream events and errors to Parley types.
- Error taxonomy (auth, permission, quota with daily free limits and balance, rate limit with retry-after, overloaded, context too long, per-minute token limit, model not found, blocked by safety filters, invalid request, server, network, protocol, unsupported) with one user-facing sentence per kind, e.g. "Daily free limit reached for <model>; it resets at midnight Pacific time".
- Automatic retry only before the first event (short rate limits, overloaded, 5xx, connect errors), max 2 retries.
- `Endpoint` config in `settings.toml` and the preset table; API keys in the OS keychain through a `SecretStore` trait in `parley-platform`.
- Presets: Ollama (native API, no key), Gemini (AI Studio key, native Gemini API), OpenRouter (key or "Sign in with OpenRouter" via OAuth PKCE with a loopback redirect), Groq, Custom OpenAI-compatible. Anthropic (change 6) and OpenAI, DeepSeek, Qwen (change 23) come after the first release.
- Gemini: thinking level or budget, thought summaries, thought-signature round trip, system instruction, safety blocks and free-tier quota errors; default model is the current Flash-Lite model from the list.
- Narrow escape hatches where genai does not cover a need: `extra_body` for OpenRouter reasoning, Groq reasoning format and model ids ending in an effort word; an explicit effort for Gemini; thin hand-written model-list calls (Gemini, OpenRouter, Groq pagination and metadata, Ollama `/api/show`).
- Settings → Providers: a "Free options" hint per preset with links to its limits and terms and a note that free tiers may use prompts; add endpoint from a preset, enter key or sign in, verify, list models (OpenRouter "Free" badge and "Free models only" filter), choose default model, set the default endpoint, edit, remove.
- wiremock fixtures per preset asserting the HTTP body genai sends and feeding recorded SSE/NDJSON back through genai.

## Capabilities

### New Capabilities
- `provider-endpoints`: configuring endpoints from presets, storing keys in the keychain, OpenRouter sign-in, verifying, listing models, default endpoint and model.
- `chat-protocol`: the streaming contract shared by all providers (events, cancellation, retries, error taxonomy and messages) and its implementation for the first-release presets.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: `llm` module (trait and types), `Endpoint`, `EndpointId`, `Protocol`, `PresetId`, settings fields `endpoints`/`default_endpoint`.
- New crate `crates/parley-providers` (`genai_protocol`, `options`, `events`, `errors`, `preset`, `models`, `gemini`, `openrouter_auth`, `ollama_show`); the only crate depending on `genai`.
- `parley-platform`: `secrets` module (`SecretStore` trait, `keyring` adapter, in-memory fake), `opener::open_url` (reused by change 8), `loopback` listener (reusable by change 19).
- `parley-app`: `src/ui/settings/providers.rs`.
- Dependencies: `genai = "=0.7.6"` (default features: `rustls-tls`, `system-proxy`), `reqwest` 0.13 (same major as genai, so errors downcast), `futures`, `async-trait`, `keyring`, `opener`, `sha2`, `base64`, `rand`, `wiremock` (dev).
- Live contract tests use `GEMINI_API_KEY`, `GROQ_API_KEY`, `OPENROUTER_API_KEY`, `OLLAMA_BASE_URL` from `.env`.
- Used by changes 6 and 23 (paid presets), 8 (chat view), 9 (attachments), 11 (model switching), 12 (system prompts), 17 (tool calling).
