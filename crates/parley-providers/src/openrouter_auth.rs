//! "Sign in with `OpenRouter`": OAuth PKCE with a loopback callback.
//! <https://openrouter.ai/docs/guides/overview/auth/oauth>

use std::fmt;
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use parley_core::Redacted;
use parley_core::endpoint::PresetId;
use parley_core::llm::{ApiKey, ErrorKind};
use parley_platform::loopback::Loopback;
use serde_json::json;
use sha2::{Digest, Sha256};
use url::Url;

use crate::{Shared, http};

const AUTH_URL: &str = "https://openrouter.ai/auth";
const KEYS_URL: &str = "https://openrouter.ai/api/v1/auth/keys";
const TIMEOUT: Duration = Duration::from_mins(5);
const CALLBACK_PATH: &str = "/callback";
const DONE_PAGE: &str = "<!DOCTYPE html><meta charset=\"utf-8\"><title>Parley</title>\
    <p>Signed in. You can close this tab and return to Parley.</p>";

const NOT_FOUND_PAGE: &str = "Not found";
const DECLINED_PAGE: &str = "<!DOCTYPE html><meta charset=\"utf-8\"><title>Parley</title>\
    <p>The sign-in was not completed. Return to Parley to cancel it or to open the page again.</p>";

/// Shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInError {
    /// No port to listen on.
    Listen(String),
    TimedOut,
    Rejected,
    /// `OpenRouter` could not be reached or answered unexpectedly.
    Failed,
}

impl fmt::Display for SignInError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Listen(error) => write!(f, "Cannot wait for the browser: {error}"),
            Self::TimedOut => f.write_str("Sign-in timed out; try again."),
            Self::Rejected => f.write_str("Sign-in expired or was rejected; try again."),
            Self::Failed => f.write_str("OpenRouter did not answer the sign-in; try again."),
        }
    }
}

impl std::error::Error for SignInError {}

/// A sign-in waiting for the browser. Dropping it, or the future of
/// [`finish`](Self::finish), cancels it.
pub struct SignIn {
    loopback: Loopback,
    url: String,
    state: String,
    verifier: Redacted<String>,
    keys_url: String,
    timeout: Duration,
}

impl SignIn {
    pub async fn start() -> Result<Self, SignInError> {
        let loopback = Loopback::bind().await.map_err(cannot_listen)?;
        let verifier = random_token().map_err(cannot_listen)?;
        let state = random_token().map_err(cannot_listen)?;
        Ok(Self {
            url: auth_url(loopback.port(), &challenge(&verifier), &state),
            loopback,
            state,
            verifier: Redacted::new(verifier),
            keys_url: KEYS_URL.to_owned(),
            timeout: TIMEOUT,
        })
    }

    /// The page to open in the browser.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Waits for the browser and exchanges the code for a key.
    pub async fn finish(self, shared: &Shared) -> Result<ApiKey, SignInError> {
        let state = self.state;
        let callback = self
            .loopback
            .wait_for(DONE_PAGE, |target| parse_callback(target, &state));
        let code = tokio::time::timeout(self.timeout, callback)
            .await
            .map_err(|_| SignInError::TimedOut)?;

        let request = shared
            .clients(&self.keys_url)
            .http
            .post(&self.keys_url)
            .json(&json!({
                "code": code,
                "code_verifier": self.verifier.expose(),
                "code_challenge_method": "S256",
            }));
        let response = http::send(request, PresetId::OpenRouter).await;
        let body = response.map_err(|failure| {
            let error = failure.error;
            tracing::warn!(kind = ?error.kind, status = error.status, "sign-in failed");
            match error.kind {
                ErrorKind::Auth | ErrorKind::Permission | ErrorKind::InvalidRequest => {
                    SignInError::Rejected
                }
                _ => SignInError::Failed,
            }
        })?;
        body.get("key")
            .and_then(|key| key.as_str())
            .filter(|key| !key.is_empty())
            .map(|key| Redacted::new(key.to_owned()))
            .ok_or(SignInError::Failed)
    }
}

fn cannot_listen(error: impl fmt::Display) -> SignInError {
    SignInError::Listen(error.to_string())
}

/// 64 random bytes as base64url, a valid PKCE verifier.
fn random_token() -> Result<String, getrandom::Error> {
    let mut bytes = [0; 64];
    getrandom::fill(&mut bytes)?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

fn challenge(verifier: &str) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
}

fn auth_url(port: u16, challenge: &str, state: &str) -> String {
    // The docs name only `localhost`, not `127.0.0.1`.
    let callback = format!("http://localhost:{port}{CALLBACK_PATH}");
    let parameters = [
        ("callback_url", callback.as_str()),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
        ("key_label", "Parley"),
    ];
    Url::parse_with_params(AUTH_URL, parameters)
        .expect("constant URL")
        .into()
}

/// The code from `/callback?code=…&state=…` if the state is ours, else the page
/// to answer with.
fn parse_callback(target: &str, state: &str) -> Result<String, &'static str> {
    let url = Url::parse("http://localhost").and_then(|base| base.join(target));
    let url = url.map_err(|_| NOT_FOUND_PAGE)?;
    if url.path() != CALLBACK_PATH {
        return Err(NOT_FOUND_PAGE);
    }
    let query = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    // `OpenRouter` leaves out the state if the user declines, so anyone could
    // have sent this: keep waiting.
    let code = query("code")
        .filter(|code| !code.is_empty())
        .ok_or(DECLINED_PAGE)?;
    if query("state").as_deref() != Some(state) {
        return Err(NOT_FOUND_PAGE);
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    #[test]
    fn challenge_matches_the_rfc_example() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn verifiers_are_random_and_long_enough() {
        let token = random_token().unwrap();
        assert_eq!(token.len(), 86);
        assert_ne!(token, random_token().unwrap());
    }

    #[test]
    fn auth_url_has_all_parameters() {
        assert_eq!(
            auth_url(5000, "ch", "st"),
            "https://openrouter.ai/auth?callback_url=http%3A%2F%2Flocalhost%3A5000%2Fcallback\
             &code_challenge=ch&code_challenge_method=S256&state=st&key_label=Parley"
        );
    }

    #[test]
    fn callback_needs_path_state_and_code() {
        for (target, expected) in [
            ("/callback?code=c%2B1&state=st", Ok("c+1")),
            ("/callback?state=st&code=c", Ok("c")),
            ("/callback?code=c&state=other", Err(NOT_FOUND_PAGE)),
            ("/callback?code=c", Err(NOT_FOUND_PAGE)),
            ("/callback?error=access_denied", Err(DECLINED_PAGE)),
            ("/callback?state=st", Err(DECLINED_PAGE)),
            ("/callback?code=&state=st", Err(DECLINED_PAGE)),
            ("/favicon.ico?code=c&state=st", Err(NOT_FOUND_PAGE)),
            ("*", Err(NOT_FOUND_PAGE)),
        ] {
            let code = parse_callback(target, "st");
            assert_eq!(code.as_deref().map_err(|page| *page), expected, "{target}");
        }
    }

    async fn sign_in(server: &MockServer) -> SignIn {
        SignIn {
            keys_url: format!("{}/auth/keys", server.uri()),
            ..SignIn::start().await.unwrap()
        }
    }

    async fn exchange(response: ResponseTemplate) -> Result<ApiKey, SignInError> {
        let server = MockServer::start().await;
        let sign_in = sign_in(&server).await;
        Mock::given(method("POST"))
            .and(path("/auth/keys"))
            .and(body_partial_json(json!({
                "code": "c-1",
                "code_verifier": sign_in.verifier.expose(),
                "code_challenge_method": "S256",
            })))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let port = sign_in.loopback.port();
        let state = sign_in.state.clone();
        let browser = async {
            for (state, status) in [("wrong", 404), (&*state, 200)] {
                let url = format!("http://127.0.0.1:{port}/callback?code=c-1&state={state}");
                assert_eq!(reqwest::get(url).await.unwrap().status(), status);
            }
        };
        let shared = Shared::default();
        tokio::join!(sign_in.finish(&shared), browser).0
    }

    #[tokio::test]
    async fn code_is_exchanged_for_a_key() {
        let key = exchange(ResponseTemplate::new(200).set_body_json(json!({"key": "k-1"}))).await;
        assert_eq!(key, Ok(Redacted::new("k-1".to_owned())));
    }

    #[tokio::test]
    async fn refused_exchange() {
        let refused = exchange(ResponseTemplate::new(403)).await;
        assert_eq!(refused, Err(SignInError::Rejected));
        let failed = exchange(ResponseTemplate::new(500)).await;
        assert_eq!(failed, Err(SignInError::Failed));
        let no_key = exchange(ResponseTemplate::new(200).set_body_json(json!({}))).await;
        assert_eq!(no_key, Err(SignInError::Failed));
    }

    #[tokio::test]
    async fn wrong_state_keeps_waiting_until_the_timeout() {
        let server = MockServer::start().await;
        let sign_in = SignIn {
            timeout: Duration::from_millis(300),
            ..sign_in(&server).await
        };
        let port = sign_in.loopback.port();
        let shared = Shared::default();
        let url = format!("http://127.0.0.1:{port}/callback?code=c-1&state=wrong");
        let (result, response) = tokio::join!(sign_in.finish(&shared), reqwest::get(url));
        assert_eq!(result, Err(SignInError::TimedOut));
        assert_eq!(response.unwrap().status(), 404);
        assert_eq!(server.received_requests().await.unwrap().len(), 0);
    }
}
