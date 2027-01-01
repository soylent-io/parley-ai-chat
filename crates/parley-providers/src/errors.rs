//! genai and HTTP failures → [`ProviderError`]. Pure.
//!
//! genai's error `Display` can contain request payloads: it is never logged or
//! shown.

use std::error::Error as StdError;
use std::time::{Duration, SystemTime};

use genai::webc::StreamTimeout;
use parley_core::endpoint::PresetId;
use parley_core::llm::{
    ApiKey, BlockedPart, ErrorKind, NetworkError, ProviderError, Quota, ResetHint,
};
use reqwest::header::HeaderMap;
use serde_json::Value;

/// Longest wait worth retrying after.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(30);
/// An `OpenRouter` limit that resets later than this is the daily one.
/// A later reset is not that of a per-minute limit, even if the clocks differ.
const PER_MINUTE: Duration = Duration::from_mins(5);
const MAX_MESSAGE_CHARS: usize = 300;

/// A classified failure of one attempt.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Failure {
    pub error: ProviderError,
    /// The server asked not to repeat the request, or began to answer it.
    pub no_retry: bool,
    /// For support at the provider; only logged.
    pub request_id: Option<Box<str>>,
}

impl From<ErrorKind> for Failure {
    fn from(kind: ErrorKind) -> Self {
        ProviderError::from(kind).into()
    }
}

impl From<ProviderError> for Failure {
    fn from(error: ProviderError) -> Self {
        Self {
            error,
            no_retry: false,
            request_id: None,
        }
    }
}

impl Failure {
    pub(crate) fn network(error: NetworkError) -> Self {
        ErrorKind::Network(error).into()
    }

    /// Whether another attempt may succeed soon.
    pub(crate) fn is_retryable(&self) -> bool {
        let transient = matches!(
            self.error.kind,
            ErrorKind::RateLimited
                | ErrorKind::Overloaded
                | ErrorKind::Server
                | ErrorKind::Network(NetworkError::Connect | NetworkError::Dns)
        );
        let soon = self.error.retry_after.is_none_or(|w| w <= MAX_RETRY_WAIT);
        transient && soon && !self.no_retry
    }

    /// The error with a short message that does not quote the key.
    pub(crate) fn presentable(mut self, key: Option<&ApiKey>) -> ProviderError {
        if let Some(message) = &mut self.error.provider_message {
            // Before shortening, which could cut the key in two.
            if let Some(key) = key.filter(|key| !key.expose().is_empty()) {
                *message = message.replace(key.expose(), "***");
            }
            *message = shortened(message);
        }
        self.error
    }
}

/// A Gemini chunk without candidates, which genai reports as an error.
pub(crate) fn is_empty_chunk(error: &genai::Error, preset: PresetId) -> bool {
    matches!(error, genai::Error::ChatResponse { body, .. }
        if preset == PresetId::Gemini && body.get("error").is_none())
}

/// An error from genai's chat stream.
pub(crate) fn classify(error: &genai::Error, preset: PresetId, now: SystemTime) -> Failure {
    use genai::Error;
    match error {
        Error::WebStream { error, .. } => match error.downcast_ref::<Error>() {
            Some(inner) => classify(inner, preset, now),
            None => classify_transport(error.as_ref()),
        },
        Error::HttpError {
            status,
            body,
            headers,
            ..
        } => classify_response(preset, Some(status.as_u16()), Some(headers), body, now),
        // `NoteFrame` may know why.
        _ if is_empty_chunk(error, preset) => ErrorKind::Protocol.into(),
        // Sent within a successful response.
        Error::ChatResponse { body, .. } => {
            classify_response(preset, None, None, &body.to_string(), now)
        }
        // One JSON object instead of a stream.
        Error::StreamResponseNotSse { body, .. } => match serde_json::from_str::<Value>(body) {
            Ok(value) if value.get("error").is_some_and(|e| !e.is_null()) => {
                classify_response(preset, None, None, body, now)
            }
            _ => ErrorKind::Protocol.into(),
        },
        Error::WebModelCall { webc_error, .. } | Error::WebAdapterCall { webc_error, .. } => {
            match webc_error {
                genai::webc::Error::Reqwest(error) => classify_transport(error),
                _ => ErrorKind::Protocol.into(),
            }
        }
        Error::RequiresApiKey { .. } | Error::Resolver { .. } => ErrorKind::Auth.into(),
        Error::MessageContentTypeNotSupported { .. } => ErrorKind::Unsupported.into(),
        _ => ErrorKind::Protocol.into(),
    }
}

/// An error without a response.
pub(crate) fn classify_transport(error: &(dyn StdError + 'static)) -> Failure {
    let chain = std::iter::successors(Some(error), |e| (*e).source());
    let mut kind = None;
    let mut text = String::new();
    for error in chain {
        if error.is::<StreamTimeout>() {
            return Failure::network(NetworkError::Timeout);
        }
        if let Some(error) = error.downcast_ref::<reqwest::Error>() {
            // The request could not be built, e.g. a key with a line break.
            if error.is_builder() {
                return ErrorKind::InvalidRequest.into();
            }
            // A connection that times out is both.
            if error.is_timeout() && !error.is_connect() {
                return Failure::network(NetworkError::Timeout);
            }
            kind = Some(if error.is_dns() {
                NetworkError::Dns
            } else if error.is_connect() || error.is_request() {
                // Also a connection lost before any answer.
                NetworkError::Connect
            } else {
                NetworkError::Closed
            });
            // Only the causes count: this text has the URL.
            text.clear();
            continue;
        }
        text.push_str(&error.to_string().to_lowercase());
        text.push('\n');
    }
    match kind {
        Some(NetworkError::Connect) => Failure::network(connect_error(&text)),
        Some(kind) => Failure::network(kind),
        None => ErrorKind::Protocol.into(),
    }
}

/// reqwest reports TLS failures only in the text of the causes.
fn connect_error(text: &str) -> NetworkError {
    if [
        "certificate",
        "tls",
        "handshake",
        // No TLS at the other end.
        "corrupt message",
        "fatal alert",
        "peer is incompatible",
    ]
    .iter()
    .any(|word| text.contains(word))
    {
        NetworkError::Tls
    } else {
        NetworkError::Connect
    }
}

/// An error response, or with `status: None` an error reported within a
/// successful response.
pub(crate) fn classify_response(
    preset: PresetId,
    status: Option<u16>,
    headers: Option<&HeaderMap>,
    body: &str,
    now: SystemTime,
) -> Failure {
    let body = Body::parse(body);
    let status = status.or(body.status);
    let mut retry_after = headers
        .and_then(|h| retry_after(h, now))
        .or_else(|| body.retry_delay());
    let mut resets_at = None;

    let kind = match status {
        _ if body.is_context_length() && !matches!(status, Some(401..=404 | 429)) => {
            ErrorKind::ContextTooLong
        }
        Some(401) => ErrorKind::Auth,
        Some(400) if body.names_wrong_key() => ErrorKind::Auth,
        Some(400) if body.google_status == "FAILED_PRECONDITION" => ErrorKind::Permission,
        // OpenRouter: spending in flight, not the balance.
        Some(402) if retry_after.is_some() => ErrorKind::RateLimited,
        Some(402) => ErrorKind::Quota(Quota::Balance),
        Some(400 | 429) if preset == PresetId::Anthropic && body.names_spend_limit() => {
            ErrorKind::Quota(Quota::Balance)
        }
        // OpenRouter's moderation.
        Some(403) if body.flagged.is_some() => ErrorKind::Blocked {
            part: BlockedPart::Prompt,
            reason: body.flagged,
        },
        Some(403) => ErrorKind::Permission,
        Some(413) if body.names_token_rate() => ErrorKind::TooLargeForLimit,
        Some(413) if preset == PresetId::Anthropic => ErrorKind::ContextTooLong,
        // OpenRouter: the account's privacy settings exclude every provider.
        Some(400..=499) if body.names_data_policy() => ErrorKind::Permission,
        Some(404) if body.mentions(&["model"]) => ErrorKind::ModelNotFound,
        Some(400..=499) if body.is_model_not_found() => ErrorKind::ModelNotFound,
        // OpenAI: no credit.
        Some(429) if body.code.contains("insufficient_quota") => ErrorKind::Quota(Quota::Balance),
        Some(429) if preset == PresetId::Gemini && body.has_zero_limit() => ErrorKind::Permission,
        Some(429) => {
            let reset = headers
                .filter(|_| preset == PresetId::OpenRouter)
                .and_then(epoch_reset)
                .or(body.reset);
            let wait = reset.and_then(|at| at.duration_since(now).ok());
            if body.has_daily_quota() {
                resets_at = Some(ResetHint::PacificMidnight);
                ErrorKind::Quota(Quota::Daily)
            } else if body.names_free_daily_limit() || wait.is_some_and(|w| w > PER_MINUTE) {
                resets_at = reset.map(ResetHint::At);
                ErrorKind::Quota(Quota::Daily)
            } else {
                retry_after = retry_after.or(wait);
                ErrorKind::RateLimited
            }
        }
        // 498: Groq's flex tier, 529: Anthropic-style overload.
        Some(498 | 503 | 529) => ErrorKind::Overloaded,
        Some(408 | 500..) | None => ErrorKind::Server,
        Some(400..=499) => ErrorKind::InvalidRequest,
        // Redirects are not followed.
        Some(_) => ErrorKind::Protocol,
    };

    let asked_not_to = headers
        .and_then(|h| h.get("x-should-retry"))
        .is_some_and(|v| v == "false");
    // Without a wait the limit is not one that passes soon.
    let is_anthropic_cap =
        preset == PresetId::Anthropic && status == Some(429) && retry_after.is_none();
    Failure {
        error: ProviderError {
            kind,
            provider_message: body.message,
            status,
            retry_after,
            resets_at,
        },
        no_retry: asked_not_to || is_anthropic_cap,
        request_id: headers
            .and_then(|h| header(h, "request-id"))
            .map(Into::into),
    }
}

/// What the providers' error bodies have in common.
#[derive(Default)]
struct Body {
    message: Option<String>,
    /// HTTP status given in the body.
    status: Option<u16>,
    /// `OpenAI` error code or type, e.g. `rate_limit_exceeded`.
    code: String,
    /// Google RPC status, e.g. `RESOURCE_EXHAUSTED`.
    google_status: String,
    /// `OpenRouter`: why the prompt was refused, from `metadata.reasons`.
    flagged: Option<String>,
    /// `OpenRouter` repeats its rate-limit headers in `metadata.headers`.
    reset: Option<SystemTime>,
    /// Google error details.
    details: Vec<Value>,
}

impl Body {
    /// Google: `{"error": {code, message, status, details}}`, also as the only
    /// element of an array. OpenAI-compatible: `{"error": {message, type, code,
    /// metadata}}`. Anthropic: `{"type": "error", "error": {type, message,
    /// details: {error_code}}}`. Ollama: `{"error": "text"}`. genai may have removed the
    /// outer object. Anything else is taken as text.
    fn parse(body: &str) -> Self {
        let mut value: Value = match serde_json::from_str(body) {
            Ok(value) => value,
            // An HTML page is of no use to the user.
            Err(_) if body.trim_start().starts_with('<') => return Self::default(),
            Err(_) => {
                return Self {
                    message: trimmed(body),
                    ..Self::default()
                };
            }
        };
        if let Some(first) = value.get_mut(0) {
            value = first.take();
        }
        if let Some(error) = value.get_mut("error") {
            value = error.take();
        }
        if let Value::String(text) = &value {
            return Self {
                message: trimmed(text),
                ..Self::default()
            };
        }

        let string = |key| value.get(key).and_then(Value::as_str).unwrap_or_default();
        let detail = value.pointer("/details/error_code");
        let detail = detail.and_then(Value::as_str).unwrap_or_default();
        let code = [string("code"), string("type"), detail].join(" ");
        let numeric = [value.get("code"), value.get("status_code")]
            .into_iter()
            .flatten()
            .find_map(|code| match code {
                Value::String(code) => code.parse().ok(),
                code => code.as_u64()?.try_into().ok(),
            });
        let mut message = string("message").to_owned();
        // OpenRouter puts the upstream provider's words here.
        if let Some(raw) = value.pointer("/metadata/raw").and_then(Value::as_str) {
            message = format!("{message}: {raw}");
        }
        Self {
            message: trimmed(&message),
            flagged: value
                .pointer("/metadata/reasons")
                .and_then(Value::as_array)
                .map(|reasons| reasons.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                .map(|reasons| reasons.join(", ")),
            reset: value
                .pointer("/metadata/headers/X-RateLimit-Reset")
                .and_then(Value::as_str)
                .and_then(epoch_ms),
            status: numeric.or_else(|| status_of_code(&code)),
            code,
            google_status: string("status").to_owned(),
            details: value
                .get("details")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        }
    }

    fn text(&self) -> String {
        self.message.as_deref().unwrap_or_default().to_lowercase()
    }

    fn mentions(&self, words: &[&str]) -> bool {
        let text = self.text();
        words.iter().any(|word| text.contains(word))
    }

    fn is_context_length(&self) -> bool {
        self.code.contains("context_length_exceeded")
            || self.mentions(&[
                "context length",
                "context window",
                "maximum context",
                "input token count",
                "exceeds the available context size",
                "prompt is too long",
                // Together with `max_tokens`.
                "exceed context limit",
            ])
    }

    fn is_model_not_found(&self) -> bool {
        self.code.contains("model_not_found")
            || self.mentions(&["no endpoints found", "is not a valid model id"])
    }

    fn names_wrong_key(&self) -> bool {
        self.has_reason("API_KEY_INVALID")
            || self.code.contains("invalid_api_key")
            || self.mentions(&["incorrect api key", "invalid api key"])
    }

    /// Anthropic: no credit, or a monthly limit of the account or the user.
    fn names_spend_limit(&self) -> bool {
        self.code.contains("spend_limit_reached")
            || self.mentions(&["credit balance is too low", "api usage limits"])
    }

    fn names_data_policy(&self) -> bool {
        self.mentions(&["your data policy", "guardrail restrictions"])
    }

    /// Groq names the exceeded limit, e.g. `tokens per minute (TPM)`.
    fn names_token_rate(&self) -> bool {
        self.mentions(&["tokens per minute", "(tpm)"])
    }

    fn names_free_daily_limit(&self) -> bool {
        self.mentions(&["free-models-per-day"])
    }

    fn details(&self, kind: &str) -> impl Iterator<Item = &Value> {
        self.details.iter().filter(move |detail| {
            detail
                .get("@type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.ends_with(kind))
        })
    }

    fn has_reason(&self, reason: &str) -> bool {
        self.details("google.rpc.ErrorInfo")
            .any(|info| info.get("reason").is_some_and(|r| r == reason))
    }

    /// Gemini names the exceeded quota, e.g.
    /// `GenerateRequestsPerDayPerProjectPerModel-FreeTier`.
    fn has_daily_quota(&self) -> bool {
        self.details("google.rpc.QuotaFailure")
            .filter_map(|failure| failure.get("violations")?.as_array())
            .flatten()
            .filter_map(|violation| violation.get("quotaId")?.as_str())
            .any(|id| id.contains("PerDay"))
    }

    /// Gemini: the free tier does not include the model at all.
    fn has_zero_limit(&self) -> bool {
        self.mentions(&["limit: 0,", "limit: 0\n"]) || self.text().ends_with("limit: 0")
    }

    fn retry_delay(&self) -> Option<Duration> {
        self.details("google.rpc.RetryInfo")
            .find_map(|info| info.get("retryDelay")?.as_str())
            .and_then(|delay| seconds(delay.strip_suffix('s')?))
    }
}

/// For errors within a successful response that have no numeric code.
fn status_of_code(code: &str) -> Option<u16> {
    [
        ("rate_limit", 429),
        ("model_not_found", 404),
        ("not_found_error", 404),
        ("permission", 403),
        ("overloaded", 503),
        ("authentication", 401),
        ("invalid_api_key", 401),
        ("insufficient_quota", 402),
        ("billing_error", 402),
        ("request_too_large", 413),
        ("invalid_request", 400),
    ]
    .into_iter()
    .find(|(word, _)| code.contains(word))
    .map(|(_, status)| status)
}

fn trimmed(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn shortened(text: &str) -> String {
    let mut short: String = text.chars().take(MAX_MESSAGE_CHARS).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    short
}

fn seconds(text: &str) -> Option<Duration> {
    Duration::try_from_secs_f64(text.trim().parse().ok()?).ok()
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    if let Some(ms) = header(headers, "retry-after-ms").and_then(seconds) {
        return Some(ms / 1000);
    }
    let value = header(headers, "retry-after")?;
    seconds(value).or_else(|| {
        let date = httpdate::parse_http_date(value).ok()?;
        Some(date.duration_since(now).unwrap_or_default())
    })
}

fn epoch_reset(headers: &HeaderMap) -> Option<SystemTime> {
    header(headers, "x-ratelimit-reset").and_then(epoch_ms)
}

/// `OpenRouter`: milliseconds since the Unix epoch.
fn epoch_ms(text: &str) -> Option<SystemTime> {
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(text.trim().parse().ok()?))
}

/// A reply or prompt stopped by a content filter.
pub(crate) fn blocked(part: BlockedPart, reason: &str) -> Failure {
    ErrorKind::Blocked {
        part,
        reason: Some(reason.to_owned()).filter(|r| !r.is_empty()),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderName, HeaderValue};

    use super::*;
    use PresetId::{Custom, Gemini, Groq, Ollama, OpenRouter};

    const NOW: SystemTime = SystemTime::UNIX_EPOCH;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(k, v)| (HeaderName::from_static(k), HeaderValue::from_static(v)))
            .collect()
    }

    fn respond(
        preset: PresetId,
        status: u16,
        pairs: &[(&'static str, &'static str)],
        body: &str,
    ) -> Failure {
        classify_response(preset, Some(status), Some(&headers(pairs)), body, NOW)
    }

    #[test]
    fn anthropic_errors_within_a_reply() {
        for (code, kind) in [
            ("overloaded_error", ErrorKind::Overloaded),
            ("rate_limit_error", ErrorKind::RateLimited),
            ("billing_error", ErrorKind::Quota(Quota::Balance)),
            ("request_too_large", ErrorKind::ContextTooLong),
            ("not_found_error", ErrorKind::ModelNotFound),
            ("api_error", ErrorKind::Server),
            ("timeout_error", ErrorKind::Server),
            ("new_error", ErrorKind::Server),
        ] {
            let body =
                format!(r#"{{"type":"error","error":{{"type":"{code}","message":"model: m"}}}}"#);
            let failure = classify_response(PresetId::Anthropic, None, None, &body, NOW);
            assert_eq!(failure.error.kind, kind, "{code}");
        }
    }

    #[test]
    fn anthropic_spend_limits() {
        for code in [
            "enforced_spend_limit_reached",
            "contract_spend_limit_reached",
        ] {
            let body = format!(
                r#"{{"error":{{"type":"rate_limit_error","message":"m","details":{{"error_code":"{code}"}}}}}}"#
            );
            let failure = respond(PresetId::Anthropic, 429, &[], &body);
            assert_eq!(
                failure.error.kind,
                ErrorKind::Quota(Quota::Balance),
                "{code}"
            );
        }
    }

    #[test]
    fn request_id_is_kept_for_the_log() {
        let pairs = [("request-id", "req_1")];
        let failure = respond(PresetId::Anthropic, 500, &pairs, "{}");
        assert_eq!(failure.request_id.as_deref(), Some("req_1"));
        assert_eq!(respond(Groq, 500, &[], "{}").request_id, None);
    }

    #[test]
    fn kinds_by_status_and_body() {
        use ErrorKind as K;
        let error = |message: &str| format!("{{\"error\": {{\"message\": \"{message}\"}}}}");
        for (preset, status, body, expected) in [
            (Groq, 401, fixture!("groq/401.json"), K::Auth),
            (OpenRouter, 401, fixture!("openrouter/401.json"), K::Auth),
            (
                Gemini,
                400,
                fixture!("gemini/400_api_key_invalid.json"),
                K::Auth,
            ),
            (
                Gemini,
                400,
                fixture!("gemini/400_region.json"),
                K::Permission,
            ),
            (Gemini, 403, "", K::Permission),
            (
                OpenRouter,
                402,
                fixture!("openrouter/402.json"),
                K::Quota(Quota::Balance),
            ),
            (
                Gemini,
                429,
                fixture!("gemini/429_per_day.json"),
                K::Quota(Quota::Daily),
            ),
            (
                Gemini,
                429,
                fixture!("gemini/429_per_minute.json"),
                K::RateLimited,
            ),
            (Groq, 429, fixture!("groq/429.json"), K::RateLimited),
            (Gemini, 503, fixture!("gemini/503.json"), K::Overloaded),
            (Groq, 498, "", K::Overloaded),
            (Custom, 529, "", K::Overloaded),
            (
                Groq,
                413,
                fixture!("groq/413_tpm.json"),
                K::TooLargeForLimit,
            ),
            (
                Groq,
                413,
                &error("Request Entity Too Large"),
                K::InvalidRequest,
            ),
            (
                Groq,
                400,
                &error("Please reduce the length: maximum context length is 131072"),
                K::ContextTooLong,
            ),
            (
                Gemini,
                400,
                &error("The input token count (1200000) exceeds the maximum number of tokens"),
                K::ContextTooLong,
            ),
            (Ollama, 404, fixture!("ollama/404.json"), K::ModelNotFound),
            (
                OpenRouter,
                400,
                &error("x/y is not a valid model ID"),
                K::ModelNotFound,
            ),
            (
                OpenRouter,
                404,
                &error("No endpoints found for x/y"),
                K::ModelNotFound,
            ),
            (Groq, 422, &error("bad"), K::InvalidRequest),
            (Gemini, 500, "", K::Server),
            (Gemini, 502, "<html>", K::Server),
            (Gemini, 504, "", K::Server),
            (OpenRouter, 408, "", K::Server),
            (Custom, 301, "", K::Protocol),
        ] {
            let failure = respond(preset, status, &[], body);
            assert_eq!(failure.error.kind, expected, "{preset:?} {status} {body}");
            assert_eq!(failure.error.status, Some(status));
        }
    }

    #[test]
    fn messages_are_read_leniently() {
        for (body, expected) in [
            (r#"{"error":{"message":"m"}}"#, Some("m")),
            (r#"[{"error":{"message":"m"}}]"#, Some("m")),
            (r#"{"message":"m"}"#, Some("m")),
            (r#"{"error":"m"}"#, Some("m")),
            (
                r#"{"error":{"message":"Provider returned error","metadata":{"raw":"busy"}}}"#,
                Some("Provider returned error: busy"),
            ),
            ("  plain text ", Some("plain text")),
            ("", None),
            ("{}", None),
            ("[]", None),
            ("<!DOCTYPE html><p>x", None),
        ] {
            assert_eq!(Body::parse(body).message.as_deref(), expected, "{body}");
        }
    }

    #[test]
    fn presentable_messages_are_short_and_hide_the_key() {
        let key = parley_core::Redacted::new("sk-1".to_owned());
        let present = |text: &str| {
            let error = ProviderError::from(ErrorKind::Auth).with_message(text);
            let error = Failure::from(error).presentable(Some(&key));
            error.provider_message.unwrap()
        };
        assert_eq!(present("bad key sk-1."), "bad key ***.");
        assert_eq!(present(&"x".repeat(400)), format!("{}…", "x".repeat(300)));
        // The key at the cut.
        let text = present(&format!("{}sk-1", "x".repeat(298)));
        assert!(!text.contains("sk"), "{text}");
    }

    #[test]
    fn waits() {
        let secs = |s| Some(Duration::from_secs(s));
        for (preset, pairs, body, expected) in [
            (Groq, vec![("retry-after", "20")], "", secs(20)),
            (
                Groq,
                vec![("retry-after", "2.5")],
                "",
                Some(Duration::from_millis(2500)),
            ),
            (
                Groq,
                vec![("retry-after", "Thu, 01 Jan 1970 00:00:07 GMT")],
                "",
                secs(7),
            ),
            (
                Groq,
                vec![("retry-after", "9"), ("retry-after-ms", "1500")],
                "",
                Some(Duration::from_millis(1500)),
            ),
            (Groq, vec![("retry-after", "-1")], "", None),
            (Groq, vec![("retry-after", "soon")], "", None),
            (
                Gemini,
                vec![],
                fixture!("gemini/429_per_minute.json"),
                secs(5),
            ),
            (
                OpenRouter,
                vec![("x-ratelimit-reset", "45000")],
                "",
                secs(45),
            ),
            // Other providers use other units.
            (Groq, vec![("x-ratelimit-reset", "45000")], "", None),
        ] {
            let failure = respond(preset, 429, &pairs, body);
            assert_eq!(failure.error.kind, ErrorKind::RateLimited, "{pairs:?}");
            assert_eq!(failure.error.retry_after, expected, "{pairs:?}");
        }
    }

    #[test]
    fn daily_limits() {
        let gemini = respond(Gemini, 429, &[], fixture!("gemini/429_per_day.json"));
        assert_eq!(gemini.error.resets_at, Some(ResetHint::PacificMidnight));
        assert!(!gemini.is_retryable());

        let body = fixture!("openrouter/429.json");
        let openrouter = respond(OpenRouter, 429, &[("x-ratelimit-reset", "3600000")], body);
        assert_eq!(openrouter.error.kind, ErrorKind::Quota(Quota::Daily));
        assert_eq!(
            openrouter.error.resets_at,
            Some(ResetHint::At(NOW + Duration::from_secs(3600)))
        );

        let body = r#"{"error":{"code":"insufficient_quota","message":"m"}}"#;
        let balance = respond(Custom, 429, &[], body);
        assert_eq!(balance.error.kind, ErrorKind::Quota(Quota::Balance));

        let body = r#"{"error":{"code":404,"message":"No endpoints found matching your data policy (Free model publication)."}}"#;
        let refused = respond(OpenRouter, 404, &[], body);
        assert_eq!(refused.error.kind, ErrorKind::Permission);

        let body = r#"{"error":{"message":"Quota exceeded for metric: x, limit: 0, model: m"}}"#;
        let excluded = respond(Gemini, 429, &[], body);
        assert_eq!(excluded.error.kind, ErrorKind::Permission);

        let body = r#"{"error":{"code":"401","message":"bad key"}}"#;
        let auth = classify_response(Custom, None, None, body, NOW);
        assert_eq!(auth.error.kind, ErrorKind::Auth);

        let body = r#"{"error":{"code":"model_not_found","message":"no such model"}}"#;
        let unknown = classify_response(Custom, None, None, body, NOW);
        assert_eq!(unknown.error.kind, ErrorKind::ModelNotFound);

        let refused = respond(
            Custom,
            400,
            &[],
            r#"{"error":"Incorrect API key provided: x"}"#,
        );
        assert_eq!(refused.error.kind, ErrorKind::Auth);

        let wrong_path = respond(Custom, 404, &[], r#"{"detail":"Not Found"}"#);
        assert_eq!(wrong_path.error.kind, ErrorKind::InvalidRequest);

        let body = r#"{"error":{"code":403,"message":"flagged","metadata":{"reasons":["violence","hate"],"flagged_input":"x"}}}"#;
        let flagged = respond(OpenRouter, 403, &[], body).error;
        let reason = Some("violence, hate".to_owned());
        let part = BlockedPart::Prompt;
        assert_eq!(flagged.kind, ErrorKind::Blocked { part, reason });

        // A per-minute limit seen from a slow clock.
        let minute = respond(OpenRouter, 429, &[("x-ratelimit-reset", "63000")], "");
        assert_eq!(minute.error.kind, ErrorKind::RateLimited);

        // The reset may be only in the body.
        let body = r#"{"error":{"metadata":{"headers":{"X-RateLimit-Reset":"3600000"}}}}"#;
        let failure = respond(OpenRouter, 429, &[], body);
        assert_eq!(failure.error.resets_at, openrouter.error.resets_at);

        // Named by the message, close to the reset.
        let body = r#"{"error":{"message":"Rate limit exceeded: free-models-per-day","code":429}}"#;
        let late = respond(OpenRouter, 429, &[("x-ratelimit-reset", "30000")], body);
        assert_eq!(late.error.kind, ErrorKind::Quota(Quota::Daily));
        assert!(late.error.resets_at.is_some());
    }

    #[test]
    fn spending_in_flight_is_a_rate_limit() {
        let failure = respond(OpenRouter, 402, &[("retry-after", "3")], "");
        assert_eq!(failure.error.kind, ErrorKind::RateLimited);
    }

    #[test]
    fn errors_within_a_successful_response() {
        for (body, kind) in [
            (
                r#"{"code":502,"message":"Provider disconnected"}"#,
                ErrorKind::Server,
            ),
            (
                r#"{"code":429,"message":"slow down"}"#,
                ErrorKind::RateLimited,
            ),
            (
                r#"{"message":"m","type":"overloaded_error"}"#,
                ErrorKind::Overloaded,
            ),
            (
                r#"{"message":"m","type":"invalid_request_error","code":null}"#,
                ErrorKind::InvalidRequest,
            ),
            (r#"{"error":"model runner has stopped"}"#, ErrorKind::Server),
        ] {
            let failure = classify_response(Custom, None, None, body, NOW);
            assert_eq!(failure.error.kind, kind, "{body}");
        }
    }

    #[test]
    fn retryable_failures() {
        let network = |e| Failure::network(e).is_retryable();
        assert!(network(NetworkError::Connect) && network(NetworkError::Dns));
        assert!(!network(NetworkError::Tls) && !network(NetworkError::Timeout));
        assert!(!network(NetworkError::Closed));
        for (status, pairs, expected) in [
            (429, vec![], true),
            (429, vec![("retry-after", "30")], true),
            (429, vec![("retry-after", "31")], false),
            (429, vec![("x-should-retry", "false")], false),
            (503, vec![], true),
            (500, vec![], true),
            (503, vec![("retry-after", "120")], false),
            (402, vec![], false),
            (400, vec![], false),
            (404, vec![], false),
        ] {
            assert_eq!(
                respond(Groq, status, &pairs, "").is_retryable(),
                expected,
                "{status} {pairs:?}"
            );
        }
    }

    #[test]
    fn genai_errors_without_a_response() {
        let model_iden =
            || genai::ModelIden::new(genai::adapter::AdapterKind::OpenAI, "m".to_owned());
        let web = |error: genai::BoxError| genai::Error::WebStream {
            model_iden: model_iden(),
            cause: String::new(),
            error,
        };
        for (error, expected) in [
            (
                web(Box::new(StreamTimeout::Read)),
                ErrorKind::Network(NetworkError::Timeout),
            ),
            (
                web(Box::new(StreamTimeout::Headers)),
                ErrorKind::Network(NetworkError::Timeout),
            ),
            (web("odd".into()), ErrorKind::Protocol),
            (
                genai::Error::RequiresApiKey {
                    model_iden: model_iden(),
                },
                ErrorKind::Auth,
            ),
            (
                genai::Error::MessageContentTypeNotSupported {
                    model_iden: model_iden(),
                    cause: "",
                },
                ErrorKind::Unsupported,
            ),
            (
                genai::Error::NoChatResponse {
                    model_iden: model_iden(),
                },
                ErrorKind::Protocol,
            ),
        ] {
            assert_eq!(classify(&error, Custom, NOW).error.kind, expected);
        }
    }

    #[tokio::test]
    async fn connection_lost_before_an_answer_is_retried() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        // "tls" in the URL says nothing about the error.
        let url = format!("http://{}/tls", listener.local_addr().unwrap());
        let server = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            let _ = tokio::io::AsyncReadExt::read(&mut stream, &mut request).await;
        };
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let (response, ()) = tokio::join!(client.get(url).send(), server);
        let failure = classify_transport(&response.unwrap_err());
        assert_eq!(failure, Failure::network(NetworkError::Connect));
        assert!(failure.is_retryable());
    }

    #[test]
    fn connect_errors_by_cause() {
        for (text, expected) in [
            (
                "client error (connect)\ninvalid peer certificate: expired",
                NetworkError::Tls,
            ),
            (
                "client error (connect)\nreceived corrupt message of type invalidcontenttype",
                NetworkError::Tls,
            ),
            (
                "client error (connect)\ntcp connect error\nrefused",
                NetworkError::Connect,
            ),
        ] {
            assert_eq!(connect_error(text), expected);
        }
    }
}
