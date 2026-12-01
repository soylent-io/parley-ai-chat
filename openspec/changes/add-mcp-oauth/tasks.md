# Tasks

## 1. OAuth flow

- [ ] 1.1 Enable `rmcp` `auth`; add `auth: None | Headers | OAuth { client_id, scopes }` to the HTTP transport and auto-switch to OAuth on a 401 Bearer challenge; verify serde tests and an `update()` test with a wiremock 401
- [ ] 1.2 Implement `KeychainCredentialStore` (JSON item `mcp-oauth:<server-id>`, cached reads, `spawn_blocking` writes, refresh guard); verify fake `SecretStore` tests for load, save, clear and a test that no token reaches `settings.toml` or captured logs
- [ ] 1.3 Implement the loopback listener (`127.0.0.1:0`, `/callback` only, `state` check, `code`/`iss`/`error` extraction, HTML reply, 5 min timeout, cancel); verify tokio tests with a client hitting wrong paths, wrong `state`, `error=access_denied` and the timeout (paused time)
- [ ] 1.4 Implement the flow driver (metadata from the challenge, private addresses only for private server hosts, client identity order, DCR with `application_type: native`, PKCE, `resource`, `iss` check, token exchange, reconnect); verify wiremock tests of a full authorization server (PRM, AS metadata, registration, token endpoint) asserting `code_challenge_method=S256`, `resource` in both requests and rejection of a mismatched `iss`, plus a server without registration support
- [ ] 1.5 Implement refresh, `invalid_grant` → "Sign-in required", 403 `insufficient_scope` step-up (union of scopes, max 2), and Sign out with best-effort revocation; verify wiremock tests for each
- [ ] 1.6 Add `#[ignore]` contract tests against real servers (manual browser step, skipped without a configured server URL in `.env`); verify they skip cleanly

## 2. App integration

- [ ] 2.1 Add Sign in / Cancel / Sign out and the states (Sign-in required, Waiting for browser…, Signed in as/expires, Signed out, error with failed step) to Settings → MCP Servers, client ID field; verify `update()` tests with fake `Opener` and a fake flow driver
- [ ] 2.2 Hold tool calls on 401/403 with Sign in / Skip on the card, run after sign-in, error result on Skip, Stop treats it as pending; verify `update()` tests with `FakeToolRegistry` returning an auth-required error
- [ ] 2.3 Activate the window after a successful callback and show the URL with Copy when opening the browser fails; verify `update()` tests; manually verify sign-in on macOS, Windows and Linux (X11 and Wayland) with one real server (PR checklist)
- [ ] 2.4 Document OAuth sign-in, client IDs, sign-out and troubleshooting in `docs/mcp.md`; verify against the settings form
