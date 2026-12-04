# Tasks

## 1. Library and defaults

- [ ] 1.1 Add `Prompt` and `PromptLibrary` in `parley-core::prompts` stored in `prompts.toml` (atomic write, corrupt-file rename, sort by name, duplicate) and `default_prompt` in `Settings` (cleared when its prompt is deleted); verify unit tests with a temp dir for round-trip, corrupt file, duplicate and deleting the default
- [ ] 1.2 Copy the default prompt's text into new sessions; verify `update()` tests for a default, no default, and a library edit after creation leaving the session unchanged

## 2. Request mapping

- [ ] 2.1 Set `ChatRequest.system` from the session (trimmed, `None` when empty) in `chat::build_request`; verify table-driven tests
- [ ] 2.2 Add end-to-end wiremock tests from a session to the request body for Gemini (`systemInstruction`), Groq and OpenRouter (`system` message), Ollama (`system` message), a Gemma model on Gemini (prepended to the first user message) and an empty prompt; verify they pass with the change 5 protocols (changes 6 and 23 add their presets' cases)

## 3. UI

- [ ] 3.1 Add the Settings section "System prompts" (list, add, edit, duplicate, delete with confirmation, default pick list with None); verify `update()` tests for every scenario in the library and default requirements and an `iced_test` view test of the list
- [ ] 3.2 Add the header button with set-indicator and the editor panel (`text_editor`, insert from library with replace confirmation, save to library with name prefilled from the first line, clear, character count, save 500 ms after typing and on close); verify `update()` tests with paused time for the debounce, and that a reply in progress keeps its prompt; `iced_test` view test for the indicator
- [ ] 3.3 Document system prompts (library, default, per session, how each provider receives them) in `docs/system-prompts.md`; verify it matches the wire table in design.md
