# Design

## Context

Server config, lifecycle, wire names, per-session overrides and result content mapping come from change 18; attachments (classification, limits, downscale, storage, chips, thumbnails, protocol mapping) from change 9; the composer and request building from change 8; the tool card from change 17. Architecture in `openspec/references/architecture.md`. Requirements are in `specs/mcp-resources-prompts/spec.md`.

Facts relied on (MCP 2026-07-28 and `rmcp` 3.12, checked 2026-12):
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
- Resource subscriptions and auto-updating attached context (a chip is a snapshot; re-attach to refresh). Subscriptions need a long-lived `subscriptions/listen` stream per resource and a policy for changed history; not worth it for M2.
- Letting the model pick resources itself (no "read resource" pseudo-tool), audio content, per-resource or per-prompt toggles.

## Decisions

### Enablement
Resources and prompts follow the session's server enablement only (change 18 overrides). Per-tool toggles exist because tools cost context on every request; resources and prompts cost nothing until the user picks one.

### Source tracking (store)
- Text parts get an optional `source`: `McpResource { server_id, uri, mime_type }` or `McpPrompt { server_id, name }` (JSON, no migration).
- Attachments get a nullable `source` column (same JSON) via one store migration, tested from every earlier version. Attachments stay per use (change 4), so the source is per message.
- Chips in history show the server name and URI; a server removed later shows its id and "(removed)".

### Context picker (resources)
- Composer button "Add context" (next to change 9's +), disabled when the session has no enabled server with resources. Opens a sheet: server list (status from change 18) → resources (title or name, URI, media type, size) with a filter field, then a "Templates" section. Opening a stopped server starts it (change 18's command confirmation applies).
- Lists are fetched when the sheet opens and kept in memory per running server; cleared on list-changed and server stop. `list_all_*` with a 10-page cap; more → "Showing first N".
- Template: a form with one field per template variable (`iri-string` `variables()`); while typing, `complete_resource_argument` (only when the server declares `completions`) debounced 250 ms, with earlier fields as `context.arguments`; suggestions in a drop-down. Expansion with `iri-string`; an invalid template is shown as an error and not offered.
- Choosing a resource or a filled template reads it immediately; the contents become composer chips (a read may return several contents, one chip each).

### Content mapping (`parley-mcp::resources`, pure)
- Text contents → a pending text context: `<resource uri="…" mime="…">…</resource>` wrapping, the same convention as change 9's `<file name="…">`, placed before the typed text with the attachments. Limit 1 MB (change 9's text limit); larger → rejected with the size.
- Blob contents → base64-decoded bytes → change 9's ingest (classification, limits, image downscale, content-addressed write) with file name = last URI path segment (or resource name) and the given media type. Unsupported kinds are rejected with change 9's message.
- Per-message count and size limits are shared with file attachments, and change 9's capability check applies at send.

### Requirement on change 9
Change 9 currently ingests files (picker, drop, paste). This change needs one entry point for in-memory bytes: `attachment::ingest_bytes(bytes, file_name, media_type) -> Result<PendingAttachment, AttachError>` that runs classification, limits, downscale and the content-addressed write, and chips that can carry a `source`. If change 9 is already merged, this change adds that function as a thin wrapper.

### Resources in tool results
Change 18 maps `resource_link` and embedded resources to text for the model. This change extends that mapping to also keep them for display: `ToolResult` parts get an optional `resources: [{ server_id, uri, name, mime_type, embedded: bool }]` (embedded contents are kept in the existing result content/attachments). The tool card lists them as chips with **Attach** (link: `resources/read` on the same server, then as above; embedded: from the stored content without a read) and **Open** (`http`/`https` URIs via `Opener`; other URIs: read and show a text preview overlay, images via change 9's preview).

### Prompt menu
- Typing `/` as the first character of an empty composer opens the menu; it filters by `<server slug>:<prompt name>` and title as the user types. Rows: title (or name), server, description. Esc closes it and keeps the text. Slugs are change 18's server slugs.
- Prompts are listed for running enabled servers; each stopped enabled server shows one row "Start <server> to load prompts".
- A prompt with arguments opens a form: required fields marked, optional fields may stay empty (omitted), completion via `complete_prompt_argument` as for templates. Run is enabled when all required fields are filled.

### Prompt result: review, then composer or messages
After `prompts/get`, a review sheet shows the messages (role, text, chips for images and resources). The user chooses:
- **Single user message** (most prompts): **Insert** puts its text into the composer and its images/resources as chips; the user edits and sends normally.
- **Several messages or assistant messages:** **Insert messages** stores them as messages in the session in the given order (text parts with `source: McpPrompt`, assistant messages without model), then, when the last one is a user message, starts a reply; when it is an assistant message, the composer is focused and nothing is sent (a trailing assistant message would be a prefill, which some models reject).

Not sent immediately because prompt content is written by a third-party server and becomes the user's own words: reviewing it is the main defense against prompt injection, and most prompts are meant to be completed by the user. Content mapping is the same as for resources; audio becomes "[audio omitted]".

### Providers and genai
Nothing new reaches `parley-providers`: resource text is a text part, blobs are attachments (change 9 mapping through genai), prompt messages are user/assistant text. Not expressible through genai today and therefore not used: Anthropic `document` blocks for plain text with `title`/`context` and citations; the URI and media type travel only in the wrapper text.

## Risks / Trade-offs

- [Large resource lists] → filter field, 10-page cap, in-memory only.
- [Prompt injection through resource or prompt content] → content is shown before sending (chips open a preview, prompts have a review step); nothing is attached or sent automatically.
- [Stale context] → chips are snapshots by design; the chip shows when it was read.
- [Servers without `completions`] → plain text fields.

## Migration Plan

One store migration: add nullable `attachments.source`. Tested from every earlier schema version with the change 4 harness.
