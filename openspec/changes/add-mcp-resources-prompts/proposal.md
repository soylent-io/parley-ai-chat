# Proposal

## Why

Change 18 exposes only MCP tools. Many servers also offer resources (files, records, documents the user wants as context) and prompts (reusable, server-defined starting points, typically slash commands). Both are required for milestone M4, after the first release (`openspec/references/execution-plan.md`).

## What Changes

- Resources: a composer "Add context" picker listing resources and resource templates of the session's enabled servers; template arguments with completion; the chosen resource is read and attached to the next message: text as a text part with URI and media type, binary through change 9's classification and storage. Chips in the composer and in the history remember server and URI.
- `resource_link` and embedded resources in tool results (change 18) are shown on the tool card with Attach and Open.
- Prompts: `/` menu in the composer listing prompts of enabled servers (namespaced), an argument form with completion, and a review step; the result goes into the composer (single user message) or is inserted as messages (multi-message prompts).
- Lists refresh on list-changed notifications. Resource subscriptions (auto-update) are a non-goal.
- Resources and prompts follow per-session server enablement (change 18), no per-item toggles.
- No provider changes: resources and prompt results become ordinary text parts and attachments (MCP and provider facts in `openspec/references/architecture.md`).

## Capabilities

### New Capabilities
- `mcp-resources-prompts`: browsing and attaching MCP resources, resource links in tool results, and running MCP prompts from the composer.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-mcp`: `resources` (list, templates, read, completion, content mapping) and `prompts` (list, get, completion) modules; subscription filter extended with resource and prompt list changes.
- `parley-core`: optional `source` on text parts and attachments (`McpResource { server_id, uri, mime_type }`, `McpPrompt { server_id, name }`); store migration adds `attachments.source`.
- `parley-app`: `src/ui/chat/context_picker.rs`, `src/ui/chat/prompt_menu.rs`, prompt review sheet, resource chips on tool cards.
- Requires from change 9: an ingest entry point for in-memory bytes (see design.md).
- Dependency: `iri-string` (RFC 6570 template expansion).
