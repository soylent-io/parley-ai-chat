# Design

## Context

Server config, lifecycle, wire names, per-session overrides and result content mapping come from change 18; attachments (classification, limits, downscale, storage, chips, thumbnails, protocol mapping) from change 9; the composer and request building from change 8; the tool card from change 17. Architecture in `openspec/references/architecture.md`. Requirements are in `specs/mcp-resources-prompts/spec.md`.

Facts relied on (MCP 2026-07-28 and `rmcp` 3.12, checked 2026-12; the code uses 3.17.1):
- Resources, prompts and completion are core (not deprecated). Resources are application-driven (the host decides how context is chosen); prompts are user-controlled (typically slash commands).
- `rmcp` client: `list_all_resources()`, `list_all_resource_templates()`, `read_resource(ReadResourceRequestParams::new(uri))` → `ResourceContents::{TextResourceContents { uri, mime_type, text }, BlobResourceContents { uri, mime_type, blob /*base64*/ }}` (`#[non_exhaustive]`); `list_all_prompts()`, `get_prompt(GetPromptRequestParams::new(name).with_arguments(JsonObject))` → `messages: Vec<PromptMessage { role, content: ContentBlock }>` (text, image, audio, resource_link, embedded resource); `complete_prompt_argument` / `complete_resource_argument` (≤ 100 values, optional `total`, `has_more`). `Resource { uri, name, title, description, mime_type, size, … }`, `ResourceTemplate { uri_template, name, title, description, mime_type }`, `Prompt { name, title, description, arguments: [{ name, title, description, required }] }`.
- List changes: `ClientHandler::on_resource_list_changed` / `on_prompt_list_changed` (2025-11-25 servers) or a `Peer::listen` `SubscriptionFilter` with `resources_list_changed` / `prompts_list_changed` (2026-07-28). Resource subscriptions moved to `subscriptions/listen` `resourceSubscriptions` in 2026-07-28.
- `rmcp` has no URI template expansion; `iri-string`'s `template` module implements RFC 6570 and lists variables.
- `resources/read` and `prompts/get` may return `input_required` (MRTR) on 2026-07-28 servers; change 21 handles it, until then such requests fail with "This server needs input Parley cannot provide yet".

## Goals / Non-Goals

**Goals:**
- Any resource or prompt usable in two or three clicks; what is sent is exactly what the user saw.
- No new message part types and no provider changes.

**Non-Goals:**
- Resource subscriptions and auto-updating attached context (a chip is a snapshot; re-attach to refresh). Subscriptions need a long-lived `subscriptions/listen` stream per resource and a policy for changed history; not worth it now.
- Letting the model pick resources itself (no "read resource" pseudo-tool), audio content, per-resource or per-prompt toggles.

## Decisions

### Enablement
Resources and prompts follow the session's server enablement only (change 18 overrides). Per-tool toggles exist because tools cost context on every request; resources and prompts cost nothing until the user picks one.

### Source tracking (store)
- Text parts get an optional `source`: `McpResource { server_id, uri, mime_type }` or `McpPrompt { server_id, name }` (JSON, no migration). Messages of a prompt have the latter; editing such a message makes its text the user's own.
- Attachments get a nullable `source` column (same JSON) via one store migration, tested from every earlier version. Attachments stay per use (change 4), so the source is per message.
- Chips in history show the server name and URI; a server removed later shows its id and "(removed)".

### Context picker (resources)
- Composer button "Add context" (next to change 9's +), there once an MCP server is set up, disabled when the session has no enabled server that may have resources (known only while it runs). Opens a sheet: server list (status from change 18) → resources (title or name, URI, media type, size) with a filter field, then a "Templates" section. Opening a stopped server starts it (change 18's command confirmation applies), also within the 30 s after a failure in which tool calls fail at once.
- Lists are fetched when a server is chosen and kept with its connection, so they end with it; cleared on list-changed. A server that does not report changes is asked each time. `rmcp`'s own response cache is off: it would answer a repeated read with old contents, also when the server is gone. Own paging with a 10-page cap, because `list_all_*_with_max_pages` fails instead of returning what it has; more → "Showing first N".
- Template: a form with one field per template variable (`iri-string` `variables()`); while typing, `complete_resource_argument` (only when the server declares `completions`) debounced 250 ms, with earlier fields as `context.arguments`; suggestions in a drop-down. Expansion with `iri-string`; an invalid template is shown as an error and not offered.
- A server that runs is chosen at once; a stopped one only by the user's click.
- Choosing a resource or a filled template closes the sheet and reads it immediately; the contents become composer chips (a read may return several contents, one chip each).

### Content mapping (`parley-mcp::resources`, pure)
- Text contents → a text attachment with the `source`, so storage, chips, limits, history, editing and deletion are those of change 9. The request builder wraps it as `<resource uri="…" mime="…">…</resource>`, the same convention as change 9's `<file name="…">`, before the typed text. Limit 1 MB (change 9's text limit); larger → rejected with the size. (Planned as a text part; that would have been a second path beside attachments.)
- Blob contents → base64-decoded bytes → change 9's ingest (classification, limits, image downscale, content-addressed write) with file name = last URI path segment (or resource name) and the given media type. Unsupported kinds are rejected with change 9's message.
- Per-message count and size limits are shared with file attachments, and change 9's capability check applies at send.

### Requirement on change 9
Change 9 currently ingests files (picker, drop, paste). Change 9 has `ingest_bytes`. This change adds `ingest_item(store, Item)`, which also takes text that is known to be text and the `source`, and drops `PendingAttachment`: the source is now a field of `Attachment`.

### Resources in tool results
Change 18 maps `resource_link` and embedded resources to text for the model. This change extends that mapping to also keep them for display: `ToolResult` parts get an optional `resources: [{ server_id, uri, name, mime_type, embedded }]`. `embedded` is the place in the result's content that has the contents; without it they are read from the server. Embedded images are kept like images of the result, with the same limits. The tool card lists them as chips with **Attach** (link: `resources/read` on the same server, then as above; embedded: from the stored content without a read, so cut off where the result was) and **Open** (`http`/`https` URIs via `Opener`; other URIs: read and show a text preview overlay, images via change 9's preview).

### Prompt menu
- Typing `/` as the first character of an empty composer opens the menu; it filters by `<server slug>:<prompt name>` and title as the user types. Rows: title (or name), server, description. Esc closes it and keeps the text. Slugs are change 18's server slugs.
- Prompts are listed for running enabled servers; each stopped enabled server shows one row "Start <server> to load prompts". Enter picks the highlighted row; when nothing matches it sends the text as usual.
- A prompt with arguments opens a form: required fields marked, optional fields may stay empty (omitted), completion via `complete_prompt_argument` as for templates. Run is enabled when all required fields are filled.

### Prompt result: review, then composer or messages
After `prompts/get`, a review sheet shows the messages (role, text, chips for images and resources). The user chooses:
Messages with neither text nor files (e.g. a link that cannot be read) are left out, as providers refuse them; the sheet says what is missing. At most 100 messages and 250 KB of text, else the prompt is refused: the user has to read all of it.

- **Single user message** (most prompts): **Insert** puts its text into the composer and its images/resources as chips; the user edits and sends normally.
- **Several messages or assistant messages:** images and resources in assistant messages become text, since only user messages have attachments. **Insert messages** stores them as messages in the session in the given order (text parts with `source: McpPrompt`, assistant messages without model), then, when the last one is a user message, starts a reply (all in the transaction of `begin_turn`; if the model does not accept an image the sheet comes back); when it is an assistant message, the composer is focused and nothing is sent (a trailing assistant message would be a prefill, which some models reject).

Not sent immediately because prompt content is written by a third-party server and becomes the user's own words: reviewing it is the main defense against prompt injection, and most prompts are meant to be completed by the user. Content mapping is the same as for resources; audio becomes "[audio omitted]".

### Providers and genai
Nothing new reaches `parley-providers`: resource text is a text part, blobs are attachments (change 9 mapping through genai), prompt messages are user/assistant text. Not expressible through genai today and therefore not used: Anthropic `document` blocks for plain text with `title`/`context` and citations; the URI and media type travel only in the wrapper text.

## Risks / Trade-offs

- [Large resource lists] → filter field, 10-page cap, in-memory only.
- [Prompt injection through resource or prompt content] → content is shown before sending (chips open a preview, prompts have a review step); nothing is attached or sent automatically.
- [Many links in a result] → at most 100 resources per result are kept, 5 are shown while the card is closed.
- [Very long URIs and names] → what has more than 4 KB of them is left out; descriptions are cut at 1000 characters.
- [Updates restart Parley] → an open review, or a form with values, holds the restart like unsent text (`Chat::has_unsent`).
- [Exports] → the JSON export does not have the sources or `ToolResult.resources` yet; the text of a result names the URIs.
- [Stale context] → chips are snapshots by design; `docs/mcp.md` says so. The time of reading is not shown: it is that of the message, give or take.
- [Servers without `completions`] → plain text fields.

## Migration Plan

One store migration: add nullable `attachments.source`. Tested from every earlier schema version with the change 4 harness.
