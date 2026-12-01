# Design

## Context

`McpServer`, the MCP stack row and the tool loop are in `openspec/references/architecture.md`. Change 17 defines `ToolRegistry`, `ToolDef`, `ToolOutput`, approvals and the loop; this change implements the registry. Keychain (`SecretStore`) comes from change 5, the `InFlight` registry and quit paths from change 3, attachments from change 4. Requirements are in `specs/mcp-servers/spec.md`.

Facts relied on (checked 2026-12): `rmcp` 3.12 implements MCP revisions up to 2026-07-28 (stateless, `server/discover`) and still speaks the `initialize` handshake of 2025-11-25 and earlier. Client API: `TokioChildProcess::builder(cmd).stderr(Stdio::piped()).spawn()` returns the child's stderr; `StreamableHttpClientTransportConfig::with_uri(..).custom_headers(..)`; `().serve(transport)` / a `ClientHandler` → `RunningService`; `list_all_tools()`, `call_tool(CallToolRequestParams)` with `PeerRequestOptions { timeout, reset_timeout_on_progress, max_total_timeout }`; `ClientHandler::on_tool_list_changed` (or a `Peer::listen` subscription on 2026-07-28 servers). MCP tool names SHOULD be 1–128 chars of `[A-Za-z0-9_.-]`; aggregating clients SHOULD prefix them per server.

## Goals / Non-Goals

**Goals:**
- Existing Claude Desktop configs work after one import.
- No server command runs that the user has not seen; no secret in `settings.toml` or logs.
- Servers cost nothing until used; a crashing server cannot take the app down.

**Non-Goals:**
- OAuth (change 19); resources and prompts (change 20); sampling and elicitation (change 21; until then the client declares neither and `input_required` results fail the call); roots (deprecated in MCP 2026-07-28); legacy HTTP+SSE transport; a server catalog or installer.

## Decisions

### Config
`McpServer { id, name, enabled, transport, start: OnFirstUse | AtLaunch, enabled_in_new_chats: bool, timeout_s (default 120), approved_command: Option<String /*hash*/>, tools: BTreeMap<String /*MCP name*/, ToolSetting { enabled, approval }> }` stored as `[[mcp_servers]]` in `settings.toml`. Transport: `Stdio { command, args, env: Vec<EnvVar { name, value: Plain(String) | Secret }>, cwd: Option<PathBuf> }` | `Http { url, headers: Vec<String /*names*/> }`. Secret env values and all header values are one JSON keychain item per server (account `mcp:<server-id>`, one item to avoid repeated macOS prompts). Removing a server deletes the item. New tools default to enabled with approval `Ask`; annotations (`readOnlyHint`, `destructiveHint`) are untrusted and only shown as badges.

### Command confirmation
`approved_command` is the SHA-256 of command, args, cwd and env names (not values). Starting a stdio server whose hash differs (new, imported or edited) shows an overlay with the full command line, cwd and env names: **Run** / Cancel. Run stores the hash; Cancel leaves the server stopped and makes its tool calls fail with "Server not approved". Test connection goes through the same check.

### Import
Accepts `{"mcpServers": {name: {...}}}` or the bare map, from a pasted text field or a file (`rfd`). Entries: `{command, args?, env?, cwd?}` → stdio; `{url, headers?}` or `type: "http"`/`"streamable-http"` → HTTP; `type: "sse"` → skipped ("legacy SSE transport not supported"). Env names matching `KEY|TOKEN|SECRET|PASSWORD|AUTH` (case-insensitive) are marked secret. A preview lists entries with checkboxes and problems; name clashes get a ` (2)` suffix. Pure `parse_import(&str) -> Vec<ImportEntry>`.

### Tool names
Wire name = `<server slug>__<tool>`: slug from the server name (lowercase, `[a-z0-9]` kept, others → `_`, ≤ 16 chars, unique among servers with `_2`…); tool part with chars outside `[a-zA-Z0-9_-]` replaced by `_`; if the total exceeds 64 chars or collides, the tool part is cut and suffixed `_<6 hex of SHA-256(original name)>`. Pure `wire_names(servers) -> BiMap<wire, (server id, MCP name)>`, stable for a fixed config. Stored `ToolUse` parts keep the wire name plus optional `mcp_server` and `mcp_tool` fields for display. Display name in cards: "<server name> · <tool title or name>".

### Lifecycle (`parley-mcp::manager`)
One task per running server owns its `RunningService`; the app talks to it via a channel. States: `Stopped`, `Starting`, `Running { tools }`, `Failed { error, stderr_tail }`.
- **Start:** `AtLaunch` servers start after the main window opens. `OnFirstUse` servers start at their first tool call, or when a turn starts in a session that has them enabled and no cached tool list exists. Connect timeout 60 s (covers `npx`/`uvx` downloads).
- **Tool list cache:** table `mcp_tool_cache(server_id PK, fetched_at, tools JSON)`; written after every successful `list_all_tools()` (on start and on list-changed). Requests use the cached list, so a stopped `OnFirstUse` server's tools are offered without starting it.
- **Crash:** unexpected exit or transport close → restart after 1, 2, 4, 8, 16 s (max 60 s); after 5 failures within 5 min → `Failed` with the last 20 stderr lines and a Restart button. Calls in flight get `is_error` "Server <name> stopped".
- **Stop:** disabling or removing a server stops it. Quit stops all (MCP stdio shutdown: close stdin, wait 2 s, then terminate the process tree). Closing the window in Dock mode stops nothing.
- **stderr:** read line by line, each line logged at `info` with target `mcp`, the server id and ≤ 500 chars, with this server's secret values replaced by `***`; the last 200 lines also kept in memory for the settings "Log" view. Documented: server output appears in the log.

### Process handling per platform

| | macOS | Windows | Linux |
|---|---|---|---|
| `PATH` | GUI apps get a minimal `PATH`; resolved once at startup from the login shell (`$SHELL -ilc 'printf %s "$PATH"'`, 3 s timeout), else defaults + `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, `~/.cargo/bin` | inherited | same login-shell lookup when started from a desktop launcher |
| Command lookup | `which` on the resolved `PATH` | `which` with `PATHEXT` (`npx` → `npx.cmd`; Rust std quotes `.cmd`/`.bat` args safely or refuses) | `which` |
| Console | — | `CREATE_NO_WINDOW` | — |
| Process tree | own process group, `SIGTERM` to the group | Job object with kill-on-close | own process group; `PR_SET_PDEATHSIG(SIGTERM)` |
| Quit path | Cmd-Q, menus and logout reach `update` via `applicationShouldTerminate:`; the stop runs as change 3's shutdown hook before the app replies | close/Alt-F4/Ctrl-Q run the shutdown hook; job closes with the app on a crash | close/Ctrl-Q run the shutdown hook; death signal covers crashes |

Children always get a closed stdin when the app dies, which ends well-behaved servers.

### HTTP servers
`StreamableHttpClientTransport` over a `reqwest` client built like change 5's (rustls, OS roots, user agent), `custom_headers` from the keychain, `max_json_response_size` 16 MiB, `reinit_on_expired_session(true)`. 401 → `Failed { "Authentication required" }` (change 19 offers sign-in). Static headers and OAuth are mutually exclusive per server.

### Registry (`McpToolRegistry: ToolRegistry`)
- `tools(session)`: enabled servers ∩ session overrides, enabled tools from the cache, as `ToolDef` with wire name, description, `inputSchema` (normalized: `type: object` and `properties: {}` added when missing) and approval.
- `call`: resolves the wire name, starts the server if needed (command confirmation first), `call_tool` with `timeout = timeout_s`, `reset_timeout_on_progress`, `max_total_timeout` 30 min. Dropping the future cancels the request (rmcp sends `notifications/cancelled`).
- `set_approval`: updates `tools[name].approval` and saves settings.
- Per-session overrides: `sessions.tools` JSON `{servers: {id: bool}, tools: {"<id>/<tool>": bool}}`, `NULL` = none. Effective = override if present, else server `enabled_in_new_chats` and tool `enabled`. Overrides (not copied defaults) so a server added later is usable in existing chats. The app passes a session's overrides to the registry when a turn starts.

### Result content (`parley-mcp::content`, pure)
- `text` → text; `image` → `ToolContent::Image` (PNG, JPEG, GIF, WebP ≤ 5 MB each, ≤ 5 per result; the app stores them through change 4's attachment store; others → "[image omitted: <reason>]"); `audio` → "[audio omitted]"; `resource_link` → "Resource: <name> <uri>"; embedded text resource → its text with the URI; blob resource → "[binary resource <uri> omitted]"; `structuredContent` → JSON text when `content` is empty.
- Total text capped at 100 KB per result: cut on a char boundary with "\n[Truncated: N more characters]". `isError: true` or a JSON-RPC error → `is_error` with the text or error message.

### UI
- **Settings → MCP Servers:** list (name, transport, status dot, tool count, enabled toggle); Add (Stdio: name, command line parsed with `shell-words`, cwd picker, env table with secret toggle; HTTP: name, URL, headers table); Edit; Remove with confirmation; Import; per server: Test connection (start/connect, list tools, show server name/version and tool count, stop again if it was stopped), Restart, Log, start policy, timeout, "Enabled in new chats", tool list (enable toggle, Ask / Always allow, annotation badges, "Allow all" bulk action).
- **Chat header "Tools" menu** (next to change 11's picker): servers with toggles and status, expandable to tools; shows the effective tool count; changes are saved to `sessions.tools` and apply from the next step. Hidden when no server is configured.

## Risks / Trade-offs

- [Two protocol generations (stateful 2025-11-25, stateless 2026-07-28)] → `rmcp` negotiates; integration tests run an in-repo `rmcp` test server over both; the version is pinned and upgrades are dedicated changes.
- [Hundreds of tools inflate every request] → per-tool and per-session toggles; the Tools menu shows the count and warns above 64 enabled tools.
- [`rmcp`'s `reqwest` differs from ours] → keep `reqwest` versions aligned; `cargo tree -d` check in task 1.1.
- [Server output in the log may contain user data] → only stderr, truncated, secrets redacted, documented; the log stays local.
- [Login-shell `PATH` lookup is slow or prints noise] → 3 s timeout, once per run, fallback list.

## Migration Plan

One store migration: add `sessions.tools` (nullable JSON) and create `mcp_tool_cache`. Tested from every earlier schema version with the change 4 harness.
