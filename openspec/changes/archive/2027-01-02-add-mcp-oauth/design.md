# Design

## Context

Change 18 runs HTTP MCP servers and marks a 401 as "Authentication required"; this change adds OAuth. Secrets go through `SecretStore` (change 5), the browser through `Opener` (change 8). Architecture in `openspec/references/architecture.md`. Requirements are in `specs/mcp-oauth/spec.md`.

Facts relied on (MCP authorization, revision 2026-07-28; `rmcp` 3.17.1 `auth`, read 2027-01-01):
- OAuth 2.1 with PKCE; the server's Protected Resource Metadata (RFC 9728) comes from the `resource_metadata` URL in a 401 `WWW-Authenticate`, else `/.well-known/oauth-protected-resource/<path>` then the root; authorization server metadata via RFC 8414 / OpenID discovery with the issuer-path variants; the `issuer` must match.
- Client identity, in this order: pre-registered client, Client ID Metadata Document (CIMD, an HTTPS URL as `client_id`, if the AS advertises `client_id_metadata_document_supported`), Dynamic Client Registration (DCR, RFC 7591, deprecated in 2026-07-28 but widely deployed).
- `resource` (RFC 8707) in authorization and token requests; `iss` in the callback validated (RFC 9207); scopes from the 401 challenge, else those of the protected resource; step-up on 403 `insufficient_scope` with the union of scopes.
- `rmcp`: `AuthorizationManager` (`resolve_metadata_from_challenge`, `select_initial_scopes`, `register_client`, `configure_client`, `get_authorization_url`, `exchange_code_for_token_with_issuer`, `initialize_from_store`) with a `CredentialStore`; `AuthClient` is the transport's client: it adds the token, refreshes it before it expires and once after a 401.
- `AuthorizationSession` does not give back the client secret of a registration, so the manager is used directly.
- `initialize_from_store` clears credentials if the metadata found names another issuer, also if none was found because of a passing failure.
- At debug level `rmcp::transport::auth` logs authorization codes and extra fields of token responses.
- Windows Credential Manager keeps at most 2560 bytes (1280 UTF-16 units) per item; tokens are often longer.

## Goals / Non-Goals

**Goals:** one-click sign-in for spec-compliant servers; tokens only in the keychain; expired sessions recovered with one click, never silently failing.

**Non-Goals:** client credentials / enterprise-managed auth (`rmcp` `auth-enterprise-managed`); OAuth for LLM providers; an embedded webview; custom URL schemes.

## Decisions

### When OAuth is used
An HTTP server without headers can always be signed in to; nothing has to be switched on, and a 401 (with or without a challenge) makes it "Sign-in required" with **Sign in**. So no setting changes by itself, unlike in the first plan (`auth: None | Headers | OAuth` and an automatic switch). `Transport::Http` only gains `client { id, has_secret, scopes }`, all optional, for what the user enters; a server has either headers or these. A 401 for a server with headers stays "Authentication required".

### Identity
The sign-in does not belong to `McpServer::identity`: like the values of headers it does not decide which server answers, and the URL does. Approvals and the tool list stay when the user signs in, out or as another user; the list is read again with each connection.

The tokens have their own tie: they are stored with the URL (and client ID) they were given for and are sent nowhere else. Saving another URL or client ID signs out. Without that, an edited URL could name the same authorization server and get the tokens of the old one.

### Flow (`parley-mcp::oauth`)
1. `parley-platform`'s `Loopback` listens on a random port of `127.0.0.1` (and `[::1]`). Redirect URI `http://127.0.0.1:<port>/callback`.
2. `AuthorizationManager::new(url)` (`new_allowing_private_addresses` only when the host of the server is local, `net::is_local`), metadata from the last challenge.
3. Client identity: configured client ID (optional secret in the keychain) → CIMD when `CLIENT_METADATA_URL` is set (a constant, `None` until a document is hosted, see Open Questions) → DCR with client name "Parley" and `application_type: native`. Without any option: "… does not support automatic registration. Enter a client ID in the server's settings."
4. Authorization URL (PKCE S256, `state`, `resource`, scopes) opened with `Opener::open_url`; only `http` and `https` ones. Scopes: those the user entered, else those of the challenge or the resource; for a step-up also the granted and the challenged ones. The server shows "Waiting for the browser…" with Cancel; timeout 5 min.
5. The listener waits for `GET /callback` with our `state`; anything else gets 404, also an `error` without it. The browser is answered after the code was exchanged, so the page tells what really happened.
6. Token exchange with `iss` check; credentials saved; the window the sign-in was started in comes to the front; the server connects again.

Each sign-in registers anew: a registration is for one redirect URI, and many authorization servers compare the port. Its client ID (and secret, if any) is stored with the tokens for refreshing.

### Token storage
Keychain account `mcp-oauth:<server-id>`: JSON with the URL, the client secret, the challenge that names the metadata and `rmcp`'s `StoredCredentials` (client ID, tokens, granted scopes, issuer). `oauth::store` reads it once per run. Each connection gets a handle that is void after a sign-in, a sign-out or a removal, so that a late refresh cannot bring tokens back. A change is written to the end even if the connection is dropped, and Quit waits for it. Requests renew the tokens in a task of its own before they are sent, so stopping a call does not lose new ones. That happens in each round of a request, as the user may take their time to answer the server. If a later round still needs a sign-in, the whole call runs again after it. If refreshed tokens cannot be stored, they are used until Parley quits.

`KeyringStore` splits items that are too long for Windows.

Tokens never appear in logs or errors: `Redacted`, logs of `rmcp::transport` are always off (`auth` logs codes at debug level, `worker` what the authorization server says at error level; our own `mcp` logs tell of failures), and texts of servers go through a redaction that knows the tokens of this run.

### Refresh and re-auth
- `AuthClient` refreshes before expiry and after a 401 with a challenge. After one without a challenge the user signs in. A rejected refresh (`invalid_grant`) clears the credentials; `invalid_client` (many servers forget registrations) also asks for a sign-in. Other failures are passing. That includes GitHub's refusal with status 200 (`bad_refresh_token`): `rmcp` reports it like an error page of a server in trouble, so the user has to sign out and in.
- If no metadata is found for stored credentials, the connection fails for now and the credentials stay.
- `ToolError::SignInRequired` for a 401 during a call → the call is held: the card shows "Sign in to <server>" with **Sign in** / **Skip**. After a successful sign-in, also one started in Settings, the call runs; Skip or a failed or cancelled sign-in returns `is_error` "Sign-in required for <server>", with the reason if it failed. The held call did not run, so for Stop it is like one that waits for approval (change 17).
- 403 `insufficient_scope` → the same prompt, requesting the union of granted and challenged scopes. At most 2 sign-ins per call, then the error result.
- Resources and prompts have no card: their error names Settings, where the server then offers **Sign in**.
- A call that an old connection refuses after a sign-in runs again on the new one.
- A successful sign-in restarts the connection. Calls of other chats that run on it end with "may have run".

### Updates
A sign-in that waits for the browser holds back the restart of an update (`Hold::SignIn`, no "Restart now": it ends within 5 minutes or when cancelled). A restart would close the listener, and the approval would be lost.

### Sign out
Disconnects the server, clears the keychain item and revokes the refresh token when the AS advertises a `revocation_endpoint` on the origin of its token endpoint or issuer (best effort, 5 s, in the background). Removing a server does the same.

### Platforms

| | macOS | Windows | Linux |
|---|---|---|---|
| Browser | `open` via `opener` | `ShellExecuteW` via `opener` | `xdg-open` (portal under Flatpak) via `opener`; if it fails, the URL is shown with Copy |
| Loopback listener | no firewall prompt for `127.0.0.1` | no Windows Firewall prompt for `127.0.0.1` (only for all-interface binds) | no prompt |
| Return to app | window activated after the sign-in | `SetForegroundWindow` may only flash the taskbar entry | Wayland compositors may refuse focus; a notification-free status update is shown in the window |

## Risks / Trade-offs

- [Server deviates from the spec (no PRM, DCR only, non-standard scopes)] → errors name the failed step (discovery, registration, token) and the server's message; client ID can be entered manually.
- [DCR deprecated in the spec] → CIMD is used as soon as a metadata document is hosted; DCR remains the fallback.
- [Random port plus CIMD exact redirect matching] → the CIMD document lists `http://127.0.0.1/callback`; RFC 8252 port flexibility is required of the AS; to be checked with real servers once a document is hosted.
- [`chrono` advisory via `oauth2`] → tracked by change 2's `cargo audit`; accepted until `rmcp` drops it.
- [Connecting needs the metadata of the authorization server, also while the token is valid] → a failure is passing and tried again.
- [A server before the 2026-07-28 protocol asks the user during a call, and the sign-in ends meanwhile without a way to renew it] → `rmcp` only logs that the answer was refused, so the call runs into its time limit; the next one asks for the sign-in.
- [OAuth requests use the system proxy also for local servers, unlike the MCP connection] → changing that needs an own HTTP client with its own address checks, and `rmcp` then refuses private addresses in metadata; `NO_PROXY` as usual, documented.
- [A server of a company whose public-looking host name leads to a private address] → `rmcp` refuses such addresses in OAuth requests; documented.

## Open Questions

- Host a Client ID Metadata Document (e.g. `https://parley.soylent.io/oauth/client.json`)? Until then registration uses DCR or a manual client ID.
- Which real servers to use for `#[ignore]` contract tests (proposal: GitHub's remote MCP server and one DCR-only server).
