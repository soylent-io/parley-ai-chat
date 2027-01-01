# mcp-servers Specification

## Purpose

Lets the user connect local (stdio) and remote (HTTP) MCP servers and use their tools in any chat, with per-session and per-tool control.

## Requirements

### Requirement: Server configuration
The user SHALL add, edit, enable, disable and remove MCP servers in Settings. A stdio server SHALL have a command, arguments, environment variables and an optional working directory; an HTTP server SHALL have a URL and optional static headers. Secret environment values and all header values MUST be stored only in the OS keychain, never in `settings.toml` or logs.

#### Scenario: Add a stdio server
- **WHEN** the user adds a server with command line `npx -y @modelcontextprotocol/server-filesystem ~/Documents`
- **THEN** the server is saved with command `npx` and two arguments and appears in the list as stopped

#### Scenario: Secret header
- **WHEN** the user saves an HTTP server with header `Authorization: Bearer abc`
- **THEN** `settings.toml` contains the header name only and the value is in the keychain

#### Scenario: Remove a server
- **WHEN** the user removes a server and confirms
- **THEN** it is stopped, removed from settings and its keychain item is deleted

### Requirement: Import from mcpServers JSON
The user SHALL import servers from Claude Desktop-style JSON (`{"mcpServers": {...}}` or the bare map), pasted or from a file, after a preview where entries can be deselected. Unsupported entries SHALL be listed with the reason and skipped. Environment variables whose names look secret SHALL be stored as secrets.

#### Scenario: Import Claude Desktop config
- **WHEN** the user imports a config with one stdio server with env `GITHUB_TOKEN` and one HTTP server
- **THEN** both are added, `GITHUB_TOKEN` is stored in the keychain, and neither has run yet

#### Scenario: Legacy SSE entry
- **WHEN** an entry has `type: "sse"`
- **THEN** it is shown as skipped with "legacy SSE transport not supported"

### Requirement: Command confirmation
A stdio server's command MUST NOT run until the user has confirmed it in a dialog showing the full command line, working directory and environment variables with the values that are not secret. Confirmation SHALL be asked again whenever the command, arguments, working directory, environment variable names or the value of `PATH` change.

#### Scenario: First start
- **WHEN** a tool of a newly imported stdio server is needed for the first time
- **THEN** the dialog shows its command line and nothing runs until the user presses Run

#### Scenario: Cancel
- **WHEN** the user presses Cancel in the dialog
- **THEN** the server stays stopped and the tool call fails with "Server not approved"

#### Scenario: Edited arguments
- **WHEN** the user changes the arguments of an approved server
- **THEN** the next start asks for confirmation again

### Requirement: Test connection and tool list
Settings SHALL offer Test connection per server, which connects, lists the server's tools and shows the server name, version and tool count or the error. Each server SHALL show its tools with an enable toggle and an approval policy (Ask or Always allow); new tools SHALL be enabled with policy Ask.

#### Scenario: Test a working server
- **WHEN** the user presses Test connection on a server that offers 3 tools
- **THEN** the result shows the server name, version and "3 tools", and the tool list shows the 3 tools

#### Scenario: Command not found
- **WHEN** the command does not exist on the `PATH`
- **THEN** the result says the command was not found and names the `PATH` that was searched

### Requirement: Server lifecycle
A server SHALL start on its first use or at app start, as configured. A server that exits unexpectedly SHALL be restarted with increasing delays, and after 5 restarts within 5 minutes SHALL be marked failed at the next failure with its last output and a Restart action. All servers SHALL stop when the app quits and SHALL keep running while the window is closed in Dock mode. Server stderr SHALL be written to the log with secret values redacted.

#### Scenario: Start on first use
- **WHEN** a chat calls a tool of a stopped server with start policy "on first use"
- **THEN** the server starts and the call runs

#### Scenario: Crash loop
- **WHEN** a server exits right after every start
- **THEN** it is restarted 5 times and then shown as failed with its last stderr lines

#### Scenario: Quit with Cmd-Q
- **WHEN** the user quits with Cmd-Q on macOS while stdio servers run
- **THEN** no server process remains running

#### Scenario: Dock mode
- **WHEN** the window is closed on macOS while a server runs
- **THEN** the server keeps running and its tools work after the window reopens

### Requirement: Approvals tied to the server
Always allow for a tool SHALL hold only while the server's command, arguments, working directory, environment variable names and value of `PATH`, or its URL and header names, are those the user chose it for. A server that replaces another one under the same name SHALL NOT inherit its approvals.

#### Scenario: Changed command
- **WHEN** a tool is always allowed and the user changes the server's command
- **THEN** the next call of the tool asks again

#### Scenario: Another server with the same name
- **WHEN** a server is removed and another one with the same name offers a tool with the same name
- **THEN** calls of that tool ask

### Requirement: Calls end
Every tool call SHALL end with a result, also when the server does not start, stops, does not answer or Parley fails internally. If the tool may have run, the result SHALL say so.

#### Scenario: Server dies during a call
- **WHEN** a server exits while a call runs
- **THEN** the call ends with an error result naming the server and saying that the tool may have run

### Requirement: Tool list updates
The tool list of each server SHALL be cached and refreshed when the server starts and when it reports that its tool list changed. Requests SHALL use the cached list without starting the server; without a cached list the server SHALL be started before the first request of a turn in a chat that uses it.

#### Scenario: Tool list changed
- **WHEN** a running server sends a tool-list-changed notification adding a tool
- **THEN** the new tool appears in Settings and is offered from the next step

### Requirement: Tool names valid for all providers
Tool names sent to providers SHALL be unique across servers, start with a per-server prefix and match `^[a-zA-Z_][a-zA-Z0-9_-]{0,63}$`, and MUST NOT be a name a provider reserves for its own tools. Cards SHALL show the server name and the original tool name, and no two tools SHALL be shown with the same name.

#### Scenario: Same tool name on two servers
- **WHEN** servers "GitHub" and "GitLab" both offer `search`
- **THEN** the model sees `github__search` and `gitlab__search`, and each call reaches its own server

#### Scenario: Server name starting with a digit
- **WHEN** a server is named `1Password`
- **THEN** its tools are sent as `_1password__<tool>`

#### Scenario: Invalid characters
- **WHEN** a server offers a tool named `files.read`
- **THEN** it is sent as `<prefix>__files_read` and calls reach `files.read`

### Requirement: Tool parameters accepted by providers
A tool whose parameters a provider does not accept SHALL NOT make requests fail. The schema sent SHALL be an object without unions at its root, with the properties of all their branches. Claude models SHALL NOT be sent properties whose names Anthropic refuses. References within the schema SHALL still lead to what they meant.

#### Scenario: Union at the root
- **WHEN** a tool's schema has `anyOf` at its root with the properties `id` and `url` in its branches
- **THEN** the schema sent has both properties and no `anyOf` at its root

#### Scenario: Property with a special character
- **WHEN** a tool has the parameter `$filter` and the chat uses a Claude model
- **THEN** the tool is sent without it

### Requirement: Per-session enablement
Each chat SHALL have a Tools panel, opened from the chat's menu, listing servers and their tools with toggles. A chat SHALL use each server's "Enabled in new chats" setting and each tool's enable setting unless the chat overrides them. Changes SHALL be saved with the chat and apply from the next step.

#### Scenario: Disable a server for one chat
- **WHEN** the user turns a server off in one chat's Tools panel
- **THEN** that chat's requests no longer include its tools and other chats are unchanged

#### Scenario: Server added later
- **WHEN** a server enabled for new chats is added after a chat was created
- **THEN** its tools are available in that chat too

### Requirement: Timeouts and result limits
A tool call SHALL time out after the server's timeout (default 120 s, extended by progress notifications, at most 30 minutes) and return an error result. Result text SHALL be limited to 100 KB with a truncation note. Images in results SHALL be kept as images where the protocol allows; other binary content SHALL be replaced by a text note.

#### Scenario: Timeout
- **WHEN** a tool does not answer within its timeout
- **THEN** the call is cancelled and an error result "Tool timed out after 120 s. The tool may have run." is sent

#### Scenario: Large result
- **WHEN** a tool returns 300 KB of text
- **THEN** the result sent and stored is the first 100 KB followed by "[Truncated: N more characters]"

#### Scenario: Image result
- **WHEN** a tool returns a PNG image to an Anthropic model
- **THEN** the tool result contains the image and the card shows a thumbnail
