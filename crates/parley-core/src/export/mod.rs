//! Files made from chats: names, Markdown, JSON, the content of PDFs, and writing
//! them. No Typst and no dialogs.

mod json;
mod markdown;
mod names;
mod pdf;
mod write;

use std::collections::HashMap;

use jiff::tz::TimeZone;

use crate::chat::split_error;
use crate::clock::UnixMillis;
use crate::domain::{
    Attachment, AttachmentId, Message, MessagePart, MessageStatus, Role, Session, SessionId,
    shown_title,
};
use crate::endpoint::Endpoint;
use crate::format::local_time;
use crate::store::{Store, StoreError};

pub use markdown::message_markdown;
pub use names::{attachment_name, code_file_name, file_name};
pub use pdf::{Block, Entry, Inline, Paper, PdfDocument, Scope, paper_for_locale, pdf_document};
pub use write::{Target, write_file, write_session, write_unless};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Json,
}

/// A chat as it is stored, to be exported.
#[derive(Debug, Clone)]
pub struct SessionExport {
    pub session: Session,
    pub messages: Vec<Message>,
    pub attachments: HashMap<AttachmentId, Attachment>,
    pub endpoint_name: Option<String>,
    pub exported_at: UnixMillis,
    /// Of the times people read.
    pub time_zone: TimeZone,
}

impl SessionExport {
    pub async fn load(
        store: &Store,
        id: SessionId,
        endpoints: &[Endpoint],
        exported_at: UnixMillis,
        time_zone: TimeZone,
    ) -> Result<Self, StoreError> {
        let session = store.session(id).await?;
        let messages = store.list_messages(id).await?;
        let attachments = store.list_attachments(id).await?;
        let id = session.settings.endpoint_id.as_deref();
        let endpoint = endpoints
            .iter()
            .find(|endpoint| Some(endpoint.id.as_str()) == id);
        Ok(Self {
            endpoint_name: endpoint.map(|endpoint| endpoint.name.clone()),
            session,
            messages,
            attachments: attachments
                .into_iter()
                .map(|file| (file.id, file))
                .collect(),
            exported_at,
            time_zone,
        })
    }

    pub fn title(&self) -> &str {
        shown_title(self.session.title.as_deref())
    }

    /// Those of a message that are known.
    pub fn attachments_of<'a>(
        &'a self,
        message: &'a Message,
    ) -> impl Iterator<Item = &'a Attachment> {
        let ids = message.attachments.iter();
        ids.filter_map(|id| self.attachments.get(id))
    }

    fn time(&self, at: UnixMillis) -> String {
        local_time(at, &self.time_zone, "%Y-%m-%d %H:%M")
    }
}

/// "Parser ideas - reply 2026-12-01 1002.md"
pub fn message_file_name(title: &str, message: &Message, tz: &TimeZone, extension: &str) -> String {
    let role = match message.role {
        Role::User => "message",
        Role::Assistant => "reply",
        Role::Tool => "tool",
    };
    let time = local_time(message.created_at, tz, "%Y-%m-%d %H%M");
    names::name_with_ending(title, &format!(" - {role} {time}"), extension)
}

/// The tools the message calls. Arguments and results are only in the JSON.
fn called_tools(message: &Message) -> impl Iterator<Item = &str> {
    message.parts.iter().filter_map(|part| match part {
        MessagePart::ToolUse { name, .. } => Some(name.as_str()),
        _ => None,
    })
}

/// Results of tools have only their files to show.
fn is_shown(message: &Message) -> bool {
    message.role != Role::Tool || !message.attachments.is_empty()
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::User => "You",
        Role::Assistant => "Assistant",
        Role::Tool => "Tool",
    }
}

/// How a reply ended, if there is something to say about it.
fn ending(status: &MessageStatus) -> Option<String> {
    match status {
        MessageStatus::Complete => None,
        MessageStatus::Streaming => Some("Not finished".into()),
        MessageStatus::Stopped => Some("Stopped".into()),
        MessageStatus::Failed { error } => {
            let error = without_urls(error);
            let (sentence, details) = split_error(&error);
            let details = details.map(|details| format!(" ({details})"));
            Some(format!("Failed: {sentence}{}", details.unwrap_or_default()))
        }
    }
}

/// Errors name the address of the endpoint as it was typed, which may be private.
fn without_urls(error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    let mut text = String::new();
    let mut from = 0;
    while let Some(start) = lower[from..].find("http").map(|at| from + at) {
        let is_end = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | '>' | '`' | ',');
        let rest = &lower[start..];
        let end = start + rest.find(is_end).unwrap_or(rest.len());
        let (scheme, address) = lower[start..end].split_once(':').unwrap_or_default();
        let is_url = matches!(scheme, "http" | "https") && !address.is_empty();
        text.push_str(&error[from..start]);
        if is_url {
            text.push('…');
            from = end;
        } else {
            from = start + "http".len();
            text.push_str(&error[start..from]);
        }
    }
    text + &error[from..]
}

#[cfg(any(test, feature = "test-support"))]
pub mod samples;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_left_out_of_errors() {
        for (error, expected) in [
            ("No connection", "No connection"),
            ("http: failed, HTTPS error", "http: failed, HTTPS error"),
            ("http/1.1:https://nas/v1", "http/1.1:…"),
            ("at HTTP://nas:1/v1 or http:nas", "at … or …"),
            (
                "Cannot reach https://a.example/v1 now.\nurl (http://b:1/x)",
                "Cannot reach … now.\nurl (…)",
            ),
        ] {
            assert_eq!(without_urls(error), expected);
        }
    }
}
