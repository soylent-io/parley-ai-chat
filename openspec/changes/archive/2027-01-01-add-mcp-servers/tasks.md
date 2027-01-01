# Tasks

## 1. Config, import and names

- [x] 1.1 Create `parley-mcp` with `rmcp` (`default-features = false`, `client`, `transport-async-rw`, `transport-streamable-http-client-reqwest`, `reqwest`); add `McpServer`, `ToolSetting` and `[[mcp_servers]]` to `parley-core` settings; verify serde round-trip tests, a test that `settings.toml` never contains secret values, and `cargo tree -d` showing one `reqwest` major
- [x] 1.2 Store secret env values and header values as one keychain item per server via `SecretStore` (change 5); delete on remove; verify fake-store tests for save, edit, remove
- [x] 1.3 Add pure `parse_import` (wrapped and bare maps, stdio/HTTP/`sse`, secret-name heuristic, name clashes); verify table-driven tests with a real Claude Desktop config sample and malformed JSON
- [x] 1.4 Add pure `wire_names` (slug, sanitizing, 64-char cut with hash suffix, collisions, stability) and unique display names with the server's name; verify table-driven tests incl. `files.read`, a 120-char name, two servers with the same tool, a server named `1password`, and that no name is a Gemini built-in or starts with a digit or `-`
- [x] 1.5 Add the server identity hash; verify unit tests that command, args, cwd, env-name, `PATH`, URL and header-name changes change it and other values do not, and that approvals end with it

## 2. Lifecycle

- [ ] 2.1 Implement stdio start (resolved `PATH`, `which` lookup with `PATHEXT`, cwd, env, piped stderr, process group / job object, `CREATE_NO_WINDOW`); "command not found" names the searched `PATH`; verify integration tests against an in-repo `rmcp` test server binary (`tests/bin/echo_server.rs`; `rmcp` server features as dev-dependency only) on all three CI runners. Done on Linux and macOS; open: run the tests on Windows (only compiled there)
- [x] 2.2 Implement login-shell `PATH` resolution (macOS, Linux launcher) with 3 s timeout and fallback list as a pure parser plus a `Shell` trait; verify unit tests with a fake shell (normal, noisy output, timeout)
- [x] 2.3 Implement HTTP connect (`reqwest` client like change 5's, headers from the keychain, size limit, session re-init, 401 → "Authentication required"); verify tests against the test server over streamable HTTP and a wiremock 401
- [x] 2.4 Implement the manager state machine (start policies, connect timeout 60 s, crash restart backoff, failed after 5 restarts in 5 min, Restart, stop on disable/remove, in-flight calls failing on exit); verify paused-time unit tests with a fake transport and an integration test killing the test server
- [ ] 2.5 Stop all servers on quit (graceful, 2 s, then tree kill) as a shutdown hook registered with change 3's `ShutdownHooks`; keep servers on window close; verify an `update()` test that window close leaves them running, an integration test that stop leaves no child (incl. a grandchild spawned by the server); manually verify Cmd-Q on macOS and Alt-F4 on Windows leave no process (PR checklist). Open: both manual checks
- [x] 2.6 Capture stderr (line log with server id, 500-char cut, secret redaction, 200-line ring buffer); verify a test with a server printing a secret env value
- [x] 2.7 Tool list cache (store migration `mcp_tool_cache` + `sessions.tools`, refresh on start and on list-changed via `ClientHandler`/subscription); verify migration tests from every earlier version and an integration test where the test server changes its tools

## 3. Registry

- [x] 3.1 Implement `Mcp::tools` (enabled servers and tools, session overrides, schema normalization, wire names) `prepare` and `set_approval`; verify unit tests for override precedence, a server added later, schema normalization and an approval that ends when the server changes
- [x] 3.2 Implement `call` (start on demand with command confirmation, timeout with progress reset and 30 min cap, cancellation on drop, JSON-RPC and `isError` errors); verify integration tests with the test server for success, error, timeout, cancel (server sees `notifications/cancelled`) and an unapproved command
- [x] 3.3 Implement pure content mapping (text, images with limits, audio, resource link, embedded resources, structured content, 100 KB truncation); verify table-driven tests; store images as attachments of the tool message in the app; verify an `update()` test
- [x] 3.4 Replace change 17's empty registry with `Mcp` in `parley-app`; verify an `update()` test of a full turn with a fake protocol and the test server
- [x] 3.5 Unknown outcomes and calls that always end (tool loop, request builder, card, panic in a call, origin of a tool); verify unit tests and update `docs/tools.md`

## 4. UI

- [x] 4.1 Add Settings → MCP Servers (list with status, add/edit forms for both transports with `shell-words` command line and env/header tables, remove with confirmation, enable, start policy, timeout, "Enabled in new chats", Test connection, Restart, Log, tool list with toggles, approval and badges, Allow all); verify `update()` tests per scenario in `specs/mcp-servers/spec.md` and `iced_test` views for empty, running and failed servers
- [x] 4.2 Add Import (paste field, file picker via the `FileDialog` fake, preview with checkboxes and skipped entries); verify `update()` tests
- [x] 4.3 Add the command confirmation overlay (`stack` + `opaque`) in the main and the Settings window; verify `update()` tests for Run, Cancel, a click right after it appeared, and Stop and an `iced_test` view showing command, cwd and env names, with the values that are not secret
- [x] 4.4 Add the Tools panel opened from the chat's ⋮ menu (servers, tools, status, count, warning above 64, saved to `sessions.tools`); verify `update()` tests for toggles, that a running turn keeps its tools until the next step, and that MCP events do not block the approval buttons
- [ ] 4.5 Document setup, import, approvals, platform `PATH` notes and logs in `docs/mcp.md`; verify with the filesystem reference server on macOS (manual, PR checklist). Open: that check
- [x] 4.6 Measure RSS and idle CPU with two stdio servers running (`PARLEY_BACKGROUND=1`); verify idle CPU ~0% and record the numbers in `docs/footprint.md`
