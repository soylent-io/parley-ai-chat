//! The streaming contract between Parley and model providers.
//!
//! The UI builds a [`ChatRequest`] and consumes [`ChatEvent`]s; it never sees
//! HTTP. Implementations live in `parley-providers`.

mod error;

use std::collections::BTreeSet;
use std::sync::Arc;

use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use error::{
    BlockedPart, EndpointContext, ErrorKind, NetworkError, ProviderError, Quota, ResetHint,
};

use crate::Redacted;
use crate::domain::AttachmentKind;
pub use crate::domain::Role;
use crate::settings::lenient;
use crate::tools::ToolSpec;

/// A provider API key; prints as `<redacted>`.
pub type ApiKey = Redacted<String>;

/// One configured endpoint, ready for requests.
///
/// # Stream contract
///
/// [`stream`](Self::stream) sends nothing until it is polled. The stream yields
///
/// 1. [`ChatEvent::ThinkingDelta`] and [`ChatEvent::TextDelta`], never empty, in
///    the order the provider sent them, and between them one
///    [`ChatEvent::ToolCallStart`] per tool call as soon as its name is known,
/// 2. at most one [`ChatEvent::ThinkingSignature`],
/// 3. one [`ChatEvent::ToolCall`] per tool call, each after its start, then at most
///    one [`ChatEvent::Blocks`],
/// 4. at most one [`ChatEvent::Usage`],
/// 5. [`ChatEvent::Done`],
///
/// and ends after `Done` or after the first `Err`. An error may follow deltas:
/// the text received so far stays valid. A reply stopped by a content filter
/// ends with [`ErrorKind::Blocked`], not with a [`StopReason`]; a connection
/// closed before the end of the reply with
/// [`NetworkError::Closed`].
///
/// **Tool calls** come only if the request offers tools. Their ids are not empty
/// and unique in the reply, not in the conversation. Arguments that are no JSON
/// object are no error: see [`ChatEvent::ToolCall`]. In the next request every
/// call must have its result in the message after it
/// ([`build_request`](crate::chat::build_request) adds missing ones).
///
/// **Cancellation:** dropping the stream closes the HTTP connection.
///
/// **Retries:** short rate limits, overload, server errors and failed
/// connections are retried at most twice, and only while no event has been
/// yielded, so text is never duplicated. Callers need not retry themselves. Once
/// more, a request whose earlier thinking is rejected is sent without it.
#[async_trait::async_trait]
pub trait ChatProtocol: Send + Sync {
    /// What `model` supports: from the last [`models`](Self::models) call, else
    /// from built-in knowledge, else [`Capabilities::default`].
    fn capabilities(&self, model: &str) -> Capabilities;

    /// Which attachments `model` accepts, asking the provider if that is not
    /// known. If it stays unknown, all that the protocol can send: then the
    /// provider decides.
    async fn attachment_support(&self, model: &str) -> Capabilities {
        self.capabilities(model)
    }

    /// The cheapest authenticated call.
    async fn verify(&self) -> Result<(), ProviderError>;

    /// The chat models; empty if the server has no such list.
    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError>;

    /// Sends the conversation and streams the reply; see the trait's contract.
    fn stream(&self, request: ChatRequest) -> BoxStream<'static, Result<ChatEvent, ProviderError>>;
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatRequest {
    /// Sent exactly as given.
    pub model: String,
    /// Blank counts as none.
    pub system: Option<String>,
    pub messages: Vec<ChatMessage>,
    pub params: Params,
    /// What the model may call; a name that [`ToolSpec::has_valid_name`] does not
    /// accept fails with [`ErrorKind::Unsupported`].
    pub tools: Vec<ToolSpec>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChatMessage {
    pub role: Role,
    pub parts: Vec<Part>,
}

impl ChatMessage {
    pub fn text(role: Role, text: impl Into<String>) -> Self {
        Self {
            role,
            parts: vec![Part::Text(text.into())],
        }
    }
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    /// Earlier thinking of an assistant message. Pass it on unchanged: each
    /// protocol decides whether to send it.
    Thinking {
        text: String,
        /// From [`ChatEvent::ThinkingSignature`] or [`ChatEvent::Blocks`].
        signature: Option<String>,
        /// The provider returned this block encrypted; `signature` has all of it.
        redacted: bool,
        /// The model that produced it; a signature is valid only for that model.
        model: Option<String>,
    },
    Attachment(ResolvedAttachment),
    /// On assistant messages.
    ToolUse {
        id: String,
        name: String,
        input: Value,
        /// From [`ChatEvent::ToolCall`], only for the model that made the call.
        signatures: Vec<String>,
    },
    /// On tool messages, which have nothing else: one for each call of the
    /// message before, in the same order.
    ToolResult {
        tool_use_id: String,
        /// Of the tool.
        name: String,
        /// Texts and attachments.
        content: Vec<Part>,
        is_error: bool,
    },
}

/// An attachment with its content loaded.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedAttachment {
    pub file_name: String,
    pub media_type: String,
    pub kind: AttachmentKind,
    pub data: Redacted<Arc<Vec<u8>>>,
}

/// Generation parameters; `None` leaves the choice to the provider. They are
/// stored as chosen and sent as [`effective_params`]. Unreadable values are
/// unset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningEffort>,
}

impl Params {
    /// All are left to the provider.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Where a model does not say.
const MAX_TEMPERATURE: f32 = 2.0;

/// What is sent to a model with these capabilities: unsupported values are
/// dropped, the others clamped.
pub fn effective_params(params: &Params, capabilities: &Capabilities) -> Params {
    let max_tokens = capabilities.max_output_tokens.unwrap_or(u32::MAX);
    let reasoning = params
        .reasoning
        .and_then(|effort| clamp_effort(effort, &capabilities.reasoning));
    let thinks = reasoning.is_some_and(|effort| effort != ReasoningEffort::Off);
    let accepts_temperature =
        capabilities.temperature && (capabilities.temperature_with_thinking || !thinks);
    Params {
        temperature: params
            .temperature
            .filter(|t| accepts_temperature && t.is_finite())
            .map(|t| t.min(capabilities.temperature_limit()).max(0.0)),
        max_tokens: params
            .max_tokens
            .map(|tokens| tokens.min(max_tokens).max(1)),
        reasoning,
    }
}

/// The nearest supported effort: the highest one not above `effort`, else the
/// lowest. Thinking is never turned on or off instead.
fn clamp_effort(
    effort: ReasoningEffort,
    supported: &BTreeSet<ReasoningEffort>,
) -> Option<ReasoningEffort> {
    if effort == ReasoningEffort::Off {
        return supported.contains(&effort).then_some(effort);
    }
    let lowest = ReasoningEffort::Low;
    let below = supported.range(lowest..=effort).next_back();
    below.or_else(|| supported.range(lowest..).next()).copied()
}

/// How much a model thinks before it answers, in ascending order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    Off,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatEvent {
    TextDelta(String),
    ThinkingDelta(String),
    /// Opaque; store it with the message in [`Part::Thinking`].
    ThinkingSignature(String),
    /// The model began to write a call; its arguments follow.
    ToolCallStart {
        id: String,
        name: String,
    },
    /// A complete call.
    ToolCall {
        id: String,
        name: String,
        /// An object.
        input: Value,
        /// The arguments as they came if they are no JSON object.
        invalid_input: Option<String>,
        /// Opaque; to be stored with the call.
        signatures: Vec<String>,
    },
    /// The order of everything in the reply, for providers that want it back block by
    /// block. Its thinking replaces the thinking received as deltas.
    Blocks(Vec<Block>),
    Usage(Usage),
    /// The reply is complete.
    Done {
        stop_reason: StopReason,
    },
}

/// See [`ChatEvent::Blocks`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Thinking(ThinkingBlock),
    /// The next bytes of the text received as deltas.
    Text(usize),
    /// The next call.
    ToolUse,
}

/// Opaque except for `text`; store it with the message in [`Part::Thinking`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThinkingBlock {
    /// Empty if the provider does not show it.
    pub text: String,
    pub signature: String,
    pub redacted: bool,
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    StopSequence,
    /// The model waits for the results of its tool calls.
    ToolUse,
    /// The model declined to answer.
    Refusal,
    /// The provider's own word for it.
    Other(String),
}

/// Token counts as far as the provider reports them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: Option<u32>,
    /// Includes `reasoning_tokens`.
    pub output_tokens: Option<u32>,
    pub reasoning_tokens: Option<u32>,
}

/// What a model accepts and returns. The default is a careful guess for an
/// unknown model: text and tools only, no reasoning control.
#[expect(clippy::struct_excessive_bools, reason = "independent features")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub images: bool,
    pub pdf: bool,
    pub temperature: bool,
    /// Also when a reasoning effort is set.
    pub temperature_with_thinking: bool,
    pub max_temperature: Option<f32>,
    /// `false`: the system prompt is sent as part of the first user message.
    pub system_prompt: bool,
    /// Selectable efforts; empty if there is no control.
    pub reasoning: BTreeSet<ReasoningEffort>,
    /// The model can return thinking text.
    pub thinking_output: bool,
    /// Assumed if it is not known: then the provider's error tells.
    pub tools: bool,
    /// The forms of Anthropic's `thinking` parameter that the model accepts.
    pub thinking_types: BTreeSet<ThinkingType>,
    pub max_output_tokens: Option<u32>,
    pub context_window: Option<u32>,
}

impl Capabilities {
    /// The highest temperature the model accepts, if it accepts any.
    pub fn temperature_limit(&self) -> f32 {
        self.max_temperature.unwrap_or(MAX_TEMPERATURE)
    }
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            images: false,
            pdf: false,
            temperature: true,
            temperature_with_thinking: true,
            max_temperature: None,
            system_prompt: true,
            reasoning: BTreeSet::new(),
            thinking_output: false,
            tools: true,
            thinking_types: BTreeSet::new(),
            max_output_tokens: None,
            context_window: None,
        }
    }
}

/// A form of Anthropic's `thinking` parameter, by its name there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingType {
    /// The model decides how much to think, guided by the effort.
    Adaptive,
    /// With a token budget.
    Enabled,
    Disabled,
    /// Off except between tool calls.
    BetweenTools,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: String,
    /// Costs nothing on this provider.
    pub free: bool,
    /// `None` if the list does not say.
    pub capabilities: Option<Capabilities>,
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;

    use super::*;
    use ReasoningEffort::{High, Low, Max, Medium, Off, XHigh};

    #[test]
    fn effort_is_clamped_to_the_supported_ones() {
        let supported = [Off, Low, High].into();
        for (effort, expected) in [
            (Off, Some(Off)),
            (Low, Some(Low)),
            (Medium, Some(Low)),
            (High, Some(High)),
            (Max, Some(High)),
        ] {
            assert_eq!(clamp_effort(effort, &supported), expected, "{effort:?}");
        }
        assert_eq!(clamp_effort(Low, &[Medium, High].into()), Some(Medium));
        assert_eq!(clamp_effort(Off, &[Medium].into()), None);
        assert_eq!(clamp_effort(Low, &[Off].into()), None);
        assert_eq!(clamp_effort(Low, &[].into()), None);
    }

    fn params(
        temperature: Option<f32>,
        max_tokens: Option<u32>,
        reasoning: Option<ReasoningEffort>,
    ) -> Params {
        Params {
            temperature,
            max_tokens,
            reasoning,
        }
    }

    #[test]
    fn only_supported_params_are_sent() {
        let anthropic = Capabilities {
            max_temperature: Some(1.0),
            max_output_tokens: Some(64_000),
            reasoning: [Off, Low, Medium, High, Max].into(),
            ..Capabilities::default()
        };
        let openai_reasoning = Capabilities {
            temperature: false,
            max_output_tokens: Some(128_000),
            reasoning: [Low, Medium, High].into(),
            ..Capabilities::default()
        };
        let unknown = Capabilities::default();
        let unset = Params::default();
        for (case, capabilities, stored, expected) in [
            ("unset", &anthropic, unset, unset),
            (
                "in range",
                &anthropic,
                params(Some(0.3), Some(1000), Some(High)),
                params(Some(0.3), Some(1000), Some(High)),
            ),
            (
                "above",
                &anthropic,
                params(Some(1.5), Some(100_000), Some(XHigh)),
                params(Some(1.0), Some(64_000), Some(High)),
            ),
            (
                "no temperature, no off",
                &openai_reasoning,
                params(Some(0.3), Some(1000), Some(Off)),
                params(None, Some(1000), None),
            ),
            (
                "unknown model",
                &unknown,
                params(Some(3.0), Some(1_000_000), Some(High)),
                params(Some(2.0), Some(1_000_000), None),
            ),
            (
                "below",
                &unknown,
                params(Some(-1.0), Some(0), None),
                params(Some(0.0), Some(1), None),
            ),
            (
                "not a number",
                &unknown,
                params(Some(f32::NAN), None, None),
                unset,
            ),
        ] {
            assert_eq!(effective_params(&stored, capabilities), expected, "{case}");
        }
    }

    #[test]
    fn temperature_without_thinking_only() {
        let capabilities = Capabilities {
            temperature_with_thinking: false,
            reasoning: [Off, Low].into(),
            ..Capabilities::default()
        };
        for (effort, temperature) in [(None, Some(0.5)), (Some(Off), Some(0.5)), (Some(Low), None)]
        {
            let stored = params(Some(0.5), None, effort);
            let expected = params(temperature, None, effort);
            assert_eq!(effective_params(&stored, &capabilities), expected);
        }
    }

    #[test]
    fn unreadable_params_are_unset() {
        for (json, expected) in [
            ("{}", Params::default()),
            (
                r#"{"temperature":1,"max_tokens":"x","reasoning":"xhigh"}"#,
                params(Some(1.0), None, Some(XHigh)),
            ),
            (
                r#"{"temperature":0.3,"max_tokens":5,"reasoning":"future"}"#,
                params(Some(0.3), Some(5), None),
            ),
        ] {
            assert_eq!(serde_json::from_str::<Params>(json).unwrap(), expected);
        }
    }

    struct Echo;

    #[async_trait::async_trait]
    impl ChatProtocol for Echo {
        fn capabilities(&self, _model: &str) -> Capabilities {
            Capabilities::default()
        }

        async fn verify(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
            Ok(vec![])
        }

        fn stream(
            &self,
            request: ChatRequest,
        ) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
            let done = ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            };
            futures::stream::iter([Ok(ChatEvent::TextDelta(request.model)), Ok(done)]).boxed()
        }
    }

    #[tokio::test]
    async fn a_fake_implements_the_trait_as_an_object() {
        let protocol: Arc<dyn ChatProtocol> = Arc::new(Echo);
        assert_eq!(protocol.verify().await, Ok(()));
        let events: Vec<_> = protocol
            .stream(ChatRequest {
                model: "m".into(),
                messages: vec![ChatMessage::text(Role::User, "hi")],
                ..ChatRequest::default()
            })
            .collect()
            .await;
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], Ok(ChatEvent::TextDelta("m".into())));
    }
}
