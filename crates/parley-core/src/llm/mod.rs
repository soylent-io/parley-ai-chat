//! The streaming contract between Parley and model providers.
//!
//! The UI builds a [`ChatRequest`] and consumes [`ChatEvent`]s; it never sees
//! HTTP. Implementations live in `parley-providers`.

mod error;

use std::collections::BTreeSet;
use std::sync::Arc;

use futures::stream::BoxStream;

pub use error::{
    BlockedPart, EndpointContext, ErrorKind, NetworkError, ProviderError, Quota, ResetHint,
};

use crate::Redacted;
use crate::domain::AttachmentKind;
pub use crate::domain::Role;

/// A provider API key; prints as `<redacted>`.
pub type ApiKey = Redacted<String>;

/// One configured endpoint, ready for requests.
///
/// # Stream contract
///
/// [`stream`](Self::stream) sends nothing until it is polled. The stream yields
///
/// 1. [`ChatEvent::ThinkingDelta`] and [`ChatEvent::TextDelta`], never empty, in
///    the order the provider sent them,
/// 2. at most one [`ChatEvent::ThinkingSignature`],
/// 3. at most one [`ChatEvent::Usage`],
/// 4. [`ChatEvent::Done`],
///
/// and ends after `Done` or after the first `Err`. An error may follow deltas:
/// the text received so far stays valid. A reply stopped by a content filter
/// ends with [`ErrorKind::Blocked`], not with a [`StopReason`]; a connection
/// closed before the end of the reply with
/// [`NetworkError::Closed`].
///
/// **Cancellation:** dropping the stream closes the HTTP connection.
///
/// **Retries:** short rate limits, overload, server errors and failed
/// connections are retried at most twice, and only while no event has been
/// yielded, so text is never duplicated. Callers need not retry themselves.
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
        /// From [`ChatEvent::ThinkingSignature`].
        signature: Option<String>,
        /// The provider returned this block encrypted.
        redacted: bool,
        /// The model that produced it; a signature is valid only for that model.
        model: Option<String>,
    },
    Attachment(ResolvedAttachment),
}

/// An attachment with its content loaded.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedAttachment {
    pub file_name: String,
    pub media_type: String,
    pub kind: AttachmentKind,
    pub data: Redacted<Arc<Vec<u8>>>,
}

/// Generation parameters; `None` leaves the choice to the provider. Values a
/// model does not support are dropped or clamped to its [`Capabilities`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Params {
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub reasoning: Option<ReasoningEffort>,
}

/// How much a model thinks before it answers, in ascending order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    Usage(Usage),
    /// The reply is complete.
    Done {
        stop_reason: StopReason,
    },
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    StopSequence,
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
/// unknown model: text only, no reasoning control.
#[expect(clippy::struct_excessive_bools, reason = "independent features")]
#[derive(Debug, Clone, PartialEq)]
pub struct Capabilities {
    pub images: bool,
    pub pdf: bool,
    pub temperature: bool,
    pub max_temperature: Option<f32>,
    /// `false`: the system prompt is sent as part of the first user message.
    pub system_prompt: bool,
    /// Selectable efforts; empty if there is no control.
    pub reasoning: BTreeSet<ReasoningEffort>,
    /// The model can return thinking text.
    pub thinking_output: bool,
    pub max_output_tokens: Option<u32>,
    pub context_window: Option<u32>,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            images: false,
            pdf: false,
            temperature: true,
            max_temperature: None,
            system_prompt: true,
            reasoning: BTreeSet::new(),
            thinking_output: false,
            max_output_tokens: None,
            context_window: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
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
