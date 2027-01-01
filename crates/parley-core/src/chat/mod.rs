//! Chat logic without UI or network: which model a chat uses, what is sent, and
//! how a reply is put together.

mod coalesce;
mod edit;
mod title;

use std::collections::BTreeMap;

use crate::domain::{
    self, AttachmentId, Message, MessagePart, MessageStatus, Role, SessionSettings,
};
use crate::endpoint::{Endpoint, EndpointId};
use crate::llm::{
    Capabilities, ChatEvent, ChatMessage, ChatRequest, EndpointContext, Part, ProviderError,
    effective_params,
};
use crate::settings::Settings;

pub use coalesce::{Batch, coalesce};
pub use edit::{EditPlan, plan_edit, plan_regenerate};
pub use title::derive_title;

/// What a session sends its messages to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target<'a> {
    pub endpoint: &'a Endpoint,
    /// `None` if neither the session nor the endpoint names one.
    pub model: Option<&'a str>,
}

impl Target<'_> {
    /// `session` with this endpoint and model.
    pub fn applied_to(&self, session: SessionSettings) -> SessionSettings {
        SessionSettings {
            endpoint_id: Some(self.endpoint.id.to_string()),
            model: self.model.map(str::to_owned),
            ..session
        }
    }
}

/// The session's endpoint and model. If its endpoint is gone or was never set,
/// the default endpoint with its default model; `None` without any endpoint.
pub fn resolve_target<'a>(
    settings: &'a Settings,
    session: &'a SessionSettings,
) -> Option<Target<'a>> {
    let id = session.endpoint_id.as_deref().map(EndpointId::from);
    if let Some(endpoint) = id.and_then(|id| settings.endpoint(&id)) {
        let model = session.model.as_ref().or(endpoint.default_model.as_ref());
        return Some(Target {
            endpoint,
            model: model.map(String::as_str),
        });
    }
    settings.default_endpoint().map(|endpoint| Target {
        endpoint,
        model: endpoint.default_model.as_deref(),
    })
}

/// The settings of a new chat: the default endpoint, its default model and the
/// default parameters. Later changes of the defaults do not affect the chat.
pub fn new_session_settings(settings: &Settings) -> SessionSettings {
    let session = SessionSettings {
        params: settings.new_session,
        ..SessionSettings::default()
    };
    match resolve_target(settings, &session) {
        Some(target) => target.applied_to(session.clone()),
        None => session,
    }
}

/// The request for the next reply to `history`. `attachments` has what is sent for
/// each attachment, before the text of its message. Replies without text (failed,
/// or stopped before any arrived) are left out; a partial text is what the user
/// saw, so it is included. Thinking is passed on unchanged: the protocol decides
/// whether to send it. Of the parameters only those the model supports are sent.
pub fn build_request<'a>(
    model: &str,
    session: &SessionSettings,
    capabilities: &Capabilities,
    history: impl IntoIterator<Item = &'a Message>,
    attachments: &BTreeMap<AttachmentId, Part>,
) -> ChatRequest {
    let messages = history
        .into_iter()
        .filter(|message| message.role != Role::Assistant || !message.text().trim().is_empty())
        .map(|message| ChatMessage {
            role: message.role,
            parts: message
                .attachments
                .iter()
                .filter_map(|id| attachments.get(id).cloned())
                .chain(message.parts.iter().filter_map(|p| part(p, message)))
                .collect(),
        });
    ChatRequest {
        model: model.to_owned(),
        system: session.system_prompt.clone(),
        messages: messages.collect(),
        params: effective_params(&session.params, capabilities),
    }
}

fn part(part: &MessagePart, message: &Message) -> Option<Part> {
    match part {
        MessagePart::Text { text } => Some(Part::Text(text.clone())),
        MessagePart::Thinking {
            text,
            signature,
            redacted,
        } => Some(Part::Thinking {
            text: text.clone(),
            signature: signature.clone(),
            redacted: *redacted,
            model: message.model.clone(),
        }),
        // Not produced yet.
        MessagePart::ToolUse { .. } | MessagePart::ToolResult { .. } => None,
    }
}

/// Adds what an event brings to the reply. [`ChatEvent::Done`] changes nothing:
/// the caller decides what the end of a step means.
pub fn apply(reply: &mut Message, event: ChatEvent) {
    let parts = &mut reply.parts;
    match event {
        ChatEvent::TextDelta(delta) => match parts.last_mut() {
            Some(MessagePart::Text { text }) => text.push_str(&delta),
            _ => parts.push(MessagePart::Text { text: delta }),
        },
        ChatEvent::ThinkingDelta(delta) => match parts.last_mut() {
            Some(MessagePart::Thinking { text, .. }) => text.push_str(&delta),
            _ => parts.push(MessagePart::Thinking {
                text: delta,
                signature: None,
                redacted: false,
            }),
        },
        ChatEvent::ThinkingSignature(new) => {
            let thinking = parts.iter_mut().rev().find_map(|part| match part {
                MessagePart::Thinking { signature, .. } => Some(signature),
                _ => None,
            });
            match thinking {
                Some(signature) => *signature = Some(new),
                // Some models sign without showing what they thought.
                None => parts.insert(
                    0,
                    MessagePart::Thinking {
                        text: String::new(),
                        signature: Some(new),
                        redacted: false,
                    },
                ),
            }
        }
        ChatEvent::ThinkingBlocks(blocks) => {
            parts.retain(|part| !matches!(part, MessagePart::Thinking { .. }));
            let blocks = blocks.into_iter().map(|block| MessagePart::Thinking {
                text: block.text,
                signature: Some(block.signature),
                redacted: block.redacted,
            });
            parts.splice(0..0, blocks);
        }
        ChatEvent::Usage(usage) => {
            reply.usage = domain::Usage {
                input_tokens: usage.input_tokens.map(u64::from),
                output_tokens: usage.output_tokens.map(u64::from),
            };
        }
        ChatEvent::Done { .. } => {}
    }
}

/// The status of a failed reply: a sentence for the user and, on the following
/// lines, the provider's own message.
pub fn failed(error: &ProviderError, context: &EndpointContext) -> MessageStatus {
    let mut text = error.user_message(context);
    if let Some(details) = error.provider_message.as_deref().map(str::trim)
        && !details.is_empty()
    {
        text.push('\n');
        text.push_str(details);
    }
    MessageStatus::Failed { error: text }
}

/// Splits the text made by [`failed`] into the sentence and the details.
pub fn split_error(error: &str) -> (&str, Option<&str>) {
    match error.split_once('\n') {
        Some((sentence, details)) => (sentence, Some(details)),
        None => (error, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{MessageId, SessionId};
    use crate::endpoint::{PresetId, Protocol};
    use crate::llm::{ErrorKind, Params, ReasoningEffort, StopReason, ThinkingBlock, Usage};

    fn endpoint(id: &str, model: Option<&str>) -> Endpoint {
        Endpoint {
            id: id.into(),
            name: id.to_uppercase(),
            protocol: Protocol::OpenAiCompatible,
            preset: PresetId::Custom,
            base_url: "http://localhost/v1".into(),
            default_model: model.map(str::to_owned),
            needs_key: true,
        }
    }

    fn session(endpoint: Option<&str>, model: Option<&str>) -> SessionSettings {
        SessionSettings {
            endpoint_id: endpoint.map(str::to_owned),
            model: model.map(str::to_owned),
            ..SessionSettings::default()
        }
    }

    #[test]
    fn target_of_a_session() {
        let settings = Settings {
            endpoints: vec![endpoint("a", Some("a-1")), endpoint("b", Some("b-1"))],
            default_endpoint: Some("b".into()),
            ..Settings::default()
        };
        for (case, session, expected) in [
            ("its own", session(Some("a"), Some("a-2")), ("a", "a-2")),
            ("no model", session(Some("a"), None), ("a", "a-1")),
            ("never set", session(None, None), ("b", "b-1")),
            // The model belongs to the endpoint that is gone.
            ("deleted", session(Some("x"), Some("x-1")), ("b", "b-1")),
        ] {
            let target = resolve_target(&settings, &session).unwrap();
            assert_eq!(target.endpoint.id, expected.0.into(), "{case}");
            assert_eq!(target.model, Some(expected.1), "{case}");
        }
        let none = Settings::default();
        assert_eq!(resolve_target(&none, &session(Some("a"), None)), None);
        let no_model = Settings {
            endpoints: vec![endpoint("a", None)],
            ..Settings::default()
        };
        let session = session(None, None);
        assert_eq!(resolve_target(&no_model, &session).unwrap().model, None);
    }

    #[test]
    fn new_sessions_take_the_defaults() {
        assert_eq!(
            new_session_settings(&Settings::default()),
            SessionSettings::default()
        );
        let settings = Settings {
            endpoints: vec![endpoint("a", None), endpoint("b", Some("b-1"))],
            default_endpoint: Some("b".into()),
            new_session: HIGH,
            ..Settings::default()
        };
        assert_eq!(
            new_session_settings(&settings),
            SessionSettings {
                params: HIGH,
                ..session(Some("b"), Some("b-1"))
            }
        );
    }

    const HIGH: Params = Params {
        temperature: Some(0.3),
        max_tokens: None,
        reasoning: Some(ReasoningEffort::High),
    };

    #[test]
    fn request_has_only_supported_params() {
        let settings = SessionSettings {
            params: HIGH,
            ..SessionSettings::default()
        };
        let capabilities = Capabilities {
            temperature: false,
            reasoning: [ReasoningEffort::Low].into(),
            ..Capabilities::default()
        };
        let request = build_request("m", &settings, &capabilities, [], &BTreeMap::new());
        let expected = Params {
            reasoning: Some(ReasoningEffort::Low),
            ..Params::default()
        };
        assert_eq!(request.params, expected);
    }

    pub(super) fn message(role: Role, status: MessageStatus, parts: Vec<MessagePart>) -> Message {
        Message {
            id: MessageId::generate(),
            session_id: SessionId::generate(),
            role,
            parts,
            attachments: vec![],
            created_at: 0,
            status,
            usage: domain::Usage::default(),
            model: (role == Role::Assistant).then(|| "m".into()),
        }
    }

    pub(super) fn text(text: &str) -> MessagePart {
        MessagePart::Text { text: text.into() }
    }

    fn thinking(text: &str, signature: Option<&str>) -> MessagePart {
        MessagePart::Thinking {
            text: text.into(),
            signature: signature.map(str::to_owned),
            redacted: false,
        }
    }

    fn error() -> MessageStatus {
        MessageStatus::Failed { error: "e".into() }
    }

    #[test]
    fn history_becomes_a_request() {
        use MessageStatus::{Complete, Stopped};
        let user = || message(Role::User, Complete, vec![text("hi")]);
        let hi = || ChatMessage::text(Role::User, "hi");
        let reply = |status, parts| message(Role::Assistant, status, parts);
        let thought = Part::Thinking {
            text: "hm".into(),
            signature: Some("sig".into()),
            redacted: false,
            model: Some("m".into()),
        };
        for (case, assistant, expected) in [
            (
                "complete",
                reply(Complete, vec![text("yo")]),
                Some(vec![Part::Text("yo".into())]),
            ),
            (
                "stopped with text",
                reply(Stopped, vec![text("y")]),
                Some(vec![Part::Text("y".into())]),
            ),
            ("stopped at once", reply(Stopped, vec![]), None),
            (
                "stopped while thinking",
                reply(Stopped, vec![thinking("h", None)]),
                None,
            ),
            ("failed at once", reply(error(), vec![]), None),
            (
                "failed with text",
                reply(error(), vec![text("y")]),
                Some(vec![Part::Text("y".into())]),
            ),
            (
                "with thinking",
                reply(Complete, vec![thinking("hm", Some("sig")), text("yo")]),
                Some(vec![thought, Part::Text("yo".into())]),
            ),
        ] {
            let history = [user(), assistant, user()];
            let mut messages = vec![hi(), hi()];
            if let Some(parts) = expected {
                let role = Role::Assistant;
                messages.insert(1, ChatMessage { role, parts });
            }
            let settings = SessionSettings {
                system_prompt: Some("Be brief.".into()),
                ..SessionSettings::default()
            };
            assert_eq!(
                build_request(
                    "m-1",
                    &settings,
                    &Capabilities::default(),
                    &history,
                    &BTreeMap::new()
                ),
                ChatRequest {
                    model: "m-1".into(),
                    system: Some("Be brief.".into()),
                    messages,
                    params: Params::default(),
                },
                "{case}"
            );
        }
    }

    #[test]
    fn attachments_come_before_the_text() {
        let mut question = message(Role::User, MessageStatus::Complete, vec![text("hi")]);
        let ids = [(); 3].map(|()| AttachmentId::generate());
        question.attachments = ids.to_vec();
        let part = |name: &str| Part::Text(name.into());
        // The second is unknown.
        let parts = [(ids[2], part("c")), (ids[0], part("a"))].into();
        let (settings, capabilities) = <(SessionSettings, Capabilities)>::default();
        let request = build_request("m", &settings, &capabilities, [&question], &parts);
        assert_eq!(
            request.messages[0].parts,
            [part("a"), part("c"), part("hi")]
        );
    }

    fn reply_from(events: impl IntoIterator<Item = ChatEvent>) -> Message {
        let mut reply = message(Role::Assistant, MessageStatus::Streaming, vec![]);
        for event in events {
            apply(&mut reply, event);
        }
        reply
    }

    #[test]
    fn events_build_the_reply() {
        let reply = reply_from([
            ChatEvent::ThinkingDelta("h".into()),
            ChatEvent::ThinkingDelta("m".into()),
            ChatEvent::TextDelta("Hel".into()),
            ChatEvent::TextDelta("lo".into()),
            ChatEvent::ThinkingSignature("sig".into()),
            ChatEvent::Usage(Usage {
                input_tokens: Some(3),
                output_tokens: Some(2),
                reasoning_tokens: Some(1),
            }),
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]);
        assert_eq!(reply.parts, [thinking("hm", Some("sig")), text("Hello")]);
        assert_eq!(reply.text(), "Hello");
        assert_eq!(reply.thinking(), "hm");
        assert_eq!(reply.usage.input_tokens, Some(3));
        assert_eq!(reply.usage.output_tokens, Some(2));
        assert_eq!(reply.status, MessageStatus::Streaming);
    }

    #[test]
    fn signature_without_thinking_is_kept() {
        let reply = reply_from([
            ChatEvent::TextDelta("Hi".into()),
            ChatEvent::ThinkingSignature("sig".into()),
        ]);
        assert_eq!(reply.parts, [thinking("", Some("sig")), text("Hi")]);
        assert_eq!(reply.thinking(), "");
    }

    #[test]
    fn blocks_replace_the_streamed_thinking() {
        let block = |text: &str, signature: &str, redacted| ThinkingBlock {
            text: text.into(),
            signature: signature.into(),
            redacted,
        };
        let reply = reply_from([
            ChatEvent::ThinkingDelta("onetwo".into()),
            ChatEvent::TextDelta("Hi".into()),
            ChatEvent::ThinkingBlocks(vec![
                block("one", "s1", false),
                block("", "{}", true),
                block("two", "s2", false),
            ]),
        ]);
        let redacted = MessagePart::Thinking {
            text: String::new(),
            signature: Some("{}".into()),
            redacted: true,
        };
        assert_eq!(
            reply.parts,
            [
                thinking("one", Some("s1")),
                redacted,
                thinking("two", Some("s2")),
                text("Hi")
            ]
        );
        assert_eq!(reply.thinking(), "one\n\ntwo");

        let sent = build_request(
            "m",
            &SessionSettings::default(),
            &Capabilities::default(),
            [&reply],
            &BTreeMap::new(),
        );
        let expected = Part::Thinking {
            text: String::new(),
            signature: Some("{}".into()),
            redacted: true,
            model: Some("m".into()),
        };
        assert_eq!(sent.messages[0].parts[1], expected);
    }

    #[test]
    fn error_keeps_the_provider_message() {
        let endpoint = endpoint("a", None);
        let context = EndpointContext {
            endpoint: &endpoint,
            model: "m",
        };
        let mut error = ProviderError::from(ErrorKind::Auth);
        error.status = Some(401);
        let sentence = "A rejected the API key. Check it in Settings → Providers.";
        for (message, details) in [
            (Some("Invalid key\nsk-…"), Some("Invalid key\nsk-…")),
            (Some(" "), None),
            (None, None),
        ] {
            error.provider_message = message.map(str::to_owned);
            let MessageStatus::Failed { error } = failed(&error, &context) else {
                panic!("not failed");
            };
            assert_eq!(split_error(&error), (sentence, details));
        }
    }
}
