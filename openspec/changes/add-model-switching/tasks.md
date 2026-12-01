# Tasks

## 1. Session parameters and request building

- [ ] 1.1 Add `SessionParams` to `Session` and the store migration (`sessions.params` JSON, `model_cache` table); verify migration tests from every earlier schema version and round-trip tests for `NULL` and full params
- [ ] 1.2 Implement pure `effective_params(&SessionParams, &Capabilities) -> Params` (temperature gating and range, max tokens clamp, reasoning clamp, `Off` dropped when unsupported) and use it in `chat::build_request`; verify table-driven tests including an Anthropic model, an OpenAI reasoning model and an unknown model
- [ ] 1.3 Copy endpoint, model and default parameters into a new session; verify `update()` tests that changing defaults afterwards leaves the session unchanged

## 2. Model list cache

- [ ] 2.1 Add store calls for `model_cache` (get, put, delete by endpoint) and pure `needs_refresh(entry, now)`; verify in-memory store tests and table-driven tests for missing, fresh and 24 h-old entries
- [ ] 2.2 Refresh in the background on picker open when stale, on the refresh button, and after endpoint URL/key/region edits (delete old entry); keep the old list on failure; delete on endpoint removal; verify `update()` tests with a fake protocol for each trigger, a failing refresh and removal
- [ ] 2.3 Build protocols with cached `ModelInfo` at startup so `capabilities()` works offline; verify a test that a protocol created from cache reports cached capabilities without network

## 3. Picker and parameters UI

- [ ] 3.1 Add the chat header picker (endpoint `pick_list`, model `combo_box` with typed ids, "Not listed" mark, tools icon and "No tools" mark from `capabilities.tools`, refresh button, last-updated / refresh-failed text); switching saves the session and does not affect a reply in progress; verify `update()` tests for every scenario in the per-session endpoint and model requirement
- [ ] 3.2 Add the parameters panel (temperature slider with Default reset, max tokens field, reasoning buttons from capabilities, "Not supported by <model>" for ignored stored values); verify `update()` tests and `iced_test` view tests for a Claude 5 model (no temperature), an OpenAI reasoning model and a model with no reasoning control
- [ ] 3.3 Add the Settings section "New chats" (endpoint, model, default parameters) writing `default_endpoint`, the endpoint's `default_model` and `[new_session]`; verify `update()` tests and a settings round-trip test
- [ ] 3.4 Document model switching, parameters per provider and the cache in `docs/models.md`; verify it lists which parameters each preset supports
