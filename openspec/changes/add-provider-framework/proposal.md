# Proposal

## Why

Every chat feature needs to send a conversation to a model and stream the reply back, across six presets with different wire formats and quirks (reasoning fields, token-limit names, regional URLs, no key for Ollama). The maintainer chose `genai` for the wire protocols; Parley still needs its own protocol trait, error taxonomy and endpoint settings so the UI never sees HTTP or genai types, and so genai can be bypassed per provider where it falls short.

## What Changes

- `parley-core::llm`: the `ChatProtocol` trait and its types (`ChatRequest`, `ChatEvent`, `Capabilities`, `ModelInfo`, `ProviderError` with `user_message()`), shape in `openspec/references/architecture.md`.
- New crate `parley-providers` implementing `ChatProtocol` on `genai` `=0.7.6`: one `genai::Client` on Parley's shared `reqwest` client, an explicit `ServiceTarget` per request, `ChatOptions` per preset, mapping of genai stream events and errors to Parley types.
- Error taxonomy (auth, permission, quota, rate limit with retry-after, overloaded, context too long, model not found, invalid request, server, network, protocol, unsupported) with one user-facing sentence per kind and endpoint hints (Ollama: "Is Ollama running?").
- Automatic retry only before the first event (short rate limits, overloaded, 5xx, connect errors), max 2 retries.
- `Endpoint` config in `settings.toml` and the preset table; API keys in the OS keychain through a `SecretStore` trait in `parley-platform`.
- Presets in this change: OpenAI, DeepSeek, Qwen (region), Ollama (native API, no key), Custom; Anthropic follows in change 6.
- Narrow escape hatches where genai does not cover a need: `extra_body` for Qwen thinking and model ids ending in an effort word, a thin hand-written `GET /api/show` for Ollama capabilities.
- Settings → Providers: add endpoint from a preset, enter key (stored in the keychain), verify, list models, choose default model, set the default endpoint, edit, remove.
- wiremock fixtures per preset asserting the HTTP body genai sends and feeding recorded SSE/NDJSON back through genai.

## Capabilities

### New Capabilities
- `provider-endpoints`: configuring endpoints from presets, storing keys in the keychain, verifying, listing models, default endpoint and model.
- `chat-protocol`: the streaming contract shared by all providers (events, cancellation, retries, error taxonomy and messages) and its implementation for the OpenAI-compatible presets and Ollama.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: `llm` module (trait and types), `Endpoint`, `EndpointId`, `Protocol`, `PresetId`, settings fields `endpoints`/`default_endpoint`.
- New crate `crates/parley-providers` (`genai_protocol`, `options`, `events`, `errors`, `preset`, `ollama_show`); the only crate depending on `genai`.
- `parley-platform`: `secrets` module (`SecretStore` trait, `keyring` adapter, in-memory fake).
- `parley-app`: `src/ui/settings/providers.rs`.
- Dependencies: `genai = "=0.7.6"` (default features: `rustls-tls`, `system-proxy`), `reqwest` 0.13 (same major as genai, so errors downcast), `futures`, `async-trait`, `keyring`, `wiremock` (dev).
- Used by changes 6 (Anthropic), 8 (chat view), 9 (attachments), 11 (model switching), 12 (system prompts), 17 (tool calling).
