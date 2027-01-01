//! A sign-in in the browser.

use std::collections::BTreeMap;
use std::time::Duration;

use parley_core::mcp::{McpServer, Transport};
use parley_platform::loopback::{Browser, Loopback};
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, CredentialStore, InMemoryCredentialStore, OAuthClientConfig,
};
use url::Url;

use super::{Challenge, Item, Revocation, manager, revocation, words};
use crate::connection::{root, short};
use crate::secrets::Secrets;

const TIMEOUT: Duration = Duration::from_mins(5);
const CALLBACK_PATH: &str = "/callback";
/// Of a Client ID Metadata Document that describes Parley; none is hosted yet.
const CLIENT_METADATA_URL: Option<&str> = None;
const ENTER_ID: &str = "Enter a client ID in the server's settings.";

pub(crate) const DONE_PAGE: &str = "<!DOCTYPE html><meta charset=\"utf-8\"><title>Parley</title>\
    <p>Signed in. You can close this tab and return to Parley.</p>";
pub(crate) const FAILED_PAGE: &str = "<!DOCTYPE html><meta charset=\"utf-8\"><title>Parley</title>\
    <p>The sign-in failed. Parley says why.</p>";
const NOT_FOUND_PAGE: &str = "Not found";

/// Waits for the browser. Errors are for the user.
pub(crate) struct Flow {
    manager: AuthorizationManager,
    /// Where the manager puts the tokens.
    store: InMemoryCredentialStore,
    loopback: Loopback,
    server_url: String,
    /// The page to open.
    pub url: String,
    state: String,
    secret: Option<String>,
    revocation: Option<Revocation>,
}

/// What the browser brought.
#[derive(Debug, PartialEq, Eq)]
enum Callback {
    Code {
        code: String,
        issuer: Option<String>,
    },
    Declined(String),
}

impl Flow {
    /// `secret`: of the client the user entered. `granted`: what an earlier sign-in
    /// allows.
    pub async fn start(
        server: &McpServer,
        secret: Option<String>,
        challenge: &Challenge,
        granted: Vec<String>,
    ) -> Result<Self, String> {
        let (Some(server_url), Transport::Http { client, .. }) =
            (server.sign_in_url(), &server.transport)
        else {
            return Err("This server has no sign-in".into());
        };
        let hidden = Hidden::new([secret.clone()]);
        let discovery = |error: AuthError| hidden.failed("Cannot find out how to sign in", &error);
        let loopback = Loopback::bind().await;
        let loopback = loopback.map_err(|error| format!("Cannot wait for the browser: {error}"))?;
        let redirect = format!("http://127.0.0.1:{}{CALLBACK_PATH}", loopback.port());

        let mut manager = manager(server_url).await.map_err(discovery)?;
        let found = manager.resolve_metadata_from_challenge(challenge.header.as_deref());
        let metadata = found.await.map_err(discovery)?.metadata;
        let revocation = revocation(&metadata);
        let supports_document = metadata
            .additional_fields
            .get("client_id_metadata_document_supported")
            .is_some_and(|value| value == true);
        let can_register = metadata.registration_endpoint.is_some();
        manager.set_metadata(metadata);

        let mut scopes = words(client.scopes.as_deref());
        if scopes.is_empty() {
            scopes = manager.select_initial_scopes(&[]).await;
        }
        if challenge.is_step_up {
            for scope in granted.into_iter().chain(challenge.scopes()) {
                if !scopes.contains(&scope) {
                    scopes.push(scope);
                }
            }
        }
        let scopes: Vec<&str> = scopes.iter().map(String::as_str).collect();

        let document = CLIENT_METADATA_URL.filter(|_| supports_document);
        let secret = if let Some(id) = client.id.as_deref().or(document) {
            let mut config = OAuthClientConfig::new(id, redirect);
            config.client_secret = secret.filter(|_| client.id.is_some());
            let secret = config.client_secret.clone();
            manager.configure_client(config).map_err(discovery)?;
            secret
        } else if can_register {
            let registered = manager.register_client("Parley", &redirect, &scopes).await;
            let registered = registered.map_err(|error| {
                let text = hidden.failed("Cannot register Parley", &error);
                format!("{text}\n{ENTER_ID}")
            })?;
            registered.client_secret
        } else {
            return Err(format!(
                "The authorization server does not support automatic registration. {ENTER_ID}"
            ));
        };
        let store = InMemoryCredentialStore::new();
        manager.set_credential_store(store.clone());
        let url = manager.get_authorization_url(&scopes).await;
        let url = url.map_err(|error| hidden.failed("Cannot start the sign-in", &error))?;
        let parsed = Url::parse(&url).ok();
        // The server chose it, and it is opened outside of Parley.
        let parsed = parsed.filter(|url| matches!(url.scheme(), "http" | "https"));
        let state = parsed.as_ref().and_then(|url| parameter(url, "state"));
        let state = state.ok_or("The address of the sign-in page is not valid")?;
        Ok(Self {
            manager,
            store,
            loopback,
            server_url: server_url.to_owned(),
            url,
            state,
            secret,
            revocation,
        })
    }

    /// Waits for the browser and gets the tokens. The browser still waits for its page
    /// then. Dropping the future cancels the sign-in.
    pub async fn finish(self) -> Result<(Item, Browser), String> {
        let state = self.state;
        let callback = self.loopback.wait_to_answer(|target| parse(target, &state));
        let callback = tokio::time::timeout(TIMEOUT, callback).await;
        let (callback, browser) = callback.map_err(|_| "The sign-in timed out")?;
        let tokens = async {
            let (code, issuer) = match callback {
                Callback::Code { code, issuer } => (code, issuer),
                Callback::Declined(why) => return Err(format!("The sign-in was declined: {why}")),
            };
            let exchanged =
                self.manager
                    .exchange_code_for_token_with_issuer(&code, &state, issuer.as_deref());
            let exchanged = exchanged.await;
            let hidden = Hidden::new([self.secret.clone(), Some(code), Some(state.clone())]);
            exchanged.map_err(|error| hidden.failed("The sign-in was not accepted", &error))?;
            let stored = self.store.load().await.ok().flatten();
            stored.ok_or_else(|| "The authorization server sent no token".into())
        };
        match tokens.await {
            Ok(credentials) => {
                let item = Item {
                    url: self.server_url,
                    client_secret: self.secret,
                    revocation: self.revocation,
                    credentials,
                };
                Ok((item, browser))
            }
            Err(error) => {
                browser.answer(FAILED_PAGE).await;
                Err(error)
            }
        }
    }
}

/// What servers may repeat in their errors.
struct Hidden(Secrets);

impl Hidden {
    fn new<const N: usize>(values: [Option<String>; N]) -> Self {
        let values = values.into_iter().flatten().enumerate();
        let values: BTreeMap<_, _> = values.map(|(i, value)| (i.to_string(), value)).collect();
        Self(Secrets::new(values))
    }

    /// `step`: what could not be done.
    fn failed(&self, step: &str, error: &AuthError) -> String {
        format!("{step}: {}", short(&self.0.redact(&root(error))))
    }
}

fn parameter(url: &Url, name: &str) -> Option<String> {
    let mut query = url.query_pairs();
    let (_, value) = query.find(|(key, _)| key == name)?;
    Some(value.into_owned())
}

/// If the state is ours; else the page to answer with.
fn parse(target: &str, state: &str) -> Result<Callback, &'static str> {
    let url = Url::parse("http://127.0.0.1").and_then(|base| base.join(target));
    let url = url.map_err(|_| NOT_FOUND_PAGE)?;
    let query = |name: &str| parameter(&url, name).filter(|value| !value.is_empty());
    if url.path() != CALLBACK_PATH || query("state").as_deref() != Some(state) {
        return Err(NOT_FOUND_PAGE);
    }
    if let Some(error) = query("error") {
        let why = query("error_description").unwrap_or(error);
        return Ok(Callback::Declined(short(&why)));
    }
    let code = query("code").ok_or(NOT_FOUND_PAGE)?;
    Ok(Callback::Code {
        code,
        issuer: query("iss"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_callbacks_count() {
        let code = |issuer: Option<&str>| {
            let (code, issuer) = ("c 1".into(), issuer.map(str::to_owned));
            Ok(Callback::Code { code, issuer })
        };
        let declined = |why: &str| Ok(Callback::Declined(why.into()));
        let other = || Err(NOT_FOUND_PAGE);
        for (target, expected) in [
            ("/callback?code=c%201&state=s", code(None)),
            (
                "/callback?code=c+1&state=s&iss=https%3A%2F%2Fa",
                code(Some("https://a")),
            ),
            ("/callback?code=c&state=x", other()),
            ("/callback?code=c", other()),
            ("/callback?state=s", other()),
            ("/callback?code=&state=s", other()),
            ("/other?code=c&state=s", other()),
            ("/favicon.ico", other()),
            (
                "/callback?error=access_denied&state=s",
                declined("access_denied"),
            ),
            (
                "/callback?error=access_denied&error_description=Not+you&state=s",
                declined("Not you"),
            ),
            // Anyone could have sent it.
            ("/callback?error=access_denied", other()),
        ] {
            assert_eq!(parse(target, "s"), expected, "{target}");
        }
    }
}
