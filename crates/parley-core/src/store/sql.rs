//! Domain types as SQL values.
//!
//! Conversion errors end up in logs, so they must not contain the value.

use rusqlite::ToSql;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ValueRef};
use uuid::Uuid;

use crate::domain::{
    AttachmentId, AttachmentKind, MessageId, MessagePart, MessageStatus, Role, SessionId,
};
use crate::llm::Params;
use crate::mcp::ToolOverrides;

fn invalid(what: impl Into<String>) -> FromSqlError {
    FromSqlError::Other(what.into().into())
}

macro_rules! id_as_text {
    ($($id:ident),*) => {$(
        impl ToSql for $id {
            fn to_sql(&self, target: Assign<'_>) -> rusqlite::Result<()> {
                self.to_string().to_sql(target)
            }
        }

        impl FromSql for $id {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                Uuid::parse_str(value.as_str()?)
                    .map(Self)
                    .map_err(|_| invalid(concat!("invalid ", stringify!($id))))
            }
        }
    )*};
}

id_as_text!(SessionId, MessageId, AttachmentId);

macro_rules! enum_as_text {
    ($type:ident { $($variant:ident = $text:literal),* $(,)? }) => {
        impl ToSql for $type {
            fn to_sql(&self, target: Assign<'_>) -> rusqlite::Result<()> {
                match self { $(Self::$variant => $text),* }.to_sql(target)
            }
        }

        impl FromSql for $type {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                match value.as_str()? {
                    $($text => Ok(Self::$variant),)*
                    _ => Err(invalid(concat!("unknown ", stringify!($type)))),
                }
            }
        }
    };
}

enum_as_text!(Role {
    User = "user",
    Assistant = "assistant",
    Tool = "tool",
});

enum_as_text!(AttachmentKind {
    Image = "image",
    Text = "text",
    Pdf = "pdf",
    Other = "other",
});

/// The `status` and `error` columns.
pub(super) fn status_columns(status: &MessageStatus) -> (&'static str, Option<&str>) {
    match status {
        MessageStatus::Complete => ("complete", None),
        MessageStatus::Streaming => ("streaming", None),
        MessageStatus::Stopped => ("stopped", None),
        MessageStatus::Failed { error } => ("failed", Some(error)),
    }
}

/// A failed status has no error text yet: it is in the `error` column.
impl FromSql for MessageStatus {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "complete" => Ok(Self::Complete),
            "streaming" => Ok(Self::Streaming),
            "stopped" => Ok(Self::Stopped),
            "failed" => Ok(Self::Failed {
                error: String::new(),
            }),
            _ => Err(invalid("unknown MessageStatus")),
        }
    }
}

/// The `params` column; `NULL` if all are unset.
pub(super) fn params_column(params: &Params) -> rusqlite::Result<Option<String>> {
    if params.is_default() {
        return Ok(None);
    }
    to_json(params).map(Some)
}

/// Unreadable parameters are unset: the chat matters more.
pub(super) fn params_from(column: Option<String>) -> Params {
    column
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

/// The `tools` column of a session; `NULL` if it uses the defaults.
pub(super) fn tools_column(tools: &ToolOverrides) -> rusqlite::Result<Option<String>> {
    (!tools.is_empty()).then(|| to_json(tools)).transpose()
}

/// Unreadable ones are as the defaults.
pub(super) fn tools_from(column: Option<String>) -> ToolOverrides {
    column
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

pub(super) fn to_json<T: serde::Serialize + ?Sized>(value: &T) -> rusqlite::Result<String> {
    serde_json::to_string(value).map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))
}

/// The `parts` column: a JSON array.
pub(super) struct Parts<T>(pub T);

impl ToSql for Parts<&[MessagePart]> {
    fn to_sql(&self, target: Assign<'_>) -> rusqlite::Result<()> {
        to_json(self.0)?.to_sql(target)
    }
}

impl FromSql for Parts<Vec<MessagePart>> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?)
            .map(Self)
            .map_err(|e| {
                // The error's own text may quote the message.
                invalid(format!("invalid message parts at column {}", e.column()))
            })
    }
}
