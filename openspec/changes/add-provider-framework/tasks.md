# Tasks

## 1. Protocol types and errors

- [ ] 1.1 Add `parley-core::llm` with `ChatProtocol` (`async-trait`), `ChatRequest`, `ChatMessage`, `Part`, `Params`, `ReasoningEffort`, `ChatEvent`, `StopReason`, `Usage`, `Capabilities`, `ModelInfo`, `ProviderError` per design.md (enums `#[non_exhaustive]`, request/capability structs `Default`); add `Endpoint`, `EndpointId`, `Protocol`, `PresetId` to `parley-core`; verify a fake protocol implements the trait and serde round-trip tests for `Endpoint`
- [ ] 1.2 Add `ProviderError::user_message(&EndpointContext)` with endpoint hints (Ollama connect, rate-limit seconds, Settings pointer for auth); verify table-driven tests per kind and a test that no output contains the key
- [ ] 1.3 Document the stream contract (event order, end after `Done`/`Err`, cancellation by drop, retry rules) in rustdoc; verify `cargo doc -p parley-core` builds without warnings

## 2. genai integration

- [ ] 2.1 Create `parley-providers` with `genai = "=0.7.6"` and `reqwest` 0.13; build one `genai::Client` with `with_reqwest(shared)` (10 s connect timeout, user agent) and the `ServiceTarget` builder (normalized base URL, `AuthData` from `ApiKey`, keyless `RequestOverride`, adapter kind per preset incl. `from_model` routing for OpenAI); verify unit tests for every preset's target and URL normalization with and without a trailing slash
- [ ] 2.2 Implement pure `chat_options()` and `to_genai_request()` (captures, timeouts, temperature gating, reasoning mapping and clamping per preset, Qwen `enable_thinking`, effort-suffix escape hatch, system prompt trim/omit/fallback, `Unsupported` for attachment parts); verify table-driven unit tests per row of the preset table in design.md
- [ ] 2.3 Assert the HTTP bodies genai sends: wiremock request-body tests per preset (OpenAI `gpt-5*` with `max_completion_tokens` and no `temperature`, DeepSeek thinking enabled/disabled, Qwen `enable_thinking`, `qwen3-max` id kept with no effort, Ollama `think`, keyless Custom without `Authorization`); verify fixtures under `crates/parley-providers/tests/fixtures/<preset>/`
- [ ] 2.4 Map genai stream events to `ChatEvent` (usage, stop reasons incl. `refusal`, empty chunks dropped, missing `End` → `Network(Closed)`); verify by feeding recorded SSE/NDJSON fixtures through genai per preset (OpenAI, DeepSeek reasoning, Qwen reasoning, Ollama thinking, Custom without `[DONE]`)
- [ ] 2.5 Implement `classify(&genai::Error)` (boxed source-chain downcast to `HttpError`/`webc::Error`/`reqwest::Error`/`StreamTimeout`, `ChatResponse` bodies, lenient body shapes, `retry-after`/`retry-after-ms`/`x-should-retry`, `insufficient_quota`, context length, model not found) with genai `Display` text never logged verbatim; verify table-driven tests for every row of the error table and wiremock tests for 401, 402, 429, 503 and a mid-stream error frame
- [ ] 2.6 Add the retry wrapper (max 2, only before the first `ChatEvent`, `retry_after` ≤ 30 s or 1 s/2 s with jitter, honours `x-should-retry: false`); verify wiremock tests for 503-then-200, 429 with `retry-after: 5`, 429 with `retry-after: 120` (no retry), error after partial text (no retry)
- [ ] 2.7 Verify cancellation and timeouts with a small in-test TCP server that streams slowly: dropping the stream closes the socket within 1 s and yields nothing further; a paused-time test where no bytes for 300 s yields `Network(Timeout)`

## 3. Endpoints, presets and secrets

- [ ] 3.1 Add the preset table (adapter kind, base URLs, Qwen regions → `QwenCloud`/`Aliyun`, key requirement, key URL, quirks, `known_models` capability table); verify table-driven tests per preset
- [ ] 3.2 Add `endpoints` and `default_endpoint` to `Settings` (change 1) with the default-endpoint rules (first saved, reassign on remove); verify unit tests for add, remove default, remove last, and loading a file without these keys
- [ ] 3.3 Add `SecretStore` in `parley-platform` with `KeyringStore` (service `io.soylent.parley`, platform features per design.md) and `MemorySecretStore`; `ApiKey` redacts in `Debug`/`Display`; verify fake-store tests, a `format!("{:?}")` test, and a test that saving an endpoint leaves no key in the written `settings.toml`
- [ ] 3.4 Map keyring "no storage access"/"platform failure" to a named error with the Linux Secret Service hint; verify with a failing fake store; manually verify save/read/delete on macOS Keychain, Windows Credential Manager and Linux Secret Service (GNOME Keyring)

## 4. Models and verify

- [ ] 4.1 Implement `models()` via genai `all_model_names` (OpenAI non-chat filter) and the hand-written Ollama `POST /api/show` (4 in parallel, fallback to the static table), and `verify()` (models; Custom 404 → 1-token chat); verify wiremock tests for each preset, Ollama connection refused, and a Custom endpoint without `/models`
- [ ] 4.2 Add a dev-only test helper that loads `.env` from the main clone (parent of `git rev-parse --path-format=absolute --git-common-dir`), else the worktree's `.env`, and skips with a message when a key is missing; add `#[ignore]` live contract tests per preset using `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`, `DASHSCOPE_API_KEY`, `OLLAMA_BASE_URL` (stream a short reply, reasoning on/off, list models, `qwen3-max` id); verify helper unit tests for both lookup paths with a temp git repo, and that tests skip cleanly without keys and print no key values
- [ ] 4.3 Check fixtures for secrets; verify a test scanning `tests/fixtures/` for `sk-` and `Bearer ` patterns

## 5. Settings → Providers

- [ ] 5.1 Add the Providers section (list with status and default marker, add from preset, Qwen region, masked key, "Get a key" link, Verify, Save with verify, "Save anyway" on network errors, default-model pick list with free-text fallback, edit, remove with confirmation, set default) in `src/ui/settings/providers.rs`; verify `update()` tests with fake `SecretStore` and fake protocol for every scenario in `specs/provider-endpoints/spec.md`
- [ ] 5.2 Add `iced_test` view tests for the empty state, the add form per preset (Ollama without key field) and an endpoint with "Key missing"; verify they run headless in `cargo test`
- [ ] 5.3 Document endpoint setup per preset (where to get a key, Qwen regions, Ollama, custom servers, keychain per OS) and the genai version pin in `docs/providers.md`; verify each preset in the table has a section
