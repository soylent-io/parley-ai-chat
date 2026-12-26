//! Chats as JSON, for scripts. The format has a version: only add fields, or
//! change the number.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde_json::{Value, json};

use super::{SessionExport, attachment_name, without_urls};
use crate::clock::UnixMillis;
use crate::domain::{AttachmentId, Message, MessageStatus};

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
    })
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
                    },
                ],
            })
        );
    }
}
