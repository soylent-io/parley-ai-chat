//! A chat for the tests.

use jiff::tz::{TimeZone, offset};

use super::SessionExport;
use crate::clock::UnixMillis;
use crate::domain::{
    Attachment, AttachmentId, AttachmentKind, Message, MessageId, MessagePart, MessageStatus,
    ResultContent, Role, Session, SessionId, SessionSettings, ToolOutcome, Usage,
};

/// 2026-12-01 10:02 at UTC+1.
pub const TIME: UnixMillis = 1_796_115_720_000;

pub fn attachment(sha256: &str, file_name: &str, kind: AttachmentKind) -> Attachment {
    let media_type = match kind {
        AttachmentKind::Image => "image/png",
        _ => "text/plain",
    };
    Attachment {
        id: AttachmentId::generate(),
        sha256: sha256.into(),
        file_name: file_name.into(),
        media_type: media_type.into(),
        byte_size: 1234,
        kind,
        source: None,
    }
}

pub fn message(role: Role, text: &str) -> Message {
    Message {
        id: MessageId::generate(),
        session_id: SessionId::generate(),
        role,
        parts: vec![MessagePart::text(text)],
        attachments: vec![],
        created_at: TIME,
        status: MessageStatus::Complete,
        usage: Usage::default(),
        model: (role == Role::Assistant).then(|| "llama3.2".into()),
    }
}

/// A question, a call, its result and the answer.
pub fn tool_turn() -> Vec<Message> {
    let call = MessagePart::ToolUse {
        id: "1".into(),
        name: "files__read".into(),
        input: serde_json::json!({"path": "secret"}),
        invalid_input: None,
        signatures: vec![],
    };
    let result = MessagePart::ToolResult {
        tool_use_id: "1".into(),
        content: vec![ResultContent::Text {
            text: "secret".into(),
        }],
        is_error: false,
        outcome: ToolOutcome::Ok,
        inputs: vec![],
        resources: vec![],
    };
    let with = |role, part| Message {
        parts: vec![part],
        ..message(role, "")
    };
    vec![
        message(Role::User, "Read it"),
        with(Role::Assistant, call),
        with(Role::Tool, result),
        message(Role::Assistant, "It says hi."),
    ]
}

pub fn export(messages: Vec<Message>, attachments: Vec<Attachment>) -> SessionExport {
    SessionExport {
        session: Session {
            id: SessionId::generate(),
            title: Some("Parser ideas".into()),
            created_at: TIME,
            updated_at: TIME + 60_000,
            archived_at: None,
            settings: SessionSettings {
                endpoint_id: Some("local".into()),
                model: Some("llama3.2".into()),
                system_prompt: Some("Be brief.".into()),
                ..SessionSettings::default()
            },
        },
        messages,
        attachments: attachments.into_iter().map(|a| (a.id, a)).collect(),
        endpoint_name: Some("My Ollama".into()),
        exported_at: TIME + 3_600_000,
        time_zone: TimeZone::fixed(offset(1)),
    }
}

/// A question with two images of the same name and a text file, a reply with
/// thinking and one that was stopped in a code block.
pub fn chat() -> SessionExport {
    let files = vec![
        attachment("aa", "my shot.png", AttachmentKind::Image),
        attachment("bb", "my shot.png", AttachmentKind::Image),
        attachment("cc", "notes.txt", AttachmentKind::Text),
    ];
    let mut question = message(Role::User, "What is *this*?");
    question.attachments = files.iter().map(|file| file.id).collect();
    let mut answer = message(Role::Assistant, "A **parser**.");
    answer.parts.insert(
        0,
        MessagePart::Thinking {
            text: "Looks like a parser.".into(),
            signature: Some("secret-signature".into()),
            redacted: false,
        },
    );
    answer.usage = Usage {
        input_tokens: Some(12),
        output_tokens: None,
    };
    let mut stopped = message(Role::Assistant, "```rust\nfn main() {");
    stopped.status = MessageStatus::Stopped;
    let mut failed = message(Role::Assistant, "");
    failed.parts.clear();
    failed.model = Some("other".into());
    failed.status = MessageStatus::Failed {
        error: "Cannot reach it.\ntimeout".into(),
    };
    let more = message(Role::User, "Go on");
    export(vec![question, answer, more, stopped, failed], files)
}
