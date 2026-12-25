# Design

## Context

Endpoints, models, `Capabilities` and `Params` come from change 5 (paid presets add capability rows in changes 6 and 23); sessions, the store and `chat::build_request` from changes 4 and 8. Architecture in `openspec/references/architecture.md`. Change 8 already gives a new session the default endpoint and model and falls back to the default endpoint when a session's endpoint was removed; this change keeps that rule.

## Goals / Non-Goals

**Goals:** switch model per session in two clicks; never send a parameter the model rejects; work offline with the last known model list.

**Non-Goals:** per-model default parameters, user-edited capability overrides, comparing models side by side, cost estimates.

## Decisions

### Session parameters
`SessionSettings.params` is `llm::Params { temperature, max_tokens, reasoning }`, the type of `ChatRequest.params` (a separate `SessionParams` would have the same fields), stored as JSON in a new `sessions.params` column (`NULL` = all unset). Values are kept when the model changes; only those the current model supports are sent, so switching back restores them. `build_request` copies them into `ChatRequest.params` after gating by `capabilities(model)`:

- temperature: only if `capabilities.temperature`; range 0.0 to `max_temperature` (Gemini reports it), else 0.0–2.0. Gemini 3 models work best at their default; the panel shows "Gemini 3 recommends the default temperature" when a value is set for them. Paid-preset rules (Anthropic, OpenAI reasoning models) are in changes 6 and 23.
- max tokens: 1 to `max_output_tokens` when known; clamped at send time.
- reasoning: only levels in `capabilities.reasoning`; a stored level the model lacks is clamped to the nearest supported one, `Off` dropped when unsupported (e.g. Gemini 3 and 2.5 Pro, which cannot turn thinking off; see change 5).

Gating is a pure function `llm::effective_params(&Params, &Capabilities) -> Params`, used by `build_request`, the protocols and the panel. Stored values that cannot be read count as unset.

### Picker
In the chat header: endpoint `pick_list` and model `combo_box` (iced 0.14; filters as you type, Enter chooses the first match; `combo_box` cannot accept other text, so a typed id not in the list is offered as the last entry `Use “id”`), a refresh button, and a "Parameters" toggle opening a one-row panel below the header (temperature slider with "Default" reset, max tokens number field, reasoning segmented buttons "Default · Off · Low · …"). Changing the endpoint selects that endpoint's default model. Changes are saved to the session immediately and apply from the next send; a reply in progress keeps its model. Disabled while no endpoint is configured or the chat is loading. Whether the panel is open is shared by all chats and not saved. A line below the picker shows how current the list is.

The header is `ui/chat/header.rs`, a column that later changes add to (system prompt, change 12).

Each assistant reply already shows the model that produced it (change 8), so a mid-session switch stays visible in the history. Switching to another protocol is safe: history is sent as text, and thought signatures are sent only to the model that produced them (Gemini in change 5, Anthropic in change 6).

Models with `ModelInfo.free` (OpenRouter) carry the "Free" badge, and the picker has the same "Free models only" toggle as change 5's settings, on by default, shown if an endpoint lists free models, shared by all pickers and not saved.

A model missing from the list keeps working: the picker marks it "Not listed by <endpoint>" and requests still go out; the server's error is shown if it is gone.

### Model list cache
Table `model_cache(endpoint_id TEXT PK, fetched_at, models TEXT /*JSON ModelInfo[] with capabilities*/)`. Pure `needs_refresh(entry, now)` → true when missing or older than 24 h. The app reads all lists at startup and keeps them in memory (`app::models::Models`); an unreadable list counts as missing. Refresh runs in the background when the picker opens with a stale entry, on the refresh button, and after an endpoint's URL or key changes (that also deletes the old entry; so must the region once presets have one, change 23). Saving a verified endpoint caches the list the form just fetched instead. A fetch that a later one or such a change overtook is ignored. A failed refresh keeps the old list and shows "Updated <time> · refresh failed" with the error sentence. Protocols are created per request (change 5) and get the used model from the cached list, so `capabilities()` is right offline and no protocol outlives a changed URL or key. This replaces the protocols `Services` kept in change 9: the attachment check uses the same list. A model missing from a cached list counts as unlisted without asking the provider; without a list the check loads one. Sending a message refreshes a missing or stale list for the next one. Removing an endpoint deletes its entry.

Alternative: cache in `settings.toml` — rejected, the list is data that changes often and can be large (OpenRouter lists hundreds of models).

### Defaults for new sessions
Settings section "New chats": endpoint and model (writes `default_endpoint` and that endpoint's `default_model` from change 5) and default parameters (`[new_session] temperature`, `max_tokens`, `reasoning`, all optional). Creating a session copies endpoint, model and parameters into the session row; **New chat** on a reused empty chat sets them again. Nothing references the defaults afterwards, so changing defaults never touches existing sessions.

## Risks / Trade-offs

- [Static capabilities wrong for an unknown OpenAI-compatible model] → unknown models get no reasoning control and temperature allowed; the server's error names the problem. User overrides are a non-goal for now.
- [Large model lists make the combo box slow] → filtering is substring on ids in memory; lists of a few hundred are fine.
- [Parameters kept but not sent confuse users] → unsupported controls are hidden, and the panel shows "Not supported by <model>" for a stored value that is ignored.

## Migration Plan

One store migration: add `sessions.params` (nullable) and create `model_cache`. Existing sessions get `NULL` (provider defaults). Tested from every earlier schema version, per the store's migration harness.
