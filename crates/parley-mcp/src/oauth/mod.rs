//! Signing in to servers with OAuth.
//! <https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization>

mod flow;
mod store;

use std::collections::BTreeMap;
use std::error::Error;
use std::time::Duration;

use parley_core::net::is_local;
use reqwest::header::CONTENT_TYPE;
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationMetadata, OAuthClientConfig,
    WWWAuthenticateParams,
};
use rmcp::transport::streamable_http_client::StreamableHttpError;
use url::{Url, form_urlencoded};

pub(crate) use flow::Flow;
pub(crate) use store::{Handle, Item, Revocation, SignIns, Slot};

use crate::connection::{Failure, http_client, root, short};

/// What `rmcp` says of a 401 or 403 whose `WWW-Authenticate` is not ASCII.
const UNREADABLE_CHALLENGE: &str = "invalid www-authenticate header value";
const REVOKE_TIMEOUT: Duration = Duration::from_secs(5);

/// A server wants the user to sign in, perhaps again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Challenge {
    /// Its `WWW-Authenticate` header.
    pub header: Option<String>,
    /// The sign-in is valid, but does not allow enough.
    pub is_step_up: bool,
}

impl Challenge {
    /// If that is what the error is about.
    pub fn of(error: &(dyn Error + 'static)) -> Option<Self> {
        let chain = std::iter::successors(Some(error), |&error| error.source());
        let mut http = chain.filter_map(|error| error.downcast_ref());
        http.find_map(|error: &StreamableHttpError<reqwest::Error>| match error {
            StreamableHttpError::AuthRequired(error) => Some(Self {
                header: Some(error.www_authenticate_header.clone()),
                is_step_up: false,
            }),
            StreamableHttpError::InsufficientScope(error) => {
                let header = &error.www_authenticate_header;
                params(header).is_insufficient_scope().then(|| Self {
                    header: Some(header.clone()),
                    is_step_up: true,
                })
            }
            // Without a header it can read, `rmcp` tells it only in the text.
            StreamableHttpError::UnexpectedServerResponse(text) => {
                let is_refused = text.starts_with("HTTP 401 ") || text == UNREADABLE_CHALLENGE;
                is_refused.then(Self::default)
            }
            // Servers forget registrations.
            StreamableHttpError::Auth(AuthError::TokenRefreshFailed(text)) => {
                // GitHub refuses with status 200, which is then not understood.
                let github = "Failed to parse server response";
                let codes = ["invalid_client", "unauthorized_client", github];
                let is_forgotten = codes.iter().any(|code| text.contains(code));
                is_forgotten.then(Self::default)
            }
            _ => None,
        })
    }

    /// The part of the header that says where the metadata of the server is, as a
    /// header.
    pub fn pointer(&self) -> Option<String> {
        let (_, rest) = self.header.as_ref()?.split_once("resource_metadata=")?;
        let url = match rest.strip_prefix('"') {
            Some(rest) => rest.split('"').next()?,
            None => rest.split([',', ' ']).next()?,
        };
        Some(format!("Bearer resource_metadata=\"{url}\""))
    }

    /// The header with a pointer that was known before.
    fn pointed(&self, pointer: &str) -> String {
        let scopes = self.scopes().join(" ");
        if scopes.is_empty() {
            pointer.to_owned()
        } else {
            format!("{pointer}, scope=\"{scopes}\"")
        }
    }

    /// The scopes it asks for.
    fn scopes(&self) -> Vec<String> {
        let scope = self.header.as_deref().and_then(|h| params(h).scope);
        words(scope.as_deref())
    }
}

fn words(text: Option<&str>) -> Vec<String> {
    let words = text.unwrap_or_default().split_whitespace();
    words.map(str::to_owned).collect()
}

fn params(header: &str) -> WWWAuthenticateParams {
    // Only for relative links, which are not used here.
    let base = Url::parse("http://localhost").expect("constant URL");
    WWWAuthenticateParams::parse(header, &base)
}

async fn manager(url: &str) -> Result<AuthorizationManager, AuthError> {
    if is_local(url) {
        AuthorizationManager::new_allowing_private_addresses(url).await
    } else {
        AuthorizationManager::new(url).await
    }
}

/// For a connection of a user who is signed in.
pub(crate) async fn authorized(
    item: Item,
    handle: Handle,
) -> Result<AuthorizationManager, Failure> {
    let failed = |error: AuthError| {
        let text = short(&root(&error));
        Failure::passing(format!("Cannot use the sign-in: {text}"))
    };
    let mut manager = manager(&item.url).await.map_err(failed)?;
    // Each time: the manager also learns the `resource` that refreshes have to name.
    let found = manager.resolve_metadata_from_challenge(item.challenge.as_deref());
    let found = found.await.map_err(failed)?;
    let issuer = item.credentials.issuer.as_ref();
    if !found.source.is_discovered() && issuer != Some(&found.metadata.token_endpoint) {
        // `rmcp` would take that for another server and delete the tokens.
        let text = "The authorization server cannot be found at the moment";
        return Err(Failure::passing(text));
    }
    manager.set_metadata(found.metadata);
    manager.set_credential_store(handle);
    let is_signed_in = manager.initialize_from_store().await.map_err(failed)?;
    if let Some(secret) = item.client_secret.filter(|_| is_signed_in) {
        let client = OAuthClientConfig::new(item.credentials.client_id, item.url);
        let configured = manager.configure_client(client.with_client_secret(secret));
        configured.map_err(failed)?;
    }
    Ok(manager)
}

fn revocation(metadata: &AuthorizationMetadata) -> Option<Revocation> {
    let field = |name: &str| metadata.additional_fields.get(name);
    let url = field("revocation_endpoint")?.as_str()?;
    let origin = Url::parse(url).ok()?.origin();
    let known = [Some(&metadata.token_endpoint), metadata.issuer.as_ref()];
    let mut known = known
        .into_iter()
        .flatten()
        .filter_map(|url| Url::parse(url).ok());
    // Nobody else gets tokens.
    if !known.any(|known| known.origin() == origin) {
        return None;
    }
    let methods = field("revocation_endpoint_auth_methods_supported")
        .or_else(|| field("token_endpoint_auth_methods_supported"));
    let methods = methods.and_then(|methods| methods.as_array());
    let has = |method: &str| methods.is_some_and(|all| all.iter().any(|m| m == method));
    Some(Revocation {
        url: url.to_owned(),
        secret_in_body: has("client_secret_post") && !has("client_secret_basic"),
    })
}

/// Gives the tokens of `item` back, if the server takes them.
pub(crate) async fn revoke(item: Item) {
    let Some((revocation, (kind, token))) = item.revocation.as_ref().zip(item.longest_lived())
    else {
        return;
    };
    let client = http_client(&revocation.url, reqwest::redirect::Policy::none());
    let Ok(client) = client.timeout(REVOKE_TIMEOUT).build() else {
        return;
    };
    let mut request = client.post(&revocation.url);
    let id = &item.credentials.client_id;
    let mut form = BTreeMap::from([("token", token.as_str()), ("token_type_hint", kind)]);
    match &item.client_secret {
        Some(secret) if !revocation.secret_in_body => {
            let encoded =
                |text: &str| form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>();
            request = request.basic_auth(encoded(id), Some(encoded(secret)));
        }
        secret => {
            form.insert("client_id", id);
            form.extend(secret.as_deref().map(|secret| ("client_secret", secret)));
        }
    }
    let form = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish();
    let request = request
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form);
    match request.send().await {
        Ok(answer) => tracing::info!(target: "mcp", status = %answer.status(), "tokens revoked"),
        Err(error) => {
            let error = root(&error);
            tracing::info!(target: "mcp", %error, "cannot revoke the tokens");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointers() {
        let challenge = |header: &str| Challenge {
            header: Some(header.into()),
            is_step_up: false,
        };
        let pointer = "Bearer resource_metadata=\"https://a/b\"";
        for header in [
            "Bearer scope=\"x\", resource_metadata=\"https://a/b\", error=\"e\"",
            "Bearer resource_metadata=https://a/b, scope=x",
        ] {
            assert_eq!(challenge(header).pointer().as_deref(), Some(pointer));
        }
        let scoped = challenge("Bearer scope=\"x y\"");
        assert_eq!(scoped.pointer(), None);
        let both = challenge(&scoped.pointed(pointer));
        assert_eq!(both.scopes(), ["x", "y"]);
        assert_eq!(both.pointer().as_deref(), Some(pointer));
        assert_eq!(Challenge::default().pointed(pointer), pointer);
    }

    #[test]
    fn refusals_without_a_readable_challenge() {
        for (text, is_refused) in [
            ("HTTP 401 Unauthorized: ", true),
            (UNREADABLE_CHALLENGE, true),
            ("HTTP 500 401", false),
        ] {
            let error =
                StreamableHttpError::<reqwest::Error>::UnexpectedServerResponse(text.into());
            let expected = is_refused.then(Challenge::default);
            assert_eq!(Challenge::of(&error), expected, "{text}");
        }
    }
}
