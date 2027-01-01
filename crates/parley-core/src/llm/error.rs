//! Typed provider errors and their user-facing text.

use std::fmt;
use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::Redacted;
use crate::endpoint::{Endpoint, PresetId};

/// Why a request failed.
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderError {
    pub kind: ErrorKind,
    /// The provider's own words, for a detail line. Never log it: it may quote
    /// the request.
    pub provider_message: Option<String>,
    /// HTTP status, if there was a response.
    pub status: Option<u16>,
    /// How long the provider asks to wait.
    pub retry_after: Option<Duration>,
    /// When a [`Quota::Daily`] limit resets.
    pub resets_at: Option<ResetHint>,
}

impl fmt::Debug for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = self.provider_message.as_ref().map(Redacted::new);
        f.debug_struct("ProviderError")
            .field("kind", &self.kind)
            .field("provider_message", &message)
            .field("status", &self.status)
            .field("retry_after", &self.retry_after)
            .field("resets_at", &self.resets_at)
            .finish()
    }
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    /// Key missing or rejected.
    Auth,
    /// The key is valid but may not do this.
    Permission,
    Quota(Quota),
    RateLimited,
    Overloaded,
    ContextTooLong,
    /// The request alone exceeds a tokens-per-minute limit.
    TooLargeForLimit,
    ModelNotFound,
    /// Stopped by a content filter.
    Blocked {
        part: BlockedPart,
        /// The provider's code, e.g. `SAFETY`.
        reason: Option<String>,
    },
    InvalidRequest,
    /// The provider failed.
    Server,
    Network(NetworkError),
    /// The response was not understood.
    Protocol,
    /// This request cannot be expressed for the provider.
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quota {
    Balance,
    Daily,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockedPart {
    Prompt,
    Reply,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkError {
    Connect,
    Dns,
    Tls,
    Timeout,
    /// Closed before the end of the reply.
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetHint {
    /// Midnight in California (Gemini).
    PacificMidnight,
    At(SystemTime),
}

/// What a request was about, for [`ProviderError::user_message`].
#[derive(Debug, Clone, Copy)]
pub struct EndpointContext<'a> {
    pub endpoint: &'a Endpoint,
    /// Empty if none was chosen yet.
    pub model: &'a str,
}

impl<'a> EndpointContext<'a> {
    /// For a request that is not about a particular model.
    pub fn of(endpoint: &'a Endpoint) -> Self {
        Self {
            endpoint,
            model: endpoint.default_model.as_deref().unwrap_or_default(),
        }
    }
}

impl From<ErrorKind> for ProviderError {
    fn from(kind: ErrorKind) -> Self {
        Self {
            kind,
            provider_message: None,
            status: None,
            retry_after: None,
            resets_at: None,
        }
    }
}

impl ProviderError {
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.provider_message = Some(message.into());
        self
    }

    /// Nothing was sent because the endpoint's key is not stored.
    pub fn is_missing_key(&self) -> bool {
        self.kind == ErrorKind::Auth && self.status.is_none()
    }

    /// One or two short sentences for the user. `provider_message` is separate.
    pub fn user_message(&self, context: &EndpointContext) -> String {
        self.user_message_in(context, &TimeZone::system())
    }

    fn user_message_in(&self, context: &EndpointContext, tz: &TimeZone) -> String {
        let EndpointContext { endpoint, model } = *context;
        let name = &endpoint.name;
        let preset = endpoint.preset;
        match &self.kind {
            ErrorKind::Auth if !endpoint.needs_key => {
                format!("{name} requires you to sign in or to use an API key.")
            }
            ErrorKind::Auth if self.is_missing_key() => {
                format!("The API key for {name} is missing. Add it in Settings → Providers.")
            }
            ErrorKind::Auth => {
                format!("{name} rejected the API key. Check it in Settings → Providers.")
            }
            // The only 400 that is about permission: `FAILED_PRECONDITION`.
            ErrorKind::Permission if preset == PresetId::Gemini && self.status == Some(400) => {
                format!("{name}'s free tier is not available in your region.")
            }
            ErrorKind::Permission if !endpoint.needs_key => {
                format!("{name} does not allow this request.")
            }
            ErrorKind::Permission => {
                format!("{name} does not allow this request with your API key.")
            }
            ErrorKind::Quota(Quota::Balance) if preset == PresetId::OpenRouter => format!(
                "Your {name} balance is too low; a negative balance blocks free models too."
            ),
            // Also a spend limit that the user set.
            ErrorKind::Quota(Quota::Balance) if preset == PresetId::Anthropic => {
                format!("Your {name} account has no credit left or reached its spend limit.")
            }
            ErrorKind::Quota(Quota::Balance) => {
                format!("Your {name} account has no credit left.")
            }
            ErrorKind::Quota(Quota::Daily) => self.daily_limit(context, tz),
            ErrorKind::RateLimited => format!(
                "{name} is rate limiting requests; try again {}.",
                self.retry_after
                    .map_or_else(|| "in a moment".to_owned(), wait_text)
            ),
            ErrorKind::Overloaded if preset == PresetId::Anthropic => {
                format!("{name} is overloaded right now. Try again in a moment.")
            }
            ErrorKind::Overloaded => format!("{name} is overloaded; try again in a moment."),
            ErrorKind::ContextTooLong => {
                format!("This conversation is too long for {model} on {name}.")
            }
            ErrorKind::TooLargeForLimit => format!(
                "This conversation is larger than {name}'s per-minute token limit for {model}."
            ),
            ErrorKind::ModelNotFound if model.is_empty() => format!(
                "{name} does not list its models. Check the base URL, or enter a model id to verify."
            ),
            ErrorKind::ModelNotFound => format!("{name} has no model {model}."),
            ErrorKind::Blocked { part, reason } => {
                let what = match part {
                    BlockedPart::Prompt => "message",
                    BlockedPart::Reply => "reply",
                };
                let reason = reason
                    .as_ref()
                    .map_or_else(String::new, |r| format!(" ({r})"));
                format!("{name} blocked this {what}{reason}.")
            }
            ErrorKind::InvalidRequest if self.status == Some(404) => {
                format!("{name} does not have the requested address. Check the base URL.")
            }
            ErrorKind::InvalidRequest => format!("{name} did not accept the request."),
            ErrorKind::Server => format!("{name} had an internal error; try again later."),
            ErrorKind::Network(error) => network_message(*error, endpoint),
            ErrorKind::Protocol => format!("{name} sent a reply Parley does not understand."),
            ErrorKind::Unsupported => {
                format!("This conversation has content that cannot be sent to {model} on {name}.")
            }
        }
    }

    fn daily_limit(&self, context: &EndpointContext, tz: &TimeZone) -> String {
        let EndpointContext { endpoint, model } = *context;
        let what = if endpoint.preset == PresetId::OpenRouter {
            format!("Daily limit for free models reached on {}", endpoint.name)
        } else if model.is_empty() {
            format!("Daily free limit reached on {}", endpoint.name)
        } else {
            format!("Daily free limit reached for {model}")
        };
        let reset = match self.resets_at {
            Some(ResetHint::PacificMidnight) => Some("midnight Pacific time".to_owned()),
            Some(ResetHint::At(time)) => Timestamp::try_from(time).ok().map(|t| {
                t.to_zoned_datetime(tz.clone())
                    .strftime("%H:%M")
                    .to_string()
            }),
            None => None,
        };
        match reset {
            Some(reset) => format!("{what}; it resets at {reset}."),
            None => format!("{what}."),
        }
    }
}

fn network_message(error: NetworkError, endpoint: &Endpoint) -> String {
    let name = &endpoint.name;
    let url = without_credentials(endpoint.base_url.trim_end_matches('/'));
    match error {
        NetworkError::Connect => {
            let hint = match endpoint.preset {
                PresetId::Ollama => "Is Ollama running?",
                PresetId::Custom => "Is the server running?",
                _ => "Check your internet connection.",
            };
            format!("Cannot reach {name} at {url}. {hint}")
        }
        NetworkError::Dns => format!(
            "Cannot find the server of {name} at {url}. Check the base URL and your internet connection."
        ),
        NetworkError::Tls => format!("Cannot make a secure connection to {name} at {url}."),
        NetworkError::Timeout => format!("{name} did not answer in time."),
        NetworkError::Closed => {
            format!("The connection to {name} was closed before the reply was complete.")
        }
    }
}

/// `http://user:password@host/path?key=x` as `http://host/path`.
fn without_credentials(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or(url);
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = authority.rsplit('@').next().unwrap_or(authority);
    format!("{scheme}://{host}{path}")
}

fn wait_text(wait: Duration) -> String {
    let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    if secs < 120 {
        format!("in {secs} s")
    } else {
        format!("in {} min", secs.div_ceil(60))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_without_a_key_do_not_blame_it() {
        let endpoint = Endpoint {
            needs_key: false,
            ..endpoint(PresetId::Ollama, "Ollama", "http://localhost:11434")
        };
        let context = EndpointContext {
            endpoint: &endpoint,
            model: "m",
        };
        for (kind, expected) in [
            (
                ErrorKind::Auth,
                "Ollama requires you to sign in or to use an API key.",
            ),
            (ErrorKind::Permission, "Ollama does not allow this request."),
        ] {
            let error = ProviderError {
                status: Some(401),
                ..kind.into()
            };
            assert_eq!(error.user_message(&context), expected);
        }
    }

    #[test]
    fn debug_hides_the_providers_words() {
        let error = ProviderError::from(ErrorKind::Auth).with_message("secret");
        let text = format!("{error:?}");
        assert!(text.contains("Auth") && !text.contains("secret"), "{text}");
    }

    #[test]
    fn urls_are_shown_without_credentials() {
        for (url, expected) in [
            ("http://user:p@w@host:1/v1", "http://host:1/v1"),
            ("http://host/a@b", "http://host/a@b"),
            ("http://host/v1?key=k#f", "http://host/v1"),
            ("http://host", "http://host"),
            ("odd", "odd"),
        ] {
            assert_eq!(without_credentials(url), expected);
        }
    }
    use crate::endpoint::Protocol;

    fn endpoint(preset: PresetId, name: &str, base_url: &str) -> Endpoint {
        Endpoint {
            id: "id".into(),
            name: name.into(),
            protocol: Protocol::OpenAiCompatible,
            preset,
            base_url: base_url.into(),
            default_model: None,
            needs_key: true,
        }
    }

    fn message(error: &ProviderError, endpoint: &Endpoint, model: &str) -> String {
        let context = EndpointContext { endpoint, model };
        error.user_message_in(&context, &TimeZone::fixed(jiff::tz::offset(2)))
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "one table")]
    fn one_sentence_per_kind() {
        let gemini = endpoint(PresetId::Gemini, "Gemini", "https://example.com/v1beta/");
        let openrouter = endpoint(PresetId::OpenRouter, "OpenRouter", "https://o.example/");
        let groq = endpoint(PresetId::Groq, "Groq", "https://g.example/");
        let ollama = endpoint(PresetId::Ollama, "Ollama", "http://localhost:11434/");
        let custom = endpoint(PresetId::Custom, "LM Studio", "http://localhost:1234/v1");
        let anthropic = endpoint(PresetId::Anthropic, "Anthropic", "https://a.example");
        let error = ProviderError::from;
        let blocked = |part, reason: Option<&str>| {
            error(ErrorKind::Blocked {
                part,
                reason: reason.map(Into::into),
            })
        };
        let wait = |secs| ProviderError {
            retry_after: Some(Duration::from_secs(secs)),
            ..error(ErrorKind::RateLimited)
        };
        let daily = |resets_at| ProviderError {
            resets_at,
            ..error(ErrorKind::Quota(Quota::Daily))
        };
        let ten_utc = SystemTime::UNIX_EPOCH + Duration::from_hours(10);

        for (error, endpoint, expected) in [
            (
                error(ErrorKind::Auth),
                &gemini,
                "The API key for Gemini is missing. Add it in Settings → Providers.",
            ),
            (
                ProviderError {
                    status: Some(401),
                    ..error(ErrorKind::Auth)
                },
                &gemini,
                "Gemini rejected the API key. Check it in Settings → Providers.",
            ),
            (
                ProviderError {
                    status: Some(400),
                    ..error(ErrorKind::Permission)
                },
                &gemini,
                "Gemini's free tier is not available in your region.",
            ),
            (
                ProviderError {
                    status: Some(403),
                    ..error(ErrorKind::Permission)
                },
                &gemini,
                "Gemini does not allow this request with your API key.",
            ),
            (
                error(ErrorKind::Quota(Quota::Balance)),
                &openrouter,
                "Your OpenRouter balance is too low; a negative balance blocks free models too.",
            ),
            (
                error(ErrorKind::Quota(Quota::Balance)),
                &custom,
                "Your LM Studio account has no credit left.",
            ),
            (
                daily(Some(ResetHint::PacificMidnight)),
                &gemini,
                "Daily free limit reached for m-1; it resets at midnight Pacific time.",
            ),
            (
                daily(Some(ResetHint::At(ten_utc))),
                &openrouter,
                "Daily limit for free models reached on OpenRouter; it resets at 12:00.",
            ),
            (
                daily(None),
                &openrouter,
                "Daily limit for free models reached on OpenRouter.",
            ),
            (
                wait(20),
                &groq,
                "Groq is rate limiting requests; try again in 20 s.",
            ),
            (
                wait(119),
                &groq,
                "Groq is rate limiting requests; try again in 119 s.",
            ),
            (
                wait(430),
                &groq,
                "Groq is rate limiting requests; try again in 8 min.",
            ),
            (
                error(ErrorKind::RateLimited),
                &groq,
                "Groq is rate limiting requests; try again in a moment.",
            ),
            (
                error(ErrorKind::Overloaded),
                &gemini,
                "Gemini is overloaded; try again in a moment.",
            ),
            (
                error(ErrorKind::Overloaded),
                &anthropic,
                "Anthropic is overloaded right now. Try again in a moment.",
            ),
            (
                error(ErrorKind::Quota(Quota::Balance)),
                &anthropic,
                "Your Anthropic account has no credit left or reached its spend limit.",
            ),
            (
                error(ErrorKind::RateLimited),
                &anthropic,
                "Anthropic is rate limiting requests; try again in a moment.",
            ),
            (
                error(ErrorKind::ContextTooLong),
                &anthropic,
                "This conversation is too long for m-1 on Anthropic.",
            ),
            (
                error(ErrorKind::ContextTooLong),
                &groq,
                "This conversation is too long for m-1 on Groq.",
            ),
            (
                error(ErrorKind::TooLargeForLimit),
                &groq,
                "This conversation is larger than Groq's per-minute token limit for m-1.",
            ),
            (
                error(ErrorKind::ModelNotFound),
                &ollama,
                "Ollama has no model m-1.",
            ),
            (
                blocked(BlockedPart::Reply, Some("SAFETY")),
                &gemini,
                "Gemini blocked this reply (SAFETY).",
            ),
            (
                blocked(BlockedPart::Prompt, None),
                &gemini,
                "Gemini blocked this message.",
            ),
            (
                error(ErrorKind::InvalidRequest),
                &groq,
                "Groq did not accept the request.",
            ),
            (
                error(ErrorKind::Server),
                &groq,
                "Groq had an internal error; try again later.",
            ),
            (
                error(ErrorKind::Network(NetworkError::Connect)),
                &ollama,
                "Cannot reach Ollama at http://localhost:11434. Is Ollama running?",
            ),
            (
                error(ErrorKind::Network(NetworkError::Connect)),
                &custom,
                "Cannot reach LM Studio at http://localhost:1234/v1. Is the server running?",
            ),
            (
                error(ErrorKind::Network(NetworkError::Connect)),
                &groq,
                "Cannot reach Groq at https://g.example. Check your internet connection.",
            ),
            (
                error(ErrorKind::Network(NetworkError::Dns)),
                &groq,
                "Cannot find the server of Groq at https://g.example. \
                 Check the base URL and your internet connection.",
            ),
            (
                error(ErrorKind::Network(NetworkError::Tls)),
                &groq,
                "Cannot make a secure connection to Groq at https://g.example.",
            ),
            (
                error(ErrorKind::Network(NetworkError::Timeout)),
                &groq,
                "Groq did not answer in time.",
            ),
            (
                error(ErrorKind::Network(NetworkError::Closed)),
                &groq,
                "The connection to Groq was closed before the reply was complete.",
            ),
            (
                error(ErrorKind::Protocol),
                &custom,
                "LM Studio sent a reply Parley does not understand.",
            ),
            (
                error(ErrorKind::Unsupported),
                &custom,
                "This conversation has content that cannot be sent to m-1 on LM Studio.",
            ),
        ] {
            assert_eq!(message(&error, endpoint, "m-1"), expected);
        }
    }

    #[test]
    fn waits_are_rounded_up() {
        assert_eq!(wait_text(Duration::from_millis(1200)), "in 2 s");
        assert_eq!(wait_text(Duration::from_millis(119_500)), "in 2 min");
    }

    #[test]
    fn provider_message_is_not_part_of_the_sentence() {
        let error = ProviderError::from(ErrorKind::Auth).with_message("bad key sk-secret");
        let groq = endpoint(PresetId::Groq, "Groq", "https://g.example/");
        assert!(!message(&error, &groq, "m").contains("sk-secret"));
    }
}
