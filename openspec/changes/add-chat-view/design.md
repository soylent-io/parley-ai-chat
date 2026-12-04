# Design

## Context

Streaming flow, `ChatEvent`, `ChatProtocol` and the domain model are in `openspec/references/architecture.md`. Sessions and messages come from the store (change 4) and the sidebar selection (change 7); endpoints, keys and the default endpoint come from change 5. Requirements are in `specs/chat-view/spec.md`.

iced 0.14 facts this design relies on (checked against the 0.14.0 sources):
- `widget::markdown::Content::push_str` parses incrementally (re-parses only the last item plus new text); `markdown::view_with` takes a custom `Viewer` whose `code_block(settings, language, code, lines)` hook gets the raw code.
- With `highlighter`, code blocks use a fixed `Base16Ocean` syntax theme, independent of the app theme.
- `text_editor(...).key_binding(Fn(KeyPress) -> Option<Binding<Message>>)` with `Binding::Custom(msg)` and `Binding::from_key_press` for the defaults.
- `scrollable(...).id(..).on_scroll(Fn(Viewport))`; `widget::operation::snap_to_end(id)` scrolls to the end.
- `iced::clipboard::write` is text-only, which is enough here.

## Goals / Non-Goals

**Goals:**
- A readable, responsive chat with no work done while nothing streams (idle CPU ~0%).
- All chat logic testable through `update()` and pure functions with a fake `ChatProtocol`.

**Non-Goals:**
- Tool calls (change 17, M4), attachments (change 9), saving/exporting (change 10), model/parameter picker (change 11), system prompts (change 12), edit/regenerate (change 13).
- Text selection inside rendered markdown.
- Persisting unsent composer drafts.

## Decisions

### View model
The open session keeps `Vec<MessageView>`; each assistant `MessageView` owns its `markdown::Content` (not `Clone`, so it lives in the view model only) plus the raw text. User text is rendered as plain wrapped text, not markdown, so it looks exactly as typed. Thinking text is plain text in a collapsed section ("Thinking…" while streaming, "Thought for N s" after); expand state is per message, in memory only.

### Sending
`chat::build_request(session, endpoint, messages)` (pure) turns history into a `ChatRequest`: user and assistant text in order; assistant messages that are `Failed` with no text are skipped; `Stopped` partial text is included (it is what the user saw); thinking parts are passed through unchanged; each protocol decides whether to send them (Anthropic sends signed thinking back to the same model, OpenAI-compatible drops it). The new user message is stored first, then an empty assistant message with status `Streaming` and the model name.

Endpoint resolution: the session's `endpoint_id`/`model`; a new session gets the default endpoint and its default model when created. If the session's endpoint was deleted, the default endpoint is used and written back to the session. No endpoint at all → composer disabled and an inline "No provider set up — Open Settings" prompt opening the endpoint settings (change 5).

### Streaming
Each in-flight reply runs as `Task::run` over `ChatProtocol::stream` with an abort handle, stored in `HashMap<SessionId, ActiveReply>`; one reply per session at a time, and switching sessions does not stop it (deltas for a session that is not open only update `ActiveReply` and the store). The stream adapter coalesces deltas so the UI gets at most one message per 50 ms (fewer redraws, same text). Each coalesced chunk goes to `Content::push_str`. The message is saved on `Done`/`Error`/Stop and every 3 s while streaming. On startup, any message still `Streaming` is set to `Stopped` (crash or quit mid-reply).

`ActiveReply` lives in change 3's `InFlight` registry (when change 3 is merged first; otherwise change 3 moves it there) and represents a whole turn, not one HTTP stream: change 17 adds tool steps (awaiting approval, running tool) under the same entry, so Stop, session switches and Dock mode need no changes there. Keep starting a stream as one function `start_step(session, history) -> Task` and handle `Done` as "step ended" (a turn may continue with another step) rather than "turn ended"; change 17 hooks in at that point.

Stop (button or Esc while the composer is focused) aborts the task: status `Stopped`, partial text kept. `Error` → status `Failed{error}`; the error line shows `ProviderError::user_message()` from change 5 as one short sentence plus the provider message in a smaller line. Retry deletes the failed assistant message and sends the same history again.

### Composer
`text_editor` with a `key_binding`: Enter without Shift → `Binding::Custom(Send)`; Shift-Enter → `Binding::Enter`; everything else → `Binding::from_key_press`. Send ignores whitespace-only text and is disabled while the session streams (the Send button becomes Stop). Grows up to 8 lines, then scrolls. Focused when a session is opened.

### Copy
Each message has a Copy button (raw markdown source for assistant, plain text for user) using `clipboard::write`. A custom `markdown::Viewer` overrides `code_block` to wrap the default rendering with a Copy button that copies `code` (without fences). Links go through `Viewer::on_link_click` → `Opener::open_url` (only `http`, `https` and `mailto`; others ignored).

### Auto-scroll
`on_scroll` records whether the viewport is within 24 px of the bottom (`following`). While `following`, each appended chunk also returns `operation::snap_to_end`. Scrolling up clears `following` and shows a "Jump to latest" button; reaching the bottom again sets it. Opening a session starts at the bottom. Alternative: `anchor_bottom()` — rejected, it keeps the distance to the bottom constant, so text moves under a user who scrolled up.

### Auto title
`chat::derive_title(text)` (pure): first non-empty line, inline markdown markers removed, whitespace collapsed, cut at 60 chars on a word boundary with "…". Applied when the first user message is sent and the title is still the default (sidebar renames are never overwritten).

### Token usage
`Usage` events are stored on the assistant message and shown in a small muted line: model · "1.2k in · 340 out". Hidden when the provider sent no usage.

## Risks / Trade-offs

- [Very long replies re-render the whole list each frame] → coalescing at 50 ms; `markdown::Content` only re-parses the tail; messages above the visible area are not lazily skipped yet (measure with the footprint check; add `lazy` only if needed).
- [Code highlight theme does not follow light/dark app theme] → accepted iced limitation; code blocks get a fixed dark container.
- [User expects to select text] → Copy buttons on messages and code blocks; full text available via export (change 10).
