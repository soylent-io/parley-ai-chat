# mcp-oauth Specification

## Purpose

Lets the user sign in to remote MCP servers that require OAuth, keeps the tokens in the OS keychain, refreshes them, and recovers when a sign-in expires.

## Requirements

### Requirement: Sign-in detection
An HTTP MCP server without static headers that answers 401, with or without a challenge, SHALL be shown as "Sign-in required" with a Sign in action.

#### Scenario: Server needs OAuth
- **WHEN** the user tests the connection to a server that answers 401 with `WWW-Authenticate: Bearer resource_metadata="..."`
- **THEN** the server shows "Sign-in required" and offers Sign in

#### Scenario: No challenge
- **WHEN** a server without headers answers 401 without `WWW-Authenticate`
- **THEN** it shows "Sign-in required" and offers Sign in

### Requirement: Browser sign-in
Sign in SHALL discover the authorization server from the server's protected resource metadata, identify the client (configured client ID, client metadata document, or dynamic registration), and open the authorization URL with PKCE and the `resource` parameter in the system browser.

#### Scenario: Successful sign-in
- **WHEN** the user presses Sign in and approves access in the browser
- **THEN** the browser tab says the sign-in succeeded, Parley comes to the front, and the server connects and lists its tools

#### Scenario: No registration possible
- **WHEN** the authorization server supports neither client metadata documents nor dynamic registration and no client ID is configured
- **THEN** the sign-in fails with a message asking for a client ID in the server settings

### Requirement: Loopback callback
The redirect SHALL go to `http://127.0.0.1:<random port>/callback`, listening on loopback only. The callback MUST be rejected when `state` or `iss` do not match. The flow SHALL time out after 5 minutes and SHALL be cancellable. While it waits for the browser, an update MUST NOT restart the application.

#### Scenario: Forged callback
- **WHEN** a request reaches the callback with a wrong `state`
- **THEN** it is rejected and the sign-in keeps waiting

#### Scenario: Browser closed
- **WHEN** the user cancels or 5 minutes pass without a callback
- **THEN** the listener closes and the server stays "Sign-in required"

#### Scenario: Update meanwhile
- **WHEN** an update is ready to install while a sign-in waits for the browser
- **THEN** the banner says so, and the update goes on when the sign-in is over

### Requirement: Tokens in the keychain
Access tokens, refresh tokens and client registrations SHALL be stored only in the OS keychain and MUST NOT appear in `settings.toml`, the database or logs. Tokens SHALL be refreshed automatically before they expire.

#### Scenario: Restart keeps sign-in
- **WHEN** the app restarts after a successful sign-in
- **THEN** the server connects without a new sign-in

#### Scenario: Expired access token
- **WHEN** the access token has expired and a refresh token exists
- **THEN** the token is refreshed and the tool call runs without a prompt

#### Scenario: Another URL
- **WHEN** the user changes the URL of a signed-in server
- **THEN** the tokens are not sent to the new URL and are deleted

#### Scenario: Token in an error
- **WHEN** a server repeats the access token in an error message
- **THEN** the message is shown and logged without it

### Requirement: Re-authentication prompt
When a tool call fails with 401 because the sign-in is no longer valid, the call SHALL wait while its card offers Sign in and Skip; after a successful sign-in the call SHALL run. Skip or a failed sign-in SHALL return an error result saying sign-in is required. A 403 with `insufficient_scope` SHALL prompt the same way and request the additional scopes. Lists, resources and prompts SHALL fail with a message that names the server and the sign-in in Settings.

#### Scenario: Revoked refresh token
- **WHEN** a tool call gets 401 and refreshing fails
- **THEN** the card shows "Sign in to <server>" with Sign in and Skip

#### Scenario: Insufficient scope
- **WHEN** a tool call gets 403 with `error="insufficient_scope", scope="write"`
- **THEN** the card offers Sign in, and the sign-in asks for the granted scopes and `write`

#### Scenario: Reading a resource
- **WHEN** the user opens a resource and the server answers 401
- **THEN** the error says to sign in to the server in Settings, where it shows "Sign-in required" with Sign in

#### Scenario: Skip
- **WHEN** the user presses Skip
- **THEN** an error result "Sign-in required for <server>" is sent and the turn continues

### Requirement: Sign out
Signing out SHALL delete the server's tokens from the keychain, revoke the refresh token when the authorization server supports revocation, and disconnect the server.

#### Scenario: Sign out
- **WHEN** the user presses Sign out on a signed-in server
- **THEN** its keychain item is gone and the server shows "Signed out"
