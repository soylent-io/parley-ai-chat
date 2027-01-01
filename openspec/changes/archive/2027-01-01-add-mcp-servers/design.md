# Design

## Context

`McpServer`, the MCP stack row and the tool loop are in `openspec/references/architecture.md`. Change 17 defines `ToolRegistry`, `ToolDef`, `ToolOutput`, approvals and the loop; this change implements the registry. Keychain (`SecretStore`) comes from change 5, the `InFlight` registry and quit paths from change 3, attachments from change 4. Requirements are in `specs/mcp-servers/spec.md`.

Facts relied on (checked with `rmcp` 3.17.1): `rmcp` implements MCP revisions up to 2026-07-28 (stateless, `server/discover`) and still speaks the `initialize` handshake of 2025-11-25 and earlier. Client API: any `(AsyncRead, AsyncWrite)` pair is a transport; `ClientLifecycleMode::Auto` probes `server/discover` and falls back to `initialize`; `StreamableHttpClientTransportConfig::with_uri(..).custom_headers(..)`; `().serve(transport)` / a `ClientHandler` → `RunningService`; `list_all_tools()`, `send_request_with_option(CallToolRequest)` with `PeerRequestOptions { timeout, reset_timeout_on_progress, max_total_timeout }` (only `call_tool`, which takes no options, cancels the request when it is dropped); `ClientHandler::on_tool_list_changed` (or a `Peer::listen` subscription on 2026-07-28 servers). MCP tool names SHOULD be 1–128 chars of `[A-Za-z0-9_.-]`; aggregating clients SHOULD prefix them per server.

## Goals / Non-Goals

**Goals:**
- Existing Claude Desktop configs work after one import.
- No server command runs that the user has not seen; no secret in `settings.toml` or logs.
- Servers cost nothing until used; a crashing server cannot take the app down.

**Non-Goals:**
- OAuth (change 19); resources and prompts (change 20); sampling and elicitation (change 21; until then the client declares neither and `input_required` results fail the call); roots (deprecated in MCP 2026-07-28); legacy HTTP+SSE transport; a server catalog or installer.

## Decisions

### Config
`McpServer { id, name, enabled, transport, start: OnFirstUse | AtLaunch, enabled_in_new_chats: bool, timeout_s (default 120), approved_command: Option<hash>, tools: BTreeMap<MCP name, ToolSetting { enabled, always_allowed: Option<hash> }> }` in `parley-core::mcp`, stored as `[[mcp_servers]]` in `settings.toml`. Transport: `Stdio { command, args, env: Vec<EnvVar { name, value: Option<String> }>, cwd }` (`None`: secret) | `Http { url, headers: Vec<name> }`. Secret env values and all header values are one JSON keychain item per server (account `mcp:<server-id>`, one item to avoid repeated macOS prompts). Removing a server deletes the item. Entries of the file that cannot be read are kept, as for endpoints. New tools default to enabled and asking; annotations (`readOnlyHint`, `destructiveHint`) are untrusted and only shown as badges.

The app owns `Settings` and is their only writer: it hands the servers to the registry (`Mcp::configure`) after every change, and the registry reports the user's "Always allow" back as an event.

### Identity of a server
`identity` is the SHA-256 of what decides which program answers: command, args, cwd, env names and the value of a plain `PATH` (the command is searched there), or URL and header names; no other values. Three things are tied to it:
- `approved_command`: the command the user confirmed.
- `always_allowed` of each tool: it holds only while it equals the server's identity. An edited server, or another one that takes the same name, asks again without anything having to be reset, also after `settings.toml` was edited by hand.
- the tool cache: a list of another identity is not offered.

`ToolDef` gets `origin` (server id and identity). The tool loop keeps the origin a card asked about; if the tool has another one when the user answers, the call is not run.

### Command confirmation
Starting a stdio server whose `approved_command` is not its identity waits for the user: a dialog with the full command line, cwd and variables (values only if they are not secret: some, such as `NODE_OPTIONS`, change what runs), **Run** / Cancel. Run stores the identity; Cancel leaves the server stopped and makes the waiting calls fail with "Server not approved". The registry lists who waits (`Mcp::pending`), the app shows the first one: in the Settings window when Test connection asked there, else in the main window. Waiting has no time limit, like an approval card; Stop ends it. Run is ignored within 500 ms after the dialog appeared or changed, like a click on a card.

### Import
Accepts `{"mcpServers": {name: {...}}}` or the bare map, from a pasted text field or a file (`rfd`). Entries: `{command, args?, env?, cwd?}` → stdio; `{url, headers?}` or `type: "http"`/`"streamable-http"` → HTTP; `type: "sse"` → skipped ("legacy SSE transport not supported"). Env names matching `KEY|TOKEN|SECRET|PASSWORD|AUTH` (case-insensitive) are marked secret. A preview lists entries with checkboxes and problems; nothing but the choice can be changed there (edit the server afterwards); name clashes get a ` (2)` suffix. Pure `parse_import(&str) -> Vec<ImportEntry>`.

### Tool names
Wire name = `<server slug>__<tool>`: slug from the server name (lowercase, `[a-z0-9]` kept, runs of others → one `_`, no `_` at the end, `_` in front of a digit, `server` if nothing is left, ≤ 16 chars, unique among servers with `_2`…). A slug never contains `__`, so names of two servers cannot collide, and no name is a Gemini built-in (`googleSearch`, `codeExecution`, `urlContext`, …). Tool part: chars outside `[a-zA-Z0-9_-]` → `_`; if the total exceeds 64 chars or another tool of the server has this name, it is cut and suffixed `_<6 hex of SHA-256(original name)>`. Pure and stable for a fixed config.

Display name: "<server name> · <tool name>", with control and bidirectional characters removed. The tool's title is not used: the server chooses it and two tools may share one. Names that are still equal get their wire name appended, so a card always tells which tool runs.

### Lifecycle (`parley-mcp::manager`)
One task per running server owns its connection. States: `Stopped`, `Starting`, `Running`, `Failed { error }`, with the last stderr lines kept beside them.
- **Start:** `AtLaunch` servers start once the settings are loaded and only if their command is approved. `OnFirstUse` servers start at their first tool call, or before the first request of a turn when the chat uses them and no tool list is cached (`ToolRegistry::prepare`, at most 60 s; a server that failed or was refused is skipped, and nothing starts for a model that is known not to use tools). Connect timeout 60 s (covers `npx`/`uvx` downloads).
- **Tool list cache:** table `mcp_tool_cache(server_id PK, fetched_at, tools JSON)`; written after every successful list (on start and on list-changed; servers of 2026-07-28 are asked to tell only if they offer it). Requests use the cached list, so a stopped `OnFirstUse` server's tools are offered without starting it.
- **Crash:** unexpected exit or failed start → restart after 1, 2, 4, 8, 16 s; one more failure within 5 min → `Failed` with the last 5 stderr lines, all 200 in the log, and a Restart button. What a retry cannot fix (command not found, authentication required) fails at once. A call to a server that failed more than 30 s ago tries again. Calls in flight get `is_error` "<name> stopped before it answered. The tool may have run."
- **Stop:** disabling, editing or removing a server stops it. Quit stops all: close stdin, wait 2 s, then terminate the process tree, 1 s later kill it; this fits `QUIT_TIMEOUT` (5 s), which `rmcp`'s own shutdown (3 s + 3 s) does not. Closing the window in Dock mode stops nothing.
- **stderr:** read line by line, each line logged at `info` with target `mcp`, the server id and ≤ 500 chars, with this server's secret values replaced by `***`; the last 200 lines also kept in memory for the settings "Log" view. The Log view hears of new lines at most every 200 ms. Documented: server output appears in the log.

### Process handling per platform

| | macOS | Windows | Linux |
|---|---|---|---|
| `PATH` | GUI apps get a minimal `PATH`; resolved once at startup from the login shell (`$SHELL -ilc 'printf %s "$PATH"'`, 3 s timeout), else defaults + `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, `~/.cargo/bin` | inherited | same login-shell lookup when started from a desktop launcher |
| Command lookup | `which` on the server's own `PATH` variable if it is not secret, then the resolved `PATH` | `which` with `PATHEXT` (`npx` → `npx.cmd`; Rust std quotes `.cmd`/`.bat` args safely or refuses) | `which` |
| Console | — | `CREATE_NO_WINDOW` | — |
| Process tree | own process group, `SIGTERM` to the group | Job object with kill-on-close | own process group |
| Quit path | Cmd-Q, menus and logout reach `update` via `applicationShouldTerminate:`; the stop runs as change 3's shutdown hook before the app replies | close/Alt-F4/Ctrl-Q run the shutdown hook; job closes with the app on a crash | close/Ctrl-Q run the shutdown hook |

Children always get a closed stdin when the app dies, which ends well-behaved servers. `PR_SET_PDEATHSIG` is not used: it fires when the *thread* that started the child ends, and tokio's threads come and go.

### HTTP servers
`StreamableHttpClientTransport` over a `reqwest` client built like change 5's (rustls, OS roots, user agent) that follows redirects only within the same origin, so header values never reach another host, and uses no proxy for this computer and the local network; `custom_headers` from the keychain, `max_json_response_size` 16 MiB, `reinit_on_expired_session(true)`. 401, with or without `WWW-Authenticate`, → `Failed { "Authentication required" }` (change 19 offers sign-in). Static headers and OAuth are mutually exclusive per server.

### Registry (`Mcp: ToolRegistry`)
- `tools(overrides)`: enabled servers ∩ session overrides, enabled tools from the cache, as `ToolDef` with wire name, description, `inputSchema` (normalized: `type: object` and `properties: {}` added when missing), approval and origin. It is read while drawing, so the result is kept until something changes.
- `prepare(overrides)`: see Lifecycle; new in the trait, does nothing by default.
- `call` and `set_approval` take the wire name and the origin, so neither reaches another server that got the name. `call` starts the server if needed (at most 2 min without the confirmation), `tools/call` with `timeout = timeout_s`, `reset_timeout_on_progress`, `max_total_timeout` 30 min. Dropping the future sends `notifications/cancelled`.
- `set_approval`: at once in the registry, and reported to the app, which saves the settings.
- Per-session overrides: `ToolOverrides { servers: {id: bool}, tools: {"<id>/<tool>": bool} }` in `SessionSettings`, stored in `sessions.tools` (JSON, `NULL` = none). Effective = override if present, else server `enabled_in_new_chats` and tool `enabled`. Overrides (not copied defaults) so a server added later is usable in existing chats. The chat passes them with each call, so the registry keeps nothing per session.

### A call always ends
- Each phase has a limit: start 2 min, call ≤ 30 min. Only the user's own decisions wait longer, and Stop ends those.
- The app catches a panic in `call` and reports an error result, so that no card stays on "Running…".

### Unknown outcomes
Tools can change things, so the model must not be told that a call did not run when it may have:

| Case | Result for the model |
|---|---|
| No result stored (crash, or saving failed) | "The outcome of this tool call is unknown: its result was lost. It may have run." |
| Stop while it ran | "Stopped by the user while the tool was running. It may have taken effect." |
| Timeout, server gone, connection lost, panic | the reason, then "The tool may have run." |
| Denied, unknown tool, invalid arguments, limit, stopped before it ran, server not started | as before: it did not run |

The store cannot tell a call that waited for the user from one that ran, so a missing result is always unknown. Its card says "Outcome unknown" instead of "Not run".

### Result content (`parley-mcp::content`, pure)
- `text` → text; `image` → `ToolContent::Image` (PNG, JPEG, GIF, WebP ≤ 5 MB each, ≤ 5 per result; the app stores them through change 4's attachment store; others → "[image omitted: <reason>]"); `audio` → "[audio omitted]"; `resource_link` → "Resource: <name> <uri>"; embedded text resource → its text with the URI; blob resource → "[binary resource <uri> omitted]"; `structuredContent` → JSON text when `content` is empty.
- Total text capped at 100 KB per result: cut on a char boundary with "\n[Truncated: N more characters]". `isError: true` or a JSON-RPC error → `is_error` with the text or error message.

### UI
- **Settings → MCP Servers** (the Settings window): list (name, transport, status dot, tool count, enabled toggle); Add (Stdio: name, command line parsed with `shell-words`, cwd, env table with secret toggle; HTTP: name, URL, headers table; both: start policy, timeout, "Enabled in chats"); Edit; Remove with confirmation; Import; per server: Test connection (start/connect, list tools, show server name/version and tool count, stop again if it was stopped), Restart, Log, tool list (enable toggle, Ask / Always allow, annotation badges, "Allow all" bulk action).
- **Chat:** the ⋮ menu gets "Tools" ("Hide tools" while it is open) next to "Parameters", if a server is configured. It opens a panel where the parameters open, above the messages; one panel at a time. The panel has the servers with toggles and status, expandable to tools, and the effective tool count. No button in the message bar: most of the time the tools are as configured, and the bar is narrow in a small window. Changes are saved to `sessions.tools` and apply from the next step.
- **Click guard:** status changes of servers redraw nothing above the messages unless the panel is open. MCP messages count as moving the cards, except for server output and status while the panel is closed, which may come at any rate and must not keep the buttons of a card blocked.

## Risks / Trade-offs

- [Two protocol generations (stateful 2025-11-25, stateless 2026-07-28)] → `rmcp` negotiates; integration tests run an in-repo `rmcp` test server over both; the version is pinned and upgrades are dedicated changes. Older servers that exit on an unknown first request are started again with `initialize`, and from then on at once, until Parley quits.
- [Hundreds of tools inflate every request] → per-tool and per-session toggles; the Tools panel shows the count and warns above 64 enabled tools.
- [`rmcp`'s `reqwest` differs from ours] → keep `reqwest` versions aligned; `cargo tree -d` check in task 1.1.
- [Server output in the log may contain user data] → only stderr, truncated, secrets redacted, documented; the log stays local.
- [Login-shell `PATH` lookup is slow or prints noise] → 3 s timeout, once per run, fallback list.

## Migration Plan

One store migration: add `sessions.tools` (nullable JSON) and create `mcp_tool_cache`. Tested from every earlier schema version with the change 4 harness.
