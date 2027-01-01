//! Sampling: a server asks for the reply of a model. Deprecated in MCP 2026-07-28, but
//! older servers use it.

use std::sync::Arc;

use futures::{Stream, StreamExt as _};
use parley_core::Redacted;
use parley_core::domain::{AttachmentKind, Role};
use parley_core::endpoint::EndpointId;
use parley_core::llm::{
    Block, Capabilities, ChatEvent, ChatMessage, ChatRequest, Params, Part, ProviderError,
    ResolvedAttachment, StopReason, Usage, effective_params,
};
use parley_core::mcp::SamplingModel;
use serde_json::{Value, json};

use crate::content;

/// The user has to read it.
const MAX_PARTS: usize = 100;
const MAX_HINTS: usize = 20;
/// Of all texts together, in bytes.
const MAX_TEXT: usize = 200 * 1024;
const UNSUPPORTED: &str = "Unsupported content";

/// What the server wants to send to a model.
#[derive(Debug, Clone, PartialEq)]
pub struct SamplingRequest {
    pub system: Option<String>,
    pub messages: Vec<SamplingMessage>,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    /// Names of models or parts of them, the best first.
    pub hints: Vec<String>,
    pub priorities: Priorities,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SamplingMessage {
    /// The user's or the assistant's.
    pub role: Role,
    pub parts: Vec<SamplingPart>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SamplingPart {
    Text(String),
    Image {
        media_type: String,
        bytes: Arc<Vec<u8>>,
    },
}

/// From 0 to 1, as the server sees them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Priorities {
    pub cost: Option<f32>,
    pub speed: Option<f32>,
    pub intelligence: Option<f32>,
}

/// What a model answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub text: String,
    pub model: String,
    pub stop_reason: StopReason,
}

impl SamplingRequest {
    /// The error is for the server.
    pub(crate) fn from_params(params: &Value) -> Result<Self, String> {
        let invalid = || "Invalid sampling request".to_owned();
        let asked = params["messages"].as_array().ok_or_else(invalid)?;
        if asked.is_empty() {
            return Err(invalid());
        }
        let too_large = || Err("The sampling request is too large".to_owned());
        let count = |message: &Value| message["content"].as_array().map_or(1, Vec::len);
        if asked.len() > MAX_PARTS || asked.iter().map(count).sum::<usize>() > MAX_PARTS {
            return too_large();
        }
        let system = params["systemPrompt"].as_str();
        let mut size = system.map_or(0, str::len);
        let mut images = 0;
        let mut messages = Vec::new();
        for message in asked {
            let role = match message["role"].as_str() {
                Some("user") => Role::User,
                Some("assistant") => Role::Assistant,
                _ => return Err(invalid()),
            };
            let blocks = match &message["content"] {
                Value::Array(blocks) => &blocks[..],
                block => std::slice::from_ref(block),
            };
            let mut parts = Vec::new();
            for block in blocks {
                let text = |key: &str| block[key].as_str().ok_or_else(invalid);
                parts.push(match block["type"].as_str() {
                    Some("text") => {
                        let text = text("text")?;
                        size += text.len();
                        if size > MAX_TEXT {
                            return too_large();
                        }
                        SamplingPart::Text(text.to_owned())
                    }
                    Some("image") => {
                        let media_type = text("mimeType")?;
                        let image = content::decoded(media_type, text("data")?, images);
                        images += 1;
                        SamplingPart::Image {
                            media_type: media_type.to_owned(),
                            bytes: Arc::new(image.map_err(|e| format!("{UNSUPPORTED}: {e}"))?),
                        }
                    }
                    _ => return Err(UNSUPPORTED.into()),
                });
            }
            messages.push(SamplingMessage { role, parts });
        }
        // Without any text in the messages.
        if size > MAX_TEXT {
            return too_large();
        }
        let max_tokens = params["maxTokens"].as_u64().filter(|tokens| *tokens > 0);
        let max_tokens = max_tokens.ok_or_else(invalid)?;
        let preferences = &params["modelPreferences"];
        let hints = preferences["hints"].as_array().into_iter().flatten();
        let hints = hints.filter_map(|hint| hint["name"].as_str().map(str::trim));
        Ok(Self {
            system: system.filter(|s| !s.trim().is_empty()).map(str::to_owned),
            messages,
            max_tokens: u32::try_from(max_tokens).unwrap_or(u32::MAX),
            temperature: number(&params["temperature"]),
            hints: hints
                .filter(|hint| !hint.is_empty())
                .take(MAX_HINTS)
                .map(str::to_owned)
                .collect(),
            priorities: Priorities {
                cost: number(&preferences["costPriority"]),
                speed: number(&preferences["speedPriority"]),
                intelligence: number(&preferences["intelligencePriority"]),
            },
        })
    }

    /// For `model`, without tools. The error is for the user and the server.
    pub fn to_chat(self, model: &str, capabilities: &Capabilities) -> Result<ChatRequest, String> {
        let mut number = 0;
        let mut messages = Vec::new();
        for message in self.messages {
            let mut parts = Vec::new();
            for part in message.parts {
                parts.push(match part {
                    SamplingPart::Text(text) => Part::Text(text),
                    SamplingPart::Image { .. } if !capabilities.images => {
                        return Err(format!("{model} does not accept images"));
                    }
                    SamplingPart::Image { media_type, bytes } => {
                        number += 1;
                        let extension = media_type.rsplit('/').next().unwrap_or_default();
                        Part::Attachment(ResolvedAttachment {
                            file_name: format!("image-{number}.{extension}"),
                            media_type,
                            kind: AttachmentKind::Image,
                            data: Redacted::new(bytes),
                        })
                    }
                });
            }
            messages.push(ChatMessage {
                role: message.role,
                parts,
            });
        }
        let params = Params {
            temperature: self.temperature,
            max_tokens: Some(self.max_tokens),
            reasoning: None,
        };
        Ok(ChatRequest {
            model: model.to_owned(),
            system: self.system.filter(|s| !s.trim().is_empty()),
            messages,
            params: effective_params(&params, capabilities),
            tools: vec![],
        })
    }
}

#[expect(clippy::cast_possible_truncation, reason = "a small number")]
fn number(value: &Value) -> Option<f32> {
    value.as_f64().map(|number| number as f32)
}

impl Completion {
    /// A `CreateMessageResult`.
    pub(crate) fn to_result(&self) -> Value {
        let stop_reason = match &self.stop_reason {
            StopReason::MaxTokens => "maxTokens",
            StopReason::StopSequence => "stopSequence",
            StopReason::ToolUse => "toolUse",
            StopReason::Refusal => "refusal",
            StopReason::Other(reason) => reason,
            _ => "endTurn",
        };
        json!({
            "role": "assistant",
            "content": {"type": "text", "text": self.text},
            "model": self.model,
            "stopReason": stop_reason,
        })
    }
}

/// The whole reply of `model`, without its thinking.
pub async fn collect(
    model: &str,
    mut events: impl Stream<Item = Result<ChatEvent, ProviderError>> + Unpin,
) -> Result<(Completion, Usage), ProviderError> {
    let mut completion = Completion {
        text: String::new(),
        model: model.to_owned(),
        stop_reason: StopReason::EndTurn,
    };
    let mut usage = Usage::default();
    while let Some(event) = events.next().await {
        match event? {
            ChatEvent::TextDelta(delta) => completion.text.push_str(&delta),
            ChatEvent::Blocks(blocks) => {
                let texts = blocks.into_iter().filter_map(|block| match block {
                    Block::Text(text) => Some(text),
                    _ => None,
                });
                completion.text = texts.collect::<Vec<_>>().join("\n\n");
            }
            ChatEvent::Usage(new) => usage = new,
            ChatEvent::Done { stop_reason } => {
                completion.stop_reason = stop_reason;
                break;
            }
            _ => {}
        }
    }
    Ok((completion, usage))
}

/// A model at an endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub endpoint: EndpointId,
    pub model: String,
}

/// An endpoint and the models it is known to have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate<'a> {
    pub endpoint: EndpointId,
    pub models: Vec<&'a str>,
}

/// The model to propose: the one set for the server, else the first that a hint names,
/// else that of the chat, else the default. `None` if none is known or the endpoint set
/// for the server is gone: another one could cost more than the user expects.
pub fn select_model(
    setting: &SamplingModel,
    hints: &[String],
    candidates: &[Candidate<'_>],
    chat: Option<Choice>,
    default: Option<Choice>,
) -> Option<Choice> {
    if let SamplingModel::Fixed { endpoint_id, model } = setting {
        let exists = candidates.iter().any(|c| c.endpoint == *endpoint_id);
        return exists.then(|| Choice {
            endpoint: endpoint_id.clone(),
            model: model.clone(),
        });
    }
    let is_of_chat = |candidate: &&Candidate| {
        let chat = chat.as_ref();
        chat.is_some_and(|chat| chat.endpoint == candidate.endpoint)
    };
    let own = candidates.iter().filter(is_of_chat);
    let others = candidates.iter().filter(|candidate| !is_of_chat(candidate));
    let ordered: Vec<&Candidate> = own.chain(others).collect();
    let hinted = hints.iter().find_map(|hint| {
        let hint = hint.to_lowercase();
        ordered.iter().find_map(|candidate| {
            let models = || candidate.models.iter();
            let exact = models().find(|model| model.to_lowercase() == hint);
            let model = exact.or_else(|| models().find(|m| m.to_lowercase().contains(&hint)))?;
            Some(Choice {
                endpoint: candidate.endpoint.clone(),
                model: (*model).to_owned(),
            })
        })
    });
    hinted.or(chat).or(default)
}

#[cfg(test)]
mod tests {
    use futures::stream;

    use super::*;

    fn text(text: &str) -> Value {
        json!({"type": "text", "text": text})
    }

    #[test]
    fn long_requests_are_refused() {
        let request = |messages: usize, parts: usize, hints: usize| {
            let message = json!({"role": "user", "content": vec![text(""); parts]});
            SamplingRequest::from_params(&json!({
                "messages": vec![message; messages],
                "maxTokens": 1,
                "modelPreferences": {"hints": vec![json!({"name": "a"}); hints]},
            }))
        };
        assert_eq!(request(100, 1, 1000).unwrap().hints.len(), MAX_HINTS);
        for (messages, parts) in [(101, 1), (1, 101), (2, 51)] {
            assert!(request(messages, parts, 0).is_err(), "{messages} {parts}");
        }
    }

    #[test]
    fn requests_are_read() {
        let params = json!({
            "messages": [
                {"role": "user", "content": text("hi")},
                {"role": "assistant", "content": [
                    text("a"),
                    {"type": "image", "mimeType": "image/png", "data": "iVBORw=="},
                ]},
            ],
            "systemPrompt": "Be brief",
            "maxTokens": 100,
            "temperature": 0.5,
            "stopSequences": ["x"],
            "modelPreferences": {
                "hints": [{"name": "claude"}, {}, {"name": " "}],
                "costPriority": 0.25,
            },
        });
        let request = SamplingRequest::from_params(&params).unwrap();
        assert_eq!(request.hints, ["claude"]);
        assert_eq!(request.priorities.cost, Some(0.25));
        assert_eq!(request.messages[1].parts.len(), 2);

        let capabilities = Capabilities {
            images: true,
            max_output_tokens: Some(50),
            ..Capabilities::default()
        };
        let chat = request.clone().to_chat("m", &capabilities).unwrap();
        assert_eq!(
            (chat.model.as_str(), chat.system.as_deref()),
            ("m", Some("Be brief"))
        );
        assert_eq!(chat.tools, []);
        assert_eq!(chat.params.max_tokens, Some(50));
        assert_eq!(chat.params.temperature, Some(0.5));
        assert_eq!(chat.messages[0], ChatMessage::text(Role::User, "hi"));
        let [Part::Text(_), Part::Attachment(image)] = &chat.messages[1].parts[..] else {
            panic!("{chat:?}");
        };
        assert_eq!(image.file_name, "image-1.png");
        assert_eq!(image.data.expose()[..], *b"\x89PNG");

        let cold = Capabilities {
            images: true,
            temperature: false,
            ..Capabilities::default()
        };
        let chat = request.clone().to_chat("m", &cold).unwrap();
        assert_eq!(chat.params.temperature, None);
        let blind = request.to_chat("m", &Capabilities::default());
        assert_eq!(blind, Err("m does not accept images".into()));
    }

    #[test]
    fn unusable_requests_are_refused() {
        let with = |content: Value| {
            let messages = json!([{"role": "user", "content": content}]);
            json!({"messages": messages, "maxTokens": 1})
        };
        for (params, error) in [
            (json!({"maxTokens": 1}), "Invalid sampling request"),
            (
                json!({"messages": [], "maxTokens": 1}),
                "Invalid sampling request",
            ),
            (
                json!({"messages": [{"role": "user", "content": text("a")}]}),
                "Invalid sampling request",
            ),
            (
                json!({"messages": [{"role": "system", "content": text("a")}], "maxTokens": 1}),
                "Invalid sampling request",
            ),
            (
                with(json!({"type": "audio", "data": "", "mimeType": "audio/wav"})),
                UNSUPPORTED,
            ),
            (
                with(json!([{"type": "tool_use", "id": "1", "name": "a", "input": {}}])),
                UNSUPPORTED,
            ),
            (
                with(json!({"type": "image", "data": "", "mimeType": "image/tiff"})),
                "Unsupported content: unsupported format",
            ),
            (
                with(text(&"a".repeat(MAX_TEXT + 1))),
                "The sampling request is too large",
            ),
        ] {
            assert_eq!(SamplingRequest::from_params(&params), Err(error.into()));
        }
    }

    #[tokio::test]
    async fn replies_are_collected_without_thinking() {
        let usage = Usage {
            input_tokens: Some(3),
            output_tokens: Some(4),
            ..Usage::default()
        };
        for (stop_reason, expected) in [
            (StopReason::EndTurn, "endTurn"),
            (StopReason::MaxTokens, "maxTokens"),
            (StopReason::Other("odd".into()), "odd"),
        ] {
            let events = [
                ChatEvent::ThinkingDelta("hm".into()),
                ChatEvent::TextDelta("a".into()),
                ChatEvent::TextDelta("b".into()),
                ChatEvent::Usage(usage),
                ChatEvent::Done { stop_reason },
            ];
            let events = stream::iter(events.map(Ok));
            let (completion, counted) = collect("m", events).await.unwrap();
            assert_eq!(counted, usage);
            let expected = json!({
                "role": "assistant",
                "content": {"type": "text", "text": "ab"},
                "model": "m",
                "stopReason": expected,
            });
            assert_eq!(completion.to_result(), expected);
        }
    }

    #[test]
    fn models_are_selected() {
        let choice = |endpoint: &str, model: &str| Choice {
            endpoint: endpoint.into(),
            model: model.into(),
        };
        let candidate = |endpoint: &str, models: &[&'static str]| Candidate {
            endpoint: endpoint.into(),
            models: models.to_vec(),
        };
        let candidates = [
            candidate("a", &["claude-sonnet-5-6-long", "claude-sonnet-5-6"]),
            candidate("b", &["my-claude-sonnet", "llama"]),
        ];
        let fixed = |endpoint: &str| SamplingModel::Fixed {
            endpoint_id: endpoint.into(),
            model: "own".into(),
        };
        let (chat, default) = (choice("b", "llama"), choice("a", "x"));
        let (auto, none) = (SamplingModel::Auto, None::<Choice>);
        for (setting, hints, chat, default, expected) in [
            (
                &fixed("b"),
                &["claude"][..],
                Some(&chat),
                Some(&default),
                Some(choice("b", "own")),
            ),
            (
                &fixed("gone"),
                &["claude"],
                Some(&chat),
                Some(&default),
                None,
            ),
            (
                &auto,
                &["Claude-Sonnet"],
                None,
                None,
                Some(choice("a", "claude-sonnet-5-6-long")),
            ),
            (
                &auto,
                &["claude-sonnet-5-6"],
                None,
                None,
                Some(choice("a", "claude-sonnet-5-6")),
            ),
            (
                &auto,
                &["claude-sonnet"],
                Some(&chat),
                None,
                Some(choice("b", "my-claude-sonnet")),
            ),
            (
                &auto,
                &["gpt", "llama"],
                None,
                None,
                Some(choice("b", "llama")),
            ),
            (
                &auto,
                &["gpt"],
                Some(&chat),
                Some(&default),
                Some(chat.clone()),
            ),
            (&auto, &[], None, Some(&default), Some(default.clone())),
            (&auto, &["gpt"], None, None, none),
        ] {
            let hints: Vec<String> = hints.iter().map(|&hint| hint.into()).collect();
            let selected = select_model(
                setting,
                &hints,
                &candidates,
                chat.cloned(),
                default.cloned(),
            );
            assert_eq!(selected, expected, "{setting:?} {hints:?}");
        }
    }
}
