# Tasks

## 1. OAuth flow

- [x] 1.1 Enable `rmcp` `auth`; add the optional `client { id, has_secret, scopes }` to the HTTP transport, not part of `identity`; a 401 of a server without headers is "Sign-in required"; verify serde and identity tests and tests with a wiremock 401, with and without a challenge
- [x] 1.2 Implement the credential store (JSON item `mcp-oauth:<server-id>` tied to the URL, cached reads, writes that end, handles that become void, refresh guard) and split long items on Windows; verify tests with a fake for load, save, clear, a late save and another URL, and that no token reaches `settings.toml`, captured logs or errors
- [x] 1.3 Let `Loopback` answer the browser after the exchange; `/callback` only, `state` check, `code`/`iss`/`error` extraction, HTML reply, 5 min timeout, cancel; verify tests with a client hitting wrong paths, wrong `state`, `error=access_denied` and the timeout
- [x] 1.4 Implement the flow driver (metadata from the challenge, private addresses only for private server hosts, client identity order, DCR with `application_type: native`, PKCE, `resource`, `iss` check, token exchange, reconnect); verify wiremock tests of a full authorization server (PRM, AS metadata, registration, token endpoint) asserting `code_challenge_method=S256`, `resource` in both requests and rejection of a mismatched `iss`, plus a server without registration support
- [x] 1.5 Implement refresh, `invalid_grant` → "Sign-in required", 403 `insufficient_scope` step-up (union of scopes, max 2), and Sign out with best-effort revocation; verify wiremock tests for each
- [x] 1.6 Add `#[ignore]` contract tests against real servers (manual browser step, skipped without a configured server URL in `.env`); verify they skip cleanly

## 2. App integration

- [x] 2.1 Add Sign in / Cancel / Sign out and the states (Sign-in required, Waiting for browser…, Signed in, Signed out, error with failed step) to Settings → MCP Servers, client ID field; verify `update()` tests with a fake `Opener`, a wiremock server and injected flow results
- [x] 2.2 Hold tool calls on 401/403 with Sign in / Skip on the card, run after sign-in, error result on Skip, Stop treats it as pending; verify `update()` tests with `FakeToolRegistry` returning an auth-required error
- [ ] 2.3 Activate the window after a successful callback and show the URL with Copy when opening the browser fails; verify `update()` tests; manually verify sign-in on macOS, Windows and Linux (X11 and Wayland) with one real server (PR checklist). The code and its tests are done; open: the manual sign-ins
- [x] 2.4 Document OAuth sign-in, client IDs, sign-out and troubleshooting in `docs/mcp.md`; verify against the settings form
