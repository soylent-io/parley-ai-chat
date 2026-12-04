# Proposal

## Why

Change 17 gives every provider a tool loop but no tools. MCP is the standard way to add tools: users already have local (stdio) and remote (HTTP) servers configured for Claude Desktop and other clients and expect to use them in Parley with any model (milestone M4, after the first release, `openspec/references/execution-plan.md`).

## What Changes

- New crate `parley-mcp` on `rmcp` (MCP row in `openspec/references/architecture.md`): stdio servers (command, args, env, cwd) and streamable HTTP servers (URL, static headers).
- `McpServer` config in `settings.toml`; secret env values and all header values in the keychain.
- Settings → MCP Servers: add, edit, remove, enable, test connection, tool list with per-tool enable and approval policy (Ask / Always allow); import from Claude Desktop-style `mcpServers` JSON (paste or file).
- Before a stdio command runs for the first time (or after it changed), the full command is shown for confirmation.
- Lifecycle: start on first use or at app start (per server), restart after a crash with backoff, stop on quit; servers keep running while the window is closed in Dock mode. stderr goes to the log.
- Tool list cached in the store, refreshed on start and on tool-list-changed notifications.
- Tool names namespaced per server and made valid for every provider (`^[a-zA-Z0-9_-]{1,64}$`).
- Per-session server and tool enablement (chat header "Tools" menu), defaults from settings.
- `McpToolRegistry` implements change 17's `ToolRegistry`: timeouts, cancellation, result size limits, images from results as attachments.

## Capabilities

### New Capabilities
- `mcp-servers`: configuring MCP servers, running them, exposing their tools to chats, and per-session and per-tool enablement and approval.

### Modified Capabilities
<!-- none -->

## Impact

- New crate `crates/parley-mcp` (`config`, `import`, `names`, `manager`, `registry`, `content`); `parley-core` gets `McpServer` and settings fields; store migration adds `sessions.tools` (JSON) and table `mcp_tool_cache`.
- `parley-platform`: `SecretStore` (change 5) reused; login-shell `PATH` lookup.
- `parley-app`: `src/ui/settings/mcp.rs`, `src/ui/chat/tools_menu.rs`, command confirmation overlay.
- Dependencies: `rmcp` (`default-features = false`, `client`, `transport-child-process`, `transport-streamable-http-client-reqwest`, `reqwest`), `which`, `shell-words` (the command-line field).
- Change 19 adds OAuth for HTTP servers on top.
