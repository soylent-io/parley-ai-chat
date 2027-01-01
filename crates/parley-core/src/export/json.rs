//! Chats as JSON, for scripts. The format has a version: only add fields, or
//! change the number.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde_json::{Value, json};

use super::{SessionExport, attachment_name, without_urls};
use crate::clock::UnixMillis;
use crate::domain::{AttachmentId, Message, MessagePart, MessageStatus, ResultContent};

/// `paths` as for [`session_markdown`](super::session_markdown).
pub fn session_json(export: &SessionExport, paths: &BTreeMap<AttachmentId, String>) -> String {
    let session = &export.session;
    let messages = export.messages.iter();
    let messages: Vec<_> = messages.map(|m| message(export, m, paths)).collect();
    let json = json!({
        "format": "parley-session",
        "version": 1,
        "exported_at": time(export.exported_at),
        "session": {
            "title": session.title,
            "created_at": time(session.created_at),
            "updated_at": time(session.updated_at),
            "endpoint_name": export.endpoint_name,
            "model": session.settings.model,
            "system_prompt": session.settings.system_prompt,
        },
        "messages": messages,
    });
    format!("{json:#}\n")
}

fn message(
    export: &SessionExport,
    message: &Message,
    paths: &BTreeMap<AttachmentId, String>,
) -> Value {
    let (status, error) = match &message.status {
        MessageStatus::Complete => ("complete", None),
        MessageStatus::Streaming => ("streaming", None),
        MessageStatus::Stopped => ("stopped", None),
        MessageStatus::Failed { error } => ("failed", Some(without_urls(error))),
    };
    let thinking = message.thinking();
    let attachments = export.attachments_of(message).map(|file| {
        json!({
            "name": attachment_name(file),
            "media_type": file.media_type,
            "size": file.byte_size,
            "sha256": file.sha256,
            "path": paths.get(&file.id),
        })
    });
    let calls = message.tool_calls().map(|call| {
        json!({
            "id": call.id,
            "name": call.name,
            "arguments": call.input,
            "invalid_arguments": call.invalid_input,
        })
    });
    let results = message.parts.iter().filter_map(|part| match part {
        MessagePart::ToolResult {
            tool_use_id,
            content,
            is_error,
            outcome,
            inputs: _,
        } => Some(json!({
            "call_id": tool_use_id,
            "outcome": outcome,
            "is_error": is_error,
            "content": content.iter().map(|c| result_content(export, c, paths)).collect::<Vec<_>>(),
        })),
        _ => None,
    });
    json!({
        "role": message.role,
        "created_at": time(message.created_at),
        "status": status,
        "error": error,
        "model": message.model,
        "text": message.text(),
        "thinking": (!thinking.is_empty()).then_some(thinking),
        "usage": message.usage,
        "attachments": attachments.collect::<Vec<_>>(),
        "tool_calls": calls.collect::<Vec<_>>(),
        "tool_results": results.collect::<Vec<_>>(),
    })
}

fn result_content(
    export: &SessionExport,
    content: &ResultContent,
    paths: &BTreeMap<AttachmentId, String>,
) -> Value {
    match content {
        ResultContent::Text { text } => json!({"type": "text", "text": text}),
        ResultContent::Attachment { id } => json!({
            "type": "attachment",
            "name": export.attachments.get(id).map(attachment_name),
            "path": paths.get(id),
        }),
    }
}

/// RFC 3339 in UTC.
fn time(at: UnixMillis) -> String {
    Timestamp::from_millisecond(at)
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::samples;

    #[test]
    fn tool_calls_and_results() {
        let mut export = samples::export(samples::tool_turn(), vec![]);
        for part in &mut export.messages[1].parts {
            if let MessagePart::ToolUse { signatures, .. } = part {
                signatures.push("secret-signature".into());
            }
        }
        let text = session_json(&export, &BTreeMap::new());
        assert!(!text.contains("secret-signature"));
        let json: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            json["messages"][1]["tool_calls"],
            json!([{
                "id": "1",
                "name": "files__read",
                "arguments": {"path": "secret"},
                "invalid_arguments": null,
            }])
        );
        assert_eq!(
            json["messages"][2]["tool_results"],
            json!([{
                "call_id": "1",
                "outcome": "ok",
                "is_error": false,
                "content": [{"type": "text", "text": "secret"}],
            }])
        );
    }

    #[test]
    fn whole_chat() {
        let mut export = samples::chat();
        export.messages.truncate(2);
        let ids = export.messages[0].attachments.split_off(1);
        let id = export.messages[0].attachments[0];
        export.messages[0].attachments.push(ids[1]);
        let paths = [(id, "P_files/my shot.png".to_owned())].into();
        let text = session_json(&export, &paths);
        assert!(!text.contains("secret-signature"));
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({
                "format": "parley-session",
                "version": 1,
                "exported_at": "2026-12-01T10:02:00Z",
                "session": {
                    "title": "Parser ideas",
                    "created_at": "2026-12-01T09:02:00Z",
                    "updated_at": "2026-12-01T09:03:00Z",
                    "endpoint_name": "My Ollama",
                    "model": "llama3.2",
                    "system_prompt": "Be brief.",
                },
                "messages": [
                    {
                        "role": "user",
                        "created_at": "2026-12-01T09:02:00Z",
                        "status": "complete",
                        "error": null,
                        "model": null,
                        "text": "What is *this*?",
                        "thinking": null,
                        "usage": { "input_tokens": null, "output_tokens": null },
                        "attachments": [
                            {
                                "name": "my shot.png",
                                "media_type": "image/png",
                                "size": 1234,
                                "sha256": "aa",
                                "path": "P_files/my shot.png",
                            },
                            {
                                "name": "notes.txt",
                                "media_type": "text/plain",
                                "size": 1234,
                                "sha256": "cc",
                                "path": null,
                            },
                        ],
                        "tool_calls": [],
                        "tool_results": [],
                    },
                    {
                        "role": "assistant",
                        "created_at": "2026-12-01T09:02:00Z",
                        "status": "complete",
                        "error": null,
                        "model": "llama3.2",
                        "text": "A **parser**.",
                        "thinking": "Looks like a parser.",
                        "usage": { "input_tokens": 12, "output_tokens": null },
                        "attachments": [],
                        "tool_calls": [],
                        "tool_results": [],
                    },
                ],
            })
        );
    }
}
