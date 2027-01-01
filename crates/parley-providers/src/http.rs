//! The hand-written GET and POST calls that genai has no equivalent for.

use std::time::{Duration, SystemTime};

use parley_core::endpoint::{PresetId, Protocol};
use parley_core::llm::{ApiKey, ErrorKind};
use reqwest::{RequestBuilder, Url};
use serde_json::Value;

use crate::anthropic;
use crate::errors::{Failure, classify_response, classify_transport};
use crate::preset::PresetInfo;

const TIMEOUT: Duration = Duration::from_secs(30);

/// Requests to one endpoint.
pub(crate) struct Api<'a> {
    pub http: &'a reqwest::Client,
    pub preset: &'static PresetInfo,
    /// Ends with `/`.
    pub base_url: &'a str,
    pub key: Option<&'a ApiKey>,
}

impl Api<'_> {
    /// A path below the base URL.
    fn url(&self, path: &str) -> Result<Url, Failure> {
        let url = Url::parse(self.base_url).and_then(|base| base.join(path));
        url.map_err(|_| ErrorKind::InvalidRequest.into())
    }

    pub(crate) async fn get(&self, path: &str) -> Result<Value, Failure> {
        self.send(self.http.get(self.url(path)?)).await
    }

    pub(crate) async fn post(&self, path: &str, body: &Value) -> Result<Value, Failure> {
        self.send(self.http.post(self.url(path)?).json(body)).await
    }

    async fn send(&self, request: RequestBuilder) -> Result<Value, Failure> {
        send(self.authorized(request), self.preset.id).await
    }

    fn authorized(&self, request: RequestBuilder) -> RequestBuilder {
        match self.key {
            None => request,
            Some(key) if self.preset.protocol == Protocol::Gemini => {
                request.header("x-goog-api-key", key.expose())
            }
            Some(key) if self.preset.protocol == Protocol::Anthropic => {
                request.header("x-api-key", key.expose()).header(
                    "anthropic-version",
                    anthropic::VERSION_OVERRIDE.unwrap_or(anthropic::VERSION),
                )
            }
            Some(key) => request.bearer_auth(key.expose()),
        }
    }
}

/// Sends the request and reads the JSON response.
pub(crate) async fn send(request: RequestBuilder, preset: PresetId) -> Result<Value, Failure> {
    let transport = |e: reqwest::Error| classify_transport(&e);
    let response = request.timeout(TIMEOUT).send().await.map_err(transport)?;
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.bytes().await.map_err(transport)?;
    if status.is_success() {
        return serde_json::from_slice(&body).map_err(|_| ErrorKind::Protocol.into());
    }
    let mut failure = classify_response(
        preset,
        Some(status.as_u16()),
        Some(&headers),
        &String::from_utf8_lossy(&body),
        SystemTime::now(),
    );
    // No model is involved: the path is wrong.
    if failure.error.kind == ErrorKind::ModelNotFound {
        failure.error.kind = ErrorKind::InvalidRequest;
    }
    Err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset::info;

    #[test]
    fn urls_are_below_the_base_url() {
        let http = reqwest::Client::new();
        let url = |base_url| {
            let api = Api {
                http: &http,
                preset: info(PresetId::OpenRouter),
                base_url,
                key: None,
            };
            api.url("models?offset=5")
        };
        assert_eq!(
            url("https://gateway.example/openrouter/v1/")
                .unwrap()
                .as_str(),
            "https://gateway.example/openrouter/v1/models?offset=5"
        );
        let error = url("not a url/").unwrap_err();
        assert_eq!(error.error.kind, ErrorKind::InvalidRequest);
    }
}
