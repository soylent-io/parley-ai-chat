# Design

## Context

Change 18 runs HTTP MCP servers and marks a 401 as "Authentication required"; this change adds OAuth. Secrets go through `SecretStore` (change 5), the browser through `Opener` (change 8). Architecture in `openspec/references/architecture.md`. Requirements are in `specs/mcp-oauth/spec.md`.

Facts relied on (MCP authorization, revision 2026-07-28; `rmcp` 3.12 `auth`, checked 2026-12):
- OAuth 2.1 with PKCE; the server's Protected Resource Metadata (RFC 9728) comes from the `resource_metadata` URL in a 401 `WWW-Authenticate`, else `/.well-known/oauth-protected-resource/<path>` then the root; authorization server metadata via RFC 8414 / OpenID discovery with the issuer-path variants; the `issuer` must match.
- Client identity, in this order: pre-registered client, Client ID Metadata Document (CIMD, an HTTPS URL as `client_id`, if the AS advertises `client_id_metadata_document_supported`), Dynamic Client Registration (RFC 7591, deprecated in 2026-07-28 but widely deployed; send `application_type: native`).
- `resource` (RFC 8707) in authorization and token requests; `iss` in the callback validated (RFC 9207); scopes from the 401 challenge, else `scopes_supported`; step-up on 403 `insufficient_scope` with the union of scopes; credentials keyed by issuer.
- `rmcp`: `AuthorizationManager` (`resolve_metadata_from_challenge`, `register_client`, `get_authorization_url`, `exchange_code_for_token_with_issuer`, `get_access_token` refreshing automatically, `request_scope_upgrade`), `AuthorizationRequest` builders (`with_preregistered_client`, `with_client_metadata_url`, `with_client_name`, `with_application_type`, `with_challenge`), `CredentialStore` (`load`, `save`, `clear`), `AuthorizedHttpClient` for the transport; discovery blocks private addresses unless `new_allowing_private_addresses`.

## Goals / Non-Goals

**Goals:** one-click sign-in for spec-compliant servers; tokens only in the keychain; expired sessions recovered with one click, never silently failing.

**Non-Goals:** client credentials / enterprise-managed auth (`rmcp` `auth-enterprise-managed`); OAuth for LLM providers; an embedded webview; custom URL schemes.

## Decisions

### When OAuth is used
`auth = OAuth` is set when the user picks it, or automatically after a connect returns 401 with a `WWW-Authenticate: Bearer` challenge on a server without static headers. The server then shows "Sign-in required" with **Sign in**. Static headers and OAuth stay mutually exclusive.

### Flow (`parley-mcp::oauth`)
1. Bind `tokio::net::TcpListener` on `127.0.0.1:0` (loopback only; RFC 8252: the AS must accept any port for loopback redirects). Redirect URI `http://127.0.0.1:<port>/callback`.
2. `AuthorizationManager::new(url)` (`new_allowing_private_addresses` only when the server URL host is loopback or private), metadata from the stored challenge.
3. Client identity: configured `client_id` (optional client secret in the keychain) → CIMD when `CLIENT_METADATA_URL` is set (a constant, `None` until a document is hosted, see Open Questions) → DCR with client name "Parley", `application_type: native`, the redirect URI. Without any option: "This server does not support automatic registration. Enter a client ID in the server settings."
4. Authorization URL (PKCE S256, `state`, `resource`, scopes) opened with `Opener::open_url`. The server row shows "Waiting for browser…" with Cancel; timeout 5 min.
5. The listener accepts connections until it gets `GET /callback`; other paths get 404. It checks `state`, takes `code` and `iss`, answers a small HTML page ("Signed in to <server>. You can close this tab." or the error), then closes. `error=` in the callback → shown in Settings.
6. Token exchange with `iss` check; credentials saved; the app window is activated (change 1's activate path); the server reconnects.

A DCR registration is stored with the tokens and reused; it is per redirect URI, so the random port is registered on each new registration only (refresh needs no redirect).

### Token storage
`KeychainCredentialStore: rmcp::CredentialStore` keeps `StoredCredentials` (client id, token response, granted scopes, issuer) as JSON in keychain account `mcp-oauth:<server-id>`; read once per run and cached in memory, writes go through `spawn_blocking`. A `RefreshGuard` (rmcp `acquire_refresh_guard`) prevents two concurrent refreshes. Tokens never appear in logs (`Authorization` header values redacted in debug logs) or `settings.toml`.

### Refresh and re-auth
- `get_access_token` refreshes before expiry. A rejected refresh (`invalid_grant`) clears the credentials and sets "Sign-in required".
- 401 during a tool call → the call is held: the card shows "Sign in to <server>" with **Sign in** / **Skip**. After a successful sign-in the call runs; Skip or a failed/cancelled sign-in returns `is_error` "Sign-in required for <server>". The held call counts as a pending approval for Stop (change 17).
- 403 `insufficient_scope` → the same prompt, requesting the union of granted and challenged scopes; at most 2 step-ups per call.

### Sign out
Clears the keychain item, revokes the refresh token when the AS advertises `revocation_endpoint` (best effort, 5 s), disconnects the server and shows "Signed out".

### Platforms

| | macOS | Windows | Linux |
|---|---|---|---|
| Browser | `open` via `opener` | `ShellExecuteW` via `opener` | `xdg-open` (portal under Flatpak) via `opener`; if it fails, the URL is shown with Copy |
| Loopback listener | no firewall prompt for `127.0.0.1` | no Windows Firewall prompt for `127.0.0.1` (only for all-interface binds) | no prompt |
| Return to app | window activated after the callback | `SetForegroundWindow` may only flash the taskbar entry | Wayland compositors may refuse focus; a notification-free status update is shown in the window |

## Risks / Trade-offs

- [Server deviates from the spec (no PRM, DCR only, non-standard scopes)] → errors name the failed step (discovery, registration, token) and the server's message; client ID can be entered manually.
- [DCR deprecated in the spec] → CIMD is used as soon as a metadata document is hosted; DCR remains the fallback.
- [Random port plus CIMD exact redirect matching] → the CIMD document lists `http://127.0.0.1/callback`; RFC 8252 port flexibility is required of the AS; verified against real servers in the contract tests.
- [`chrono` advisory via `oauth2`] → tracked by change 2's `cargo audit`; accepted until `rmcp` drops it.

## Open Questions

- Host a Client ID Metadata Document (e.g. `https://parley.soylent.io/oauth/client.json`)? Until then registration uses DCR or a manual client ID.
- Which real servers to use for `#[ignore]` contract tests (proposal: GitHub's remote MCP server and one DCR-only server).
