# Proposal

## Why

After change 8 every session uses the default endpoint and its default model, with provider-default parameters. Users want to try another model for one chat, switch mid-conversation, and tune temperature, reply length or reasoning effort, without changing their defaults.

## What Changes

- Model picker in the chat header: endpoint and model of the open session, searchable, accepting a typed model id; switching applies from the next message.
- Model list cache per endpoint in the store, refreshed when older than 24 h, on demand (refresh button) and after the endpoint is edited; capabilities are cached with it.
- Per-session parameters: temperature, max tokens, reasoning effort; each shown only when the model's capabilities support it (see `ChatProtocol::capabilities` in `openspec/references/architecture.md`), unset = provider default.
- Defaults for new sessions: default endpoint and model (from change 5) plus default parameters in Settings; a new session copies them.
- A session keeps its endpoint, model and parameters when the defaults change.
- Tool support (change 17) shown per model in the picker.

## Capabilities

### New Capabilities
- `model-selection`: choosing endpoint, model and parameters per session, the model list cache, and defaults for new sessions.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: `SessionParams` on `Session`; `chat::build_request` passes them into `ChatRequest.params`; settings `[new_session]` defaults.
- Store (change 4): migration adding `sessions.params` (JSON) and table `model_cache`.
- `parley-providers`: protocols accept cached `ModelInfo` so `capabilities()` works before the first network call.
- `parley-app`: `src/ui/chat/header.rs` (picker, parameters panel), Settings section "New chats".
