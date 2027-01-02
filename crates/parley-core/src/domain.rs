//! Chat domain model: sessions, messages and attachments.
//!
//! Message text, titles and file names show up in `Debug` output: never log
//! these types, only their ids.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::clock::UnixMillis;
use crate::llm::Params;
use crate::mcp::{ServerId, ToolOverrides};

/// What a chat is called, also if it has no title.
pub fn shown_title(title: Option<&str>) -> &str {
    title.unwrap_or("New chat")
}

macro_rules! id {
    ($name:ident) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// A new, time-ordered id (UUID v7).
            pub fn generate() -> Self {
                Self(Uuid::now_v7())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

id!(SessionId);
id!(MessageId);
id!(AttachmentId);

/// One chat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    /// `None` = untitled; see [`shown_title`].
    pub title: Option<String>,
    pub created_at: UnixMillis,
    /// Last activity: a message was added or finished.
    pub updated_at: UnixMillis,
    /// `None` = active.
    pub archived_at: Option<UnixMillis>,
    #[serde(flatten)]
    pub settings: SessionSettings,
}

/// What a session sends its messages with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionSettings {
    pub endpoint_id: Option<String>,
    pub model: Option<String>,
    pub system_prompt: Option<String>,
    /// As chosen; kept when the model changes, also what it does not support.
    #[serde(default)]
    pub params: Params,
    #[serde(default, skip_serializing_if = "ToolOverrides::is_empty")]
    pub tools: ToolOverrides,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub session_id: SessionId,
    pub role: Role,
    pub parts: Vec<MessagePart>,
    /// In display order.
    pub attachments: Vec<AttachmentId>,
    pub created_at: UnixMillis,
    pub status: MessageStatus,
    pub usage: Usage,
    /// The model that wrote the message.
    pub model: Option<String>,
}

impl Message {
    /// Its text parts, separated by blank lines.
    pub fn text(&self) -> Cow<'_, str> {
        self.joined(|part| match part {
            MessagePart::Text { text, .. } => Some(text),
            _ => None,
        })
    }

    /// The thinking shown by the model, like [`Self::text`].
    pub fn thinking(&self) -> Cow<'_, str> {
        self.joined(|part| match part {
            MessagePart::Thinking { text, .. } => Some(text),
            _ => None,
        })
    }

    pub fn tool_calls(&self) -> impl Iterator<Item = ToolCallRef<'_>> {
        self.parts.iter().filter_map(|part| match part {
            MessagePart::ToolUse {
                id,
                name,
                input,
                invalid_input,
                ..
            } => Some(ToolCallRef {
                id,
                name,
                input,
                invalid_input: invalid_input.as_deref(),
            }),
            _ => None,
        })
    }

    /// The result of this call of the message before.
    pub fn tool_result(&self, call: &str) -> Option<ToolResultRef<'_>> {
        self.parts.iter().find_map(|part| match part {
            MessagePart::ToolResult {
                tool_use_id,
                content,
                is_error,
                outcome,
                inputs,
                resources,
            } if tool_use_id == call => Some(ToolResultRef {
                content,
                is_error: *is_error,
                outcome: *outcome,
                inputs,
                resources,
            }),
            _ => None,
        })
    }

    fn joined(&self, text: fn(&MessagePart) -> Option<&String>) -> Cow<'_, str> {
        let mut texts = self.parts.iter().filter_map(text).filter(|t| !t.is_empty());
        let first = texts.next().map_or_default(String::as_str);
        texts.fold(first.into(), |all, text| all + "\n\n" + text.as_str())
    }
}

/// See [`MessagePart::ToolUse`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolCallRef<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub input: &'a serde_json::Value,
    pub invalid_input: Option<&'a str>,
}

/// See [`MessagePart::ToolResult`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolResultRef<'a> {
    pub content: &'a [ResultContent],
    pub is_error: bool,
    pub outcome: ToolOutcome,
    pub inputs: &'a [ToolInput],
    pub resources: &'a [ResourceRef],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    /// The results of the calls in the assistant message before it.
    Tool,
}

/// Stored as JSON: new fields must be optional.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessagePart {
    Text {
        text: String,
        /// `None`: written here.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<McpSource>,
    },
    Thinking {
        text: String,
        /// Must go back to the provider unchanged with the text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
        /// The provider returned it encrypted; `signature` has the whole block.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        redacted: bool,
    },
    /// On assistant messages.
    ToolUse {
        /// Unique in the message only.
        id: String,
        name: String,
        input: serde_json::Value,
        /// The arguments as they came if they are no JSON object.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invalid_input: Option<String>,
        /// Must go back unchanged to the model that made the call.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        signatures: Vec<String>,
    },
    /// On tool messages.
    ToolResult {
        tool_use_id: String,
        content: Vec<ResultContent>,
        is_error: bool,
        #[serde(default)]
        outcome: ToolOutcome,
        /// Not for the model.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inputs: Vec<ToolInput>,
        /// For display; the model gets `content`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        resources: Vec<ResourceRef>,
    },
}

impl MessagePart {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            source: None,
        }
    }
}

/// What of an MCP server something is. Stored as JSON: new fields must be optional.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpSource {
    McpResource {
        server_id: ServerId,
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime_type: Option<String>,
    },
    McpPrompt {
        server_id: ServerId,
        name: String,
    },
}

impl McpSource {
    pub fn server(&self) -> &ServerId {
        match self {
            Self::McpResource { server_id, .. } | Self::McpPrompt { server_id, .. } => server_id,
        }
    }
}

/// A resource that a tool's result has or refers to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRef {
    pub server_id: ServerId,
    pub uri: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// The place in the result's content that has it. `None`: it has to be read from
    /// the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded: Option<usize>,
}

impl ResourceRef {
    /// What is before the text of an embedded one in the result.
    pub fn heading(uri: &str) -> String {
        format!("Resource {uri}:\n")
    }

    pub fn source(&self) -> McpSource {
        McpSource::McpResource {
            server_id: self.server_id.clone(),
            uri: self.uri.clone(),
            mime_type: self.mime_type.clone(),
        }
    }
}

/// What a tool's server asked for while the tool ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolInput {
    /// The reply of a model, whether the server got it or not.
    Sampling {
        model: String,
        #[serde(flatten)]
        usage: Usage,
    },
    /// Input in a form that Parley cannot show.
    UnsupportedForm,
    /// It took back what it had asked for.
    CancelledByServer,
}

/// How a tool call ended, for display.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolOutcome {
    #[default]
    Ok,
    Error,
    Denied,
    Stopped,
    NotRun,
    LimitReached,
}

/// Part of a tool's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResultContent {
    Text {
        text: String,
    },
    /// Also listed in [`Message::attachments`], which keeps the file.
    Attachment {
        id: AttachmentId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    Complete,
    /// Still being generated.
    Streaming,
    /// Ended early by the user, a quit or a crash.
    Stopped,
    Failed {
        error: String,
    },
}

/// Token counts; `None` where the provider reported nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

impl From<crate::llm::Usage> for Usage {
    fn from(usage: crate::llm::Usage) -> Self {
        Self {
            input_tokens: usage.input_tokens.map(u64::from),
            output_tokens: usage.output_tokens.map(u64::from),
        }
    }
}

/// A file attached to a message. Its contents are shared by hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: AttachmentId,
    /// Lowercase hex.
    pub sha256: String,
    pub file_name: String,
    pub media_type: String,
    pub byte_size: u64,
    pub kind: AttachmentKind,
    /// `None`: a file of the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<McpSource>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    Image,
    Text,
    Pdf,
    Other,
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;
    use serde_json::json;

    use super::*;
    use crate::llm::ReasoningEffort;

    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + fmt::Debug>(value: &T) {
        let text = serde_json::to_string(value).unwrap();
        assert_eq!(&serde_json::from_str::<T>(&text).unwrap(), value, "{text}");
    }

    fn resource() -> ResourceRef {
        ResourceRef {
            server_id: "s".into(),
            uri: "file:///a".into(),
            name: "a".into(),
            mime_type: None,
            embedded: Some(0),
        }
    }

    fn message(role: Role, parts: Vec<MessagePart>, status: MessageStatus) -> Message {
        Message {
            id: MessageId::generate(),
            session_id: SessionId::generate(),
            role,
            parts,
            attachments: vec![AttachmentId::generate()],
            created_at: 1,
            status,
            usage: Usage {
                input_tokens: Some(3),
                output_tokens: None,
            },
            model: Some("m".into()),
        }
    }

    #[test]
    fn sessions_and_attachments_round_trip() {
        for settings in [
            SessionSettings::default(),
            SessionSettings {
                endpoint_id: Some("e".into()),
                model: Some("m".into()),
                system_prompt: Some("p".into()),
                params: Params {
                    temperature: Some(0.3),
                    max_tokens: Some(100),
                    reasoning: Some(ReasoningEffort::High),
                },
                ..SessionSettings::default()
            },
        ] {
            round_trip(&Session {
                id: SessionId::generate(),
                title: Some("t".into()),
                created_at: 1,
                updated_at: 2,
                archived_at: Some(3),
                settings,
            });
        }
        for kind in [
            AttachmentKind::Image,
            AttachmentKind::Text,
            AttachmentKind::Pdf,
            AttachmentKind::Other,
        ] {
            round_trip(&Attachment {
                id: AttachmentId::generate(),
                sha256: "ab".into(),
                file_name: "a.png".into(),
                media_type: "image/png".into(),
                byte_size: 7,
                kind,
                source: Some(McpSource::McpPrompt {
                    server_id: "s".into(),
                    name: "p".into(),
                }),
            });
        }
    }

    #[test]
    fn messages_round_trip() {
        let thinking = |signature| MessagePart::Thinking {
            text: "hm".into(),
            signature,
            redacted: false,
        };
        round_trip(&message(
            Role::Assistant,
            vec![
                thinking(Some("sig".into())),
                thinking(None),
                MessagePart::text("hi"),
                MessagePart::ToolUse {
                    id: "t1".into(),
                    name: "search".into(),
                    input: json!({"q": [1, "x", null]}),
                    invalid_input: None,
                    signatures: vec!["sig".into()],
                },
                MessagePart::ToolUse {
                    id: "t2".into(),
                    name: "search".into(),
                    input: json!({}),
                    invalid_input: Some("{\"q\":".into()),
                    signatures: vec![],
                },
            ],
            MessageStatus::Failed {
                error: "timeout".into(),
            },
        ));
        round_trip(&message(
            Role::Tool,
            vec![MessagePart::ToolResult {
                tool_use_id: "t1".into(),
                content: vec![
                    ResultContent::Text { text: "r".into() },
                    ResultContent::Attachment {
                        id: AttachmentId::generate(),
                    },
                ],
                is_error: true,
                outcome: ToolOutcome::Denied,
                inputs: vec![
                    ToolInput::Sampling {
                        model: "m".into(),
                        usage: Usage {
                            input_tokens: Some(3),
                            output_tokens: None,
                        },
                    },
                    ToolInput::UnsupportedForm,
                ],
                resources: vec![resource()],
            }],
            MessageStatus::Complete,
        ));
        for status in [MessageStatus::Streaming, MessageStatus::Stopped] {
            round_trip(&message(Role::User, vec![], status));
        }
    }

    /// Stored in the database, so it must not change.
    #[test]
    fn part_format() {
        let parts = [
            MessagePart::text("a"),
            MessagePart::Text {
                text: "a".into(),
                source: Some(resource().source()),
            },
            MessagePart::Thinking {
                text: "b".into(),
                signature: None,
                redacted: false,
            },
            MessagePart::Thinking {
                text: String::new(),
                signature: Some("{}".into()),
                redacted: true,
            },
            MessagePart::ToolUse {
                id: "1".into(),
                name: "n".into(),
                input: json!({}),
                invalid_input: None,
                signatures: vec![],
            },
            MessagePart::ToolResult {
                tool_use_id: "1".into(),
                content: vec![ResultContent::Text { text: "r".into() }],
                is_error: false,
                outcome: ToolOutcome::LimitReached,
                inputs: vec![],
                resources: vec![],
            },
            MessagePart::ToolResult {
                tool_use_id: "2".into(),
                content: vec![],
                is_error: false,
                outcome: ToolOutcome::Ok,
                inputs: vec![
                    ToolInput::Sampling {
                        model: "m".into(),
                        usage: Usage {
                            input_tokens: Some(3),
                            output_tokens: None,
                        },
                    },
                    ToolInput::UnsupportedForm,
                ],
                resources: vec![resource()],
            },
        ];
        assert_eq!(
            serde_json::to_value(parts).unwrap(),
            json!([
                {"type": "text", "text": "a"},
                {
                    "type": "text",
                    "text": "a",
                    "source": {"type": "mcp_resource", "server_id": "s", "uri": "file:///a"}
                },
                {"type": "thinking", "text": "b"},
                {"type": "thinking", "text": "", "signature": "{}", "redacted": true},
                {"type": "tool_use", "id": "1", "name": "n", "input": {}},
                {
                    "type": "tool_result",
                    "tool_use_id": "1",
                    "content": [{"type": "text", "text": "r"}],
                    "is_error": false,
                    "outcome": "limit_reached"
                },
                {
                    "type": "tool_result",
                    "tool_use_id": "2",
                    "content": [],
                    "is_error": false,
                    "outcome": "ok",
                    "inputs": [
                        {
                            "type": "sampling",
                            "model": "m",
                            "input_tokens": 3,
                            "output_tokens": null
                        },
                        {"type": "unsupported_form"},
                    ],
                    "resources": [
                        {"server_id": "s", "uri": "file:///a", "name": "a", "embedded": 0}
                    ]
                },
            ])
        );
    }
}
