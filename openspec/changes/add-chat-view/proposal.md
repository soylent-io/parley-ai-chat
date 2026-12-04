# Proposal

## Why

Sessions exist in the sidebar (change 7) and providers can stream replies (changes 5, 6), but there is nowhere to chat. Each session needs a simple text chat with markdown-rendered replies.

## What Changes

- Add the chat pane for the selected session: message list (user, assistant) and a multi-line composer (Enter sends, Shift-Enter inserts a newline).
- Render assistant text as markdown with highlighted code blocks; re-parse incrementally while streaming. Markdown colours (code highlighting, code blocks, inline code, links) follow the light/dark app theme. Thinking text is shown collapsed.
- Send with the session's endpoint and model; new sessions take the default endpoint and its default model from settings (per-session picker comes in change 11).
- Stream replies with Stop; failed replies show the error text and Retry.
- Copy a whole message or a single code block through buttons (iced text is not selectable, see `openspec/references/architecture.md`).
- Auto-scroll while streaming, paused when the user scrolls up, with a "Jump to latest" button.
- Title a new session from its first user message (rename stays in the sidebar).
- Show an inline "Open Settings" prompt when no endpoint is configured.
- Show token usage and model subtly under each assistant reply.
- Open links in the default browser.

## Capabilities

### New Capabilities
- `chat-view`: displaying a session's messages, composing and sending, streaming with stop and retry, copy actions, scrolling and auto title.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: `chat` module (history → `ChatRequest`, title derivation, delta coalescing state, error text mapping).
- `parley-app`: `src/ui/chat/{mod,messages,composer,markdown}.rs`; in-flight reply map keyed by session.
- `parley-platform`: `Opener` trait (`open_url`) with an `opener`-crate adapter.
- Store (change 4): message insert/update calls; startup fix-up of messages left `Streaming`.
- New dependency: `opener`. Uses iced `markdown` + `highlighter` features already in the stack.
