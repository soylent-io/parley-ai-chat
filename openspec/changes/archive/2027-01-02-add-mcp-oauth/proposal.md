# Proposal

## Why

Most remote MCP servers (GitHub, Linear, Notion, Atlassian, …) require OAuth per the MCP authorization spec instead of static headers. Without it, change 18's HTTP transport only reaches public or token-header servers, which falls short of milestone M4 (`openspec/references/execution-plan.md`).

## What Changes

- OAuth for HTTP MCP servers via `rmcp`'s `auth` feature (MCP row in `openspec/references/architecture.md`): protected resource and authorization server discovery, client registration (pre-registered client, Client ID Metadata Document when configured, dynamic client registration), PKCE, `resource` parameter, `iss` check.
- Sign-in in the system browser with a loopback redirect on `127.0.0.1` and a random port.
- Tokens (access, refresh, client registration) in the keychain; automatic refresh; Sign out.
- 401 during use → "Sign-in required" status and a sign-in prompt on the tool card; 403 `insufficient_scope` → sign-in with the extra scopes.

## Capabilities

### New Capabilities
- `mcp-oauth`: signing in to remote MCP servers with OAuth, keeping and refreshing tokens, signing out and re-authenticating.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-mcp`: `oauth` module (`rmcp` `CredentialStore` over the keychain, flow driver), HTTP transport built with the authorized client.
- `parley-core`: `McpServer` HTTP transport gains optional client settings (client ID, secret, scopes); `ToolError::SignInRequired`; the tool loop can hold a call.
- `parley-platform`: `Loopback` can answer the browser later; `KeyringStore` splits long items on Windows; `Opener::open_url` (change 8) for the browser; window activation after sign-in (change 1's single-instance activate path).
- `parley-app`: Sign in / Sign out in Settings → MCP Servers, sign-in state on tool cards.
- Dependencies: `rmcp` feature `auth` (pulls `oauth2`).
