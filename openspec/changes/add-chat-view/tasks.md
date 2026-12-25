# Tasks

## 1. Core chat logic

- [x] 1.1 Add `parley-core::chat::build_request` (history order, skip empty `Failed`, include `Stopped` text, keep thinking parts with signatures for the protocol to send or drop); verify table-driven unit tests for each rule
- [x] 1.2 Add `chat::derive_title` (first non-empty line, strip inline markdown, collapse whitespace, 60 chars on word boundary + "…"); verify unit tests incl. the spec example, empty/whitespace input, a single long word and non-ASCII text
- [x] 1.3 Show `ProviderError::user_message()` (change 5) as the error sentence plus the provider message; verify a view test with a fake error
- [x] 1.4 Add endpoint resolution (session endpoint → default endpoint → none) as a pure function; verify unit tests for all three cases incl. a deleted endpoint
- [x] 1.5 Add a startup store fix-up setting `Streaming` messages to `Stopped`; verify an in-memory SQLite test

## 2. Streaming

- [x] 2.1 Add the delta coalescer (≤ 1 UI message per 50 ms, text order preserved, flush on `Done`/`Error`); verify unit tests with tokio paused time
- [x] 2.2 Add `ActiveReply` map keyed by session with abort handles, in the `InFlight` registry when change 3 is merged, with `start_step` and a step-ended handler that change 17 extends; wire Send → store user + empty assistant message → `Task::run` stream; verify `update()` tests with a fake `ChatProtocol` emitting text, thinking, usage and done
- [x] 2.3 Implement Stop (button, Esc) aborting the task and saving status `Stopped`; verify an `update()` test that the fake stream is dropped and partial text is kept
- [x] 2.4 Implement failure display and Retry (delete failed message, resend history); verify `update()` tests for error → `Failed` and Retry → new stream with identical request
- [x] 2.5 Save the streaming message every 3 s and on end; keep streams running across session switches; verify `update()` tests with paused time and a session switch mid-stream

## 3. Chat pane UI

- [x] 3.1 Build `src/ui/chat/messages.rs` (user plain text, assistant via `markdown::view_with`, collapsed thinking, usage line, status/error line, Copy and Retry buttons); verify `iced_test` tests for each element
- [x] 3.2 Add the custom `markdown::Viewer` with per-code-block Copy and link handling via `Opener::open_url` (http/https/mailto only); verify an `iced_test` test that Copy emits the raw code and a unit test of the scheme filter
- [x] 3.3 Add theme-following Markdown colours: pure `markdown_style(&Theme)` and `code_theme(&Theme)`, code block container colours per code theme, `image` hook without `container::dark`; verify unit tests that Light → `InspiredGitHub` and Dark → `Base16Ocean`, that inline code and link colours differ between Light and Dark and reach a WCAG contrast ratio ≥ 4.5 against their background, and an `iced_test` test rendering a reply with inline code, a quote, a table, a rule and a code block in both themes
- [x] 3.4 Add the `HighlightCache` (both themes, see design) (key: block index + code theme; incremental by complete lines while streaming); verify unit tests that a second view with unchanged code does no highlighting (counting fake), that appended lines highlight only the new lines, that changed earlier text rebuilds the entry, that switching Light → Dark → Light re-highlights once and then hits the cache, and that a `rust` block yields more than one span colour in each theme
- [ ] 3.5 Add `Opener` trait to `parley-platform` with an `opener` adapter and a recording fake; verify the fake in app tests and one manual link click per platform (PR checklist). Done: trait, adapter, fake and tests. Open: the manual clicks
- [x] 3.6 Build `src/ui/chat/composer.rs` (`text_editor`, Enter/Shift-Enter key binding, 8-line growth, Send/Stop swap, disabled without endpoint plus "Open Settings" prompt); verify `iced_test` tests for Enter, Shift-Enter, whitespace-only and no-endpoint states
- [ ] 3.7 Implement auto-scroll (`on_scroll` → `following`, `snap_to_end` while following, "Jump to latest"); verify `update()` tests for following, scrolled-up and jump; manual check on one platform. Done: code and tests. Open: the manual check
- [x] 3.8 Apply auto title on the first send unless renamed; verify `update()` tests for default and user-set titles

## 4. Docs and footprint

- [ ] 4.1 Document chatting, stop, retry and copy in `docs/chat.md`; verify each step against the running app. Done: the page, checked by the `iced_test` tests of the app. Open: a walk-through by hand
- [x] 4.2 Measure RSS and idle CPU (`PARLEY_BACKGROUND=1`) with a long chat open (≥ 200 messages, several code blocks) after a finished stream; verify idle CPU ~0% and record the numbers in the PR
