//! A sign-in in the browser.

use std::time::Duration;

use parley_core::mcp::McpServer;
use parley_platform::loopback::{Browser, CALLBACK_PATH, Loopback, NOT_FOUND_PAGE};
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationMetadata, CredentialStore,
    InMemoryCredentialStore, OAuthClientConfig,
};
use url::Url;

use super::{Challenge, Item, manager, revocation, words};
use crate::connection::{root, short};
use crate::secrets::redacted;

const TIMEOUT: Duration = Duration::from_mins(5);
/// Of a Client ID Metadata Document that describes Parley; none is hosted yet.
const CLIENT_METADATA_URL: Option<&str> = None;
const ENTER_ID: &str = "Enter a client ID in the server's settings.";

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
    /// See [`Item::challenge`].
    challenge: Option<String>,
    metadata: AuthorizationMetadata,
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
    /// `secret`: of the client the user entered. `known`: the pointer of an
    /// earlier [`Challenge`]. `granted`: what the sign-in so far allows.
    pub async fn start(
        server: &McpServer,
        secret: Option<String>,
        challenge: &Challenge,
        known: Option<String>,
        granted: Vec<String>,
    ) -> Result<Self, String> {
        let signs_in = server.sign_in_client();
        let (server_url, client) = signs_in.ok_or("This server has no sign-in")?;
        let hidden = secret.clone();
        let failed = |step, error| failed(step, &error, hidden.as_deref());
        let discovery = |error: AuthError| failed("Cannot find out how to sign in", error);
        let loopback = Loopback::bind().await;
        let loopback = loopback.map_err(|error| format!("Cannot wait for the browser: {error}"))?;
        let redirect = format!("http://127.0.0.1:{}{CALLBACK_PATH}", loopback.port());

        let pointer = challenge.pointer();
        let known = known.filter(|_| pointer.is_none());
        let tried = async |header: Option<&str>| {
            let manager = manager(server_url).await?;
            let found = manager.resolve_metadata_from_challenge(header).await?;
            Ok((manager, found.metadata))
        };
        let found = match &known {
            Some(known) => tried(Some(&challenge.pointed(known))).await.ok(),
            None => None,
        };
        let (mut manager, metadata, pointer) = if let Some((manager, metadata)) = found {
            (manager, metadata, known)
        } else {
            let found = tried(challenge.header.as_deref()).await;
            let (manager, metadata) = found.map_err(discovery)?;
            (manager, metadata, pointer)
        };
        let supports_document = metadata
            .additional_fields
            .get("client_id_metadata_document_supported")
            .is_some_and(|value| value == true);
        let can_register = metadata.registration_endpoint.is_some();
        manager.set_metadata(metadata.clone());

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
                let text = failed("Cannot register Parley", error);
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
        let url = url.map_err(|error| failed("Cannot start the sign-in", error))?;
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
            challenge: pointer,
            metadata,
        })
    }

    /// Waits for the browser, which then waits for its page, and gets the tokens.
    /// Dropping the future cancels the sign-in.
    pub async fn finish(self) -> Result<(Result<Item, String>, Browser), String> {
        let callback = self
            .loopback
            .wait_to_answer(|target| parse(target, &self.state));
        let callback = tokio::time::timeout(TIMEOUT, callback).await;
        let (callback, browser) = callback.map_err(|_| "The sign-in timed out")?;
        let granted = async {
            let (code, issuer) = match callback {
                Callback::Code { code, issuer } => (code, issuer),
                Callback::Declined(why) => return Err(format!("The sign-in was declined: {why}")),
            };
            let exchanged = self.manager.exchange_code_for_token_with_issuer(
                &code,
                &self.state,
                issuer.as_deref(),
            );
            exchanged.await.map_err(|error| {
                let hidden = [Some(&code), Some(&self.state), self.secret.as_ref()];
                let hidden = hidden.into_iter().flatten().map(String::as_str);
                failed("The sign-in was not accepted", &error, hidden)
            })?;
            let stored = self.store.load().await.ok().flatten();
            let credentials = stored.ok_or("The authorization server sent no token")?;
            Ok(Item {
                url: self.server_url,
                client_secret: self.secret,
                challenge: self.challenge,
                revocation: revocation(&self.metadata),
                credentials,
            })
        };
        Ok((granted.await, browser))
    }
}

/// `step`: what could not be done. `hidden`: what servers may repeat in their errors.
fn failed<'a>(step: &str, error: &AuthError, hidden: impl IntoIterator<Item = &'a str>) -> String {
    format!("{step}: {}", short(&redacted(&root(error), hidden)))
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
