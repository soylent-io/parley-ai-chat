# Design

## Context

`Session.system_prompt` exists in the domain model and store (architecture in `openspec/references/architecture.md`, change 4). `ChatRequest.system` and its wire mapping per protocol exist from change 5 (genai `ChatRequest::with_system`); paid presets add theirs in changes 6 and 23. Settings storage comes from change 1, the chat menu, the parameters panel and the message bar from the chat redesign. `chat::build_request` already copies the session's prompt into `ChatRequest.system`.

## Goals / Non-Goals

**Goals:** reusable prompts, a sensible default for new chats, a visible per-session prompt, identical behaviour across providers.

**Non-Goals:** template variables (date, user name), per-endpoint or per-model defaults, prompt sharing or import/export, versioning of library entries.

## Decisions

### Library in `prompts.toml`
`Prompt { id: Uuid, name, text, updated_at }` in `<config dir>/prompts.toml`, written atomically with the same helper as `settings.toml`; parse errors follow the same "rename to `.corrupt-<timestamp>`, start empty, log a warning" rule. `settings.toml` gets `default_prompt = <id>` (optional). Alternative: a store table — rejected: prompts are user configuration, small and human-editable, and a separate file avoids a store migration that would collide with changes 11 and 13 running in parallel.

Names need not be unique; the list is sorted by name. Deleting the default prompt clears `default_prompt`.

### Sessions hold a copy
A new session copies the default prompt's text into `sessions.system_prompt`. "Insert from library" copies text too. Sessions never reference library ids, so editing or deleting an entry never changes a session, and exports (change 10) contain the exact text that was used.

### Editor opened from the chat menu
The chat's ⋮ menu gets "System prompt" ("Hide system prompt" while it is open), next to "Parameters". Unlike "Parameters" it is there without an endpoint too. It opens a panel where the parameters open, above the messages; opening one closes the other, so the messages keep their room. The panel has a `text_editor` (up to 12 lines, then scrolls), "Insert from library" `pick_list` (replaces the text; asks first when the current text is not empty), "Save to library…" (asks for a name, prefilled from the first line), "Clear" and the character count.

While the session has a non-empty prompt, the message bar shows an icon button with the hint "System prompt" between + and the endpoint; it opens and closes the panel. Without a prompt there is no button: most chats have none, and the bar is narrow in a small window. Alternative: a mark on the ⋮ button, rejected because it does not say what is set.

Edits are saved to the session 500 ms after the last keystroke and when the panel closes, also by switching to another chat. The prompt applies from the next message; a reply in progress keeps the prompt it was sent with.

### Mapping to the wire
`chat::build_request` already sets `ChatRequest.system = session.system_prompt`; this change trims it and makes it `None` when empty. The protocols map it (change 5; Anthropic in change 6):

| Protocol / preset | Wire form |
|---|---|
| Gemini | `systemInstruction: {parts: [{text}]}` |
| OpenAI Chat Completions (OpenRouter, Groq, Custom; OpenAI, DeepSeek, Qwen in change 23) | first message, role `system` (genai never sends `developer`) |
| Ollama native | first message, role `system` |
| Anthropic Messages (change 6) | top-level `system` string |
| Model without system prompt support (`capabilities.system_prompt == false`, e.g. Gemma models on the Gemini API) | prepended to the first user message, separated by a blank line |

The prompt is sent on every request (all protocols are stateless). Switching a session's model or protocol (change 11) needs nothing extra.

### Settings section
"System prompts": list (name, first line of text), add, edit (name + `text_editor`), duplicate, delete with confirmation, and a "Default for new chats" pick list with "None". Settings is a window of its own, so both windows use the one library in the app state: a change in Settings shows at once in an open chat's "Insert from library", and "Save to library…" shows at once in Settings.

## Risks / Trade-offs

- [Long prompts cost tokens on every request] → the editor shows the character count; no limit enforced.
- [Prompt edited while a reply streams] → saved for the next message only; the running request is unchanged.
