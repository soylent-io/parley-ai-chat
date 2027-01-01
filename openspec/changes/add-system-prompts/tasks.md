# Tasks

## 1. Library and defaults

- [ ] 1.1 Add `Prompt` and `PromptLibrary` in `parley-core::prompts` stored in `prompts.toml` (atomic write, corrupt-file rename, sort by name, duplicate) and `default_prompt` in `Settings` (cleared when its prompt is deleted); verify unit tests with a temp dir for round-trip, corrupt file, duplicate and deleting the default
- [ ] 1.2 Copy the default prompt's text into new sessions; verify `update()` tests for a default, no default, and a library edit after creation leaving the session unchanged

## 2. Request mapping

- [ ] 2.1 Trim the session's prompt in `chat::build_request` and leave it out when empty (it is already passed on as it is); verify table-driven tests
- [ ] 2.2 Add end-to-end wiremock tests from a session to the request body for Gemini (`systemInstruction`), Groq and OpenRouter (`system` message), Ollama (`system` message), a Gemma model on Gemini (prepended to the first user message) and an empty prompt; verify they pass with the change 5 protocols (changes 6 and 23 add their presets' cases)

## 3. UI

- [ ] 3.1 Add the Settings section "System prompts" (list, add, edit, duplicate, delete with confirmation, default pick list with None); verify `update()` tests for every scenario in the library and default requirements and an `iced_test` view test of the list
- [ ] 3.2 Add "System prompt" to the chat menu (also without an endpoint), the message bar button shown only while a prompt is set, and the editor panel, which takes turns with the parameters panel (`text_editor`, insert from library with replace confirmation, save to library with name prefilled from the first line, clear, character count, save 500 ms after typing and on close); verify `update()` tests with paused time for the debounce, that switching chats saves, that opening one panel closes the other, that a library change in Settings shows in the open chat's list, and that a reply in progress keeps its prompt; `iced_test` view tests for the menu entry and for the button with and without a prompt
- [ ] 3.3 Document system prompts (library, default, per session, how each provider receives them) in `docs/system-prompts.md`; verify it matches the wire table in design.md
