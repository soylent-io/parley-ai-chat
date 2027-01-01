# Tasks

## 1. Store and core

- [x] 1.1 Add optional `source` (`McpResource`, `McpPrompt`) to text parts and the `attachments.source` migration; verify serde round-trip tests and migration tests from every earlier version
- [x] 1.2 Add (or reuse from change 9) `attachment::ingest_bytes(bytes, file_name, media_type)` with chips carrying a `source`; verify unit tests for an image, a PDF, a text blob and a rejected kind

## 2. MCP resources and prompts

- [x] 2.1 Add resource, template and prompt listing (10-page cap, in-memory per running server, cleared on stop) and list-changed refresh (handler callbacks and `SubscriptionFilter`); verify integration tests against change 18's test server extended with resources, templates and prompts, incl. a list change
- [x] 2.2 Add template variable extraction and expansion (`iri-string`) and completion calls (only with `completions`, context from earlier fields); verify unit tests for level 1–3 templates and an invalid template, and an integration test for completion
- [x] 2.3 Add pure content mapping for resources and prompt messages (text and blobs to `ingest_item`, whose text the request builder wraps with URI and media type, 1 MB limit, multiple contents, audio placeholder, `#[non_exhaustive]` fallthrough); verify table-driven tests
- [x] 2.4 Extend change 18's tool result mapping to keep `resource_link` and embedded resources for display (`ToolResult.resources`); verify unit tests
- [x] 2.5 Fail `input_required` results of `resources/read` and `prompts/get` with the "needs input" message until change 21; verify a test with the test server

## 3. UI

- [x] 3.1 Add the "Add context" picker (servers, resources with filter, templates form with debounced completion, start of stopped servers via command confirmation, chips with server and URI and preview); verify `update()` tests per scenario in `specs/mcp-resources-prompts/spec.md` and `iced_test` views for list and template form
- [x] 3.2 Show resource chips in history with source and "(removed)" for deleted servers; verify `iced_test` tests
- [x] 3.3 Add Attach and Open for resources on tool cards (read for links, stored content for embedded, `Opener` for http/https, preview otherwise); verify `update()` tests with a fake `Opener`
- [x] 3.4 Add the `/` prompt menu (first character of empty composer, filter, stopped-server rows, Esc) and the argument form with completion; verify `update()` and `iced_test` tests
- [x] 3.5 Add the prompt review sheet with Insert (composer + chips) and Insert messages (stored with `source`, reply only when the last is a user message); verify `update()` tests with a fake protocol for all three result shapes
- [ ] 3.6 Document resources, templates, prompts and the snapshot rule in `docs/mcp.md`; verify against the running app with the test server (written; the views were checked as rendered images in tests, the check in the running app is open)
