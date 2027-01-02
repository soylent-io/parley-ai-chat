//! Durable store for sessions, messages and attachments, and a cache of model
//! lists.
//!
//! One SQLite database (`parley.sqlite3`) plus attachment contents as files
//! named by their SHA-256 in `attachments/`, both in the platform data dir.
//!
//! # Order
//!
//! - Messages of a session are ordered by when they were appended.
//! - Active sessions are listed by [`Session::updated_at`], the pinned ones before
//!   the others, and archived ones by [`Session::archived_at`], newest first.
//! - `updated_at` changes when a message is appended and when its status leaves
//!   [`MessageStatus::Streaming`]; never on rename, pin, unpin, archive,
//!   unarchive or a settings change.
//!
//! # Calls
//!
//! [`Store`] is cheap to clone. Its calls run on the store's own thread, one at a
//! time in the order they are made. A call is made by calling the method, not by
//! awaiting the result, and runs even if the result is dropped. So the last
//! [`Store::update_message`] called for a message wins, and [`Store::close`]
//! before exiting waits for everything called until then.

mod files;
mod inner;
mod lock;
mod migrations;
mod sql;

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use futures::FutureExt;
use futures::future::BoxFuture;
use tokio::sync::oneshot;

use crate::clock::{SystemClock, UnixMillis};
use crate::domain::{
    Attachment, AttachmentId, AttachmentKind, McpSource, Message, MessageId, MessagePart,
    MessageStatus, Role, Session, SessionId, SessionSettings, Usage,
};
use crate::endpoint::EndpointId;
use crate::mcp::{ServerId, ToolCache};
use crate::model_list::ModelList;
use crate::search::{Query, Span};
use files::AttachmentFiles;
use inner::StoreInner;

pub type Result<T> = std::result::Result<T, StoreError>;

/// The database file in the data dir.
pub fn database_path(data_dir: &Path) -> PathBuf {
    data_dir.join("parley.sqlite3")
}

/// Recent changes, not yet in the database file.
fn wal_path(data_dir: &Path) -> PathBuf {
    data_dir.join("parley.sqlite3-wal")
}

fn attachments_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("attachments")
}

/// Opens a file for writing; if missing, it is created unreadable for other users.
fn open_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Never contains chat content.
#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Io(io::Error),
    /// The database was written by a newer app version.
    NewerSchema {
        found: u32,
        supported: u32,
    },
    /// Another process has the store open.
    InUse,
    /// No session or message with this id.
    NotFound,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
            Self::NewerSchema { found, supported } => write!(
                f,
                "the database was created by a newer version of Parley \
                 (schema {found}, this version supports up to {supported})"
            ),
            Self::InUse => f.write_str("another running Parley is using the chats"),
            Self::NotFound => f.write_str("not found"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(e) => Some(e),
            Self::Io(e) => Some(e),
            Self::NewerSchema { .. } | Self::InUse | Self::NotFound => None,
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFilter {
    Active,
    Archived,
}

/// A place in a session list. Lists are in descending order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    /// Only in the active list.
    pinned: bool,
    at: UnixMillis,
    id: SessionId,
}

impl Cursor {
    /// Whether more pinned sessions may follow.
    pub fn is_among_pinned(&self) -> bool {
        self.pinned
    }
}

/// A row in the session list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: SessionId,
    /// `None` = untitled.
    pub title: Option<String>,
    pub updated_at: UnixMillis,
    pub archived_at: Option<UnixMillis>,
    /// Kept while archived.
    pub pinned: bool,
    pub has_messages: bool,
}

impl SessionSummary {
    /// Its place in the list it belongs to.
    pub fn cursor(&self) -> Cursor {
        Cursor {
            pinned: self.pinned && self.archived_at.is_none(),
            at: self.archived_at.unwrap_or(self.updated_at),
            id: self.id,
        }
    }
}

/// Part of a session list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPage {
    pub sessions: Vec<SessionSummary>,
    /// Continues the list; `None` at its end.
    pub next: Option<Cursor>,
}

/// A session found by [`Store::search`], with where its best match is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub session: SessionSummary,
    /// Empty for an untitled session.
    pub title: Vec<Span>,
    /// The best matching message and a line of its text; `None` if the title
    /// matches.
    pub message: Option<(MessageId, Vec<Span>)>,
}

/// A message to append.
#[derive(Debug, Clone, PartialEq)]
pub struct NewMessage {
    pub role: Role,
    pub parts: Vec<MessagePart>,
    /// Added with [`Store::add_attachment`], each at most once.
    pub attachments: Vec<AttachmentId>,
    pub status: MessageStatus,
    /// The model that writes the message.
    pub model: Option<String>,
}

impl NewMessage {
    /// A complete message without attachments.
    pub fn text(role: Role, text: impl Into<String>) -> Self {
        Self {
            role,
            parts: vec![MessagePart::text(text)],
            attachments: vec![],
            status: MessageStatus::Complete,
            model: None,
        }
    }

    /// The user's; the text may be blank if there are attachments.
    pub fn from_user(text: &str, attachments: Vec<AttachmentId>) -> Self {
        let mut message = Self {
            attachments,
            ..Self::text(Role::User, text)
        };
        if text.trim().is_empty() {
            message.parts.clear();
        }
        message
    }
}

/// The start of a turn, for [`Store::begin_turn`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewTurn {
    /// Replace those of the session.
    pub settings: Option<SessionSettings>,
    /// Only for a session without one.
    pub title: Option<String>,
    /// Delete this message and those after it, with the attachments only they
    /// refer to.
    pub delete_from: Option<MessageId>,
    /// Change a message that stays.
    pub edit: Option<MessageEdit>,
    /// The user's, or those of a prompt; the last is answered. None to answer again.
    pub messages: Vec<NewMessage>,
    /// Writes the reply.
    pub model: String,
}

/// The new content of a user message, which keeps its place and time.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageEdit {
    pub id: MessageId,
    pub text: String,
    /// Those it keeps, in display order. The others are deleted unless another
    /// message refers to them.
    pub attachments: Vec<AttachmentId>,
}

impl MessageEdit {
    /// Without a blank text, which providers may reject.
    pub fn parts(&self) -> Vec<MessagePart> {
        if self.text.trim().is_empty() {
            return vec![];
        }
        vec![MessagePart::text(&self.text)]
    }
}

/// What [`Store::begin_turn`] added.
#[derive(Debug, Clone, PartialEq)]
pub struct BegunTurn {
    pub messages: Vec<Message>,
    /// Empty, with status `Streaming`.
    pub reply: Message,
}

/// Replaces these fields of a message.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageUpdate {
    pub parts: Vec<MessagePart>,
    pub status: MessageStatus,
    pub usage: Usage,
}

/// Contents of a new attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentSource {
    Bytes(Vec<u8>),
    /// Copied; the original stays where it is.
    Path(PathBuf),
}

/// What is known about a new attachment besides its contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub file_name: String,
    pub media_type: String,
    pub kind: AttachmentKind,
    pub source: Option<McpSource>,
}

/// The result of a call; see [Calls](self#calls).
pub type Reply<T> = BoxFuture<'static, Result<T>>;

type Call = Box<dyn FnOnce(&mut StoreInner) + Send>;

/// Handle to the store; see the [module documentation](self).
#[derive(Clone)]
pub struct Store {
    calls: mpsc::Sender<Call>,
    files: AttachmentFiles,
}

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

/// Runs the calls until every handle is dropped.
fn serve(mut inner: StoreInner, calls: mpsc::Receiver<Call>) {
    for call in calls {
        // The panicking call rolled its transaction back; its caller gets an error.
        if catch_unwind(AssertUnwindSafe(|| call(&mut inner))).is_err() {
            tracing::error!("store call panicked");
        }
    }
}

impl Store {
    /// Opens or creates the store, which only one process can have open: waits
    /// for one that is quitting, migrates the database, marks messages still
    /// streaming as stopped and removes unused attachments. Blocks.
    pub fn open(data_dir: &Path) -> Result<Self> {
        let inner = StoreInner::open(data_dir, Arc::new(SystemClock))?;
        let files = inner.files.clone();
        let (calls, queue) = mpsc::channel();
        std::thread::Builder::new()
            .name("store".into())
            .spawn(move || serve(inner, queue))?;
        Ok(Self { calls, files })
    }

    fn run<T: Send + 'static>(
        &self,
        call: impl FnOnce(&mut StoreInner) -> Result<T> + Send + 'static,
    ) -> Reply<T> {
        let (reply, result) = oneshot::channel();
        // Without the thread `reply` is dropped, which is an error below.
        let _ = self.calls.send(Box::new(move |inner| {
            let _ = reply.send(call(inner));
        }));
        async move {
            result
                .await
                .unwrap_or_else(|_| Err(io::Error::other("the store call failed").into()))
        }
        .boxed()
    }

    /// To be awaited before the process exits: finishes when every call made
    /// before it has, and leaves the database in a single file.
    pub fn close(&self) -> Reply<()> {
        self.run(|s| {
            s.checkpoint();
            Ok(())
        })
    }

    /// Creates an untitled active session.
    pub fn create_session(&self, settings: SessionSettings) -> Reply<Session> {
        self.run(move |s| s.create_session(settings))
    }

    /// The session for a new chat, with these settings: the latest active one
    /// without messages, or else a new one.
    pub fn empty_session(&self, settings: SessionSettings) -> Reply<SessionSummary> {
        self.run(move |s| s.empty_session(settings))
    }

    pub fn session(&self, id: SessionId) -> Reply<Session> {
        self.run(move |s| s.session(id))
    }

    /// Up to `limit` sessions following `after`, or the first ones. Sessions
    /// that move while the list is read are not repeated, but one that moves to
    /// the top before it was listed is missed.
    pub fn list_sessions(
        &self,
        filter: SessionFilter,
        after: Option<Cursor>,
        limit: u32,
    ) -> Reply<SessionPage> {
        self.run(move |s| s.list_sessions(filter, after, limit))
    }

    /// The session's current row in the list.
    pub fn session_summary(&self, id: SessionId) -> Reply<SessionSummary> {
        self.run(move |s| s.session_summary(id))
    }

    /// Up to `limit` active and archived sessions whose title or one of whose
    /// messages has all words of the query: those whose title matches, the latest
    /// first, then the best matching messages.
    pub fn search(&self, query: Query, limit: usize) -> Reply<Vec<SearchHit>> {
        self.run(move |s| s.search(&query, limit))
    }

    pub fn count_archived(&self) -> Reply<u64> {
        self.run(|s| s.count_archived())
    }

    pub fn rename_session(&self, id: SessionId, title: String) -> Reply<()> {
        self.run(move |s| s.rename_session(id, &title))
    }

    pub fn update_session_settings(&self, id: SessionId, settings: SessionSettings) -> Reply<()> {
        self.run(move |s| s.update_session_settings(id, &settings))
    }

    pub fn set_pinned(&self, id: SessionId, pinned: bool) -> Reply<()> {
        self.run(move |s| s.set_pinned(id, pinned))
    }

    /// Archiving an archived session changes nothing.
    pub fn archive_session(&self, id: SessionId) -> Reply<()> {
        self.run(move |s| s.archive_session(id))
    }

    pub fn unarchive_session(&self, id: SessionId) -> Reply<()> {
        self.run(move |s| s.unarchive_session(id))
    }

    /// Permanently removes the session, its messages and attachments. Contents
    /// other attachments share are kept.
    pub fn delete_session(&self, id: SessionId) -> Reply<()> {
        self.run(move |s| s.delete_session(id))
    }

    /// Adds a message at the end of the session.
    pub fn append_message(&self, session: SessionId, message: NewMessage) -> Reply<Message> {
        self.run(move |s| s.append_message(session, message))
    }

    /// Adds messages at the end of the session, all or none. `title`: as in
    /// [`NewTurn`].
    pub fn append_messages(
        &self,
        session: SessionId,
        title: Option<String>,
        messages: Vec<NewMessage>,
    ) -> Reply<Vec<Message>> {
        self.run(move |s| s.append_messages(session, title.as_deref(), messages))
    }

    /// Saves a partial or finished message.
    pub fn update_message(&self, id: MessageId, update: MessageUpdate) -> Reply<()> {
        self.run(move |s| s.update_message(id, &update))
    }

    /// Adds or replaces the results of a reply's tool calls, which are the last
    /// message of the session, and its attachments.
    pub fn save_tool_results(&self, message: Message) -> Reply<()> {
        self.run(move |s| s.save_tool_results(&message))
    }

    /// Adds the user's message, if any, and an empty reply, with the changes that
    /// belong to them. After an error nothing has changed.
    pub fn begin_turn(&self, session: SessionId, turn: NewTurn) -> Reply<BegunTurn> {
        self.run(move |s| s.begin_turn(session, turn))
    }

    /// The session's messages in order; empty if there is no such session.
    pub fn list_messages(&self, session: SessionId) -> Reply<Vec<Message>> {
        self.run(move |s| s.list_messages(session))
    }

    /// Stores a file for a message to be appended. If no message refers to it,
    /// it is removed at the first start after 24 h.
    ///
    /// Unlike the other calls this one only starts when awaited, on a tokio
    /// blocking thread: copying a large file must not hold up other calls.
    pub async fn add_attachment(
        &self,
        source: AttachmentSource,
        info: AttachmentInfo,
    ) -> Result<Attachment> {
        let files = self.files.clone();
        let contents = tokio::task::spawn_blocking(move || files.stage(source))
            .await
            .map_err(io::Error::from)??;
        self.run(move |s| s.add_attachment(info, contents)).await
    }

    /// Removes attachments that will not be sent. Those a message refers to stay.
    pub fn discard_attachments(&self, ids: Vec<AttachmentId>) -> Reply<()> {
        self.run(move |s| s.discard_attachments(&ids))
    }

    /// The attachments of all messages in the session, in no particular order.
    pub fn list_attachments(&self, session: SessionId) -> Reply<Vec<Attachment>> {
        self.run(move |s| s.list_attachments(session))
    }

    /// The cached model lists of all endpoints.
    pub fn model_lists(&self) -> Reply<Vec<(EndpointId, ModelList)>> {
        self.run(|s| s.model_lists())
    }

    /// Replaces the endpoint's list.
    pub fn save_model_list(&self, endpoint: EndpointId, list: ModelList) -> Reply<()> {
        self.run(move |s| s.save_model_list(&endpoint, &list))
    }

    pub fn delete_model_list(&self, endpoint: EndpointId) -> Reply<()> {
        self.run(move |s| s.delete_model_list(&endpoint))
    }

    /// What is known of the tools of all MCP servers.
    pub fn tool_caches(&self) -> Reply<Vec<(ServerId, ToolCache)>> {
        self.run(|s| s.tool_caches())
    }

    /// Replaces the server's.
    pub fn save_tool_cache(&self, server: ServerId, cache: ToolCache) -> Reply<()> {
        self.run(move |s| s.save_tool_cache(&server, &cache))
    }

    pub fn delete_tool_cache(&self, server: ServerId) -> Reply<()> {
        self.run(move |s| s.delete_tool_cache(&server))
    }

    /// The file with the attachment's contents; read-only for callers.
    pub fn attachment_path(&self, attachment: &Attachment) -> PathBuf {
        self.files.path(&attachment.sha256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_panicking_call_fails_alone() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let failed: Reply<()> = store.run(|_| panic!("test call"));
        assert!(matches!(failed.await, Err(StoreError::Io(_))));
        store.close().await.unwrap();
    }
}
