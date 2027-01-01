# Proposal

## Why

Users reuse instructions ("answer in German", "you are a code reviewer") across chats. Without system prompts they paste them into the first message, where they scroll away and are not applied to new sessions.

## What Changes

- Prompt library in Settings: named prompts (name + text), add, edit, duplicate, delete.
- Default system prompt for new sessions, chosen from the library (or none).
- Per-session system prompt editor, opened from the chat's ⋮ menu: edit text, insert from the library, save to the library, clear; applies from the next message.
- A button in the message bar while the chat has a prompt; it opens the editor.
- A session keeps its own copy of the prompt; editing or deleting a library entry does not change existing sessions.
- The session's prompt is sent with every request: Gemini `systemInstruction`, OpenAI-compatible (OpenRouter, Groq, Custom) and Ollama first message with role `system` (Anthropic top-level `system` once change 6 lands); the wire mapping (change 5) and passing the session prompt into `ChatRequest.system` exist, this change trims it and leaves out an empty one (see `openspec/references/architecture.md`).

## Capabilities

### New Capabilities
- `system-prompts`: the prompt library, the default prompt for new sessions, per-session prompts and how they reach the model.

### Modified Capabilities
- `chat-view`: the message bar also holds the system prompt button.

## Impact

- `parley-core`: `prompts` module (`Prompt`, `PromptLibrary` stored in `<config dir>/prompts.toml`), settings field `default_prompt`; `chat::build_request` trims the prompt and leaves out an empty one.
- `parley-app`: Settings section "System prompts", `src/ui/chat/system_prompt.rs` (editor panel), an entry in the chat menu (`src/ui/chat/header.rs`) and a button in the message bar (`src/ui/chat/composer.rs`).
- Uses the existing `sessions.system_prompt` column (change 4); no store migration.
