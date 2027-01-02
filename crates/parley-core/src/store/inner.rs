//! Synchronous store operations.

mod search;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use super::files::{AttachmentFiles, Staged};
use super::sql::{Parts, json_or_default, params_column, status_columns, to_json, tools_column};
use super::{
    AttachmentInfo, BegunTurn, Cursor, MessageEdit, MessageUpdate, NewMessage, NewTurn, Result,
    SessionFilter, SessionPage, SessionSummary, StoreError, attachments_dir, database_path, lock,
    migrations, open_private, wal_path,
};
use crate::clock::{Clock, UnixMillis};
use crate::domain::{
    Attachment, AttachmentId, Message, MessageId, MessagePart, MessageStatus, Role, Session,
    SessionId, SessionSettings, Usage,
};
use crate::endpoint::EndpointId;
use crate::mcp::{ServerId, ToolCache};
use crate::model_list::ModelList;

/// Attachments added for a message that was never sent are kept this long.
const UNLINKED_ATTACHMENT_AGE: UnixMillis = 24 * 60 * 60 * 1000;

/// The start of a query for [`summary`].
macro_rules! select_summary {
    () => {
        "SELECT *, EXISTS (SELECT 1 FROM messages WHERE session_id = sessions.id) AS has_messages
         FROM sessions"
    };
}

pub(super) struct StoreInner {
    conn: Connection,
    pub(super) files: AttachmentFiles,
    clock: Arc<dyn Clock>,
    /// Released last.
    _lock: File,
}

impl StoreInner {
    /// Migrates, then cleans up after a crash.
    pub fn open(data_dir: &Path, clock: Arc<dyn Clock>) -> Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let lock = lock::acquire(&data_dir.join("parley.lock"), lock::WAIT)?;
        let database = database_path(data_dir);
        let attachments = attachments_dir(data_dir);
        if is_missing_or_empty(&database)? {
            // The user may bring the old database back: SQLite would delete its
            // WAL and the sweep its attachments.
            for path in [&wal_path(data_dir), &attachments] {
                set_aside(path, clock.now())?;
            }
        }
        open_private(&database)?;
        let mut conn = Connection::open(database)?;
        migrations::check_version(&conn)?;
        migrations::prepare(&mut conn)?;
        let files = AttachmentFiles::create(attachments)?;
        let store = Self {
            conn,
            files,
            clock,
            _lock: lock,
        };
        store.stop_interrupted_messages()?;
        store.sweep_attachments()?;
        Ok(store)
    }

    fn stop_interrupted_messages(&self) -> Result<()> {
        let count = self.conn.execute(
            "UPDATE messages SET status = 'stopped' WHERE status = 'streaming'",
            [],
        )?;
        if count > 0 {
            tracing::info!(count, "interrupted messages marked as stopped");
        }
        Ok(())
    }

    /// Removes attachments that were never sent and files without a row.
    fn sweep_attachments(&self) -> Result<()> {
        let records = self.conn.execute(
            "DELETE FROM attachments
             WHERE created_at < ?1
                 AND id NOT IN (SELECT attachment_id FROM message_attachments)",
            [self.clock.now() - UNLINKED_ATTACHMENT_AGE],
        )?;
        let referenced = self
            .conn
            .prepare("SELECT DISTINCT sha256 FROM attachments")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<HashSet<String>>>()?;
        // As in `delete_session`: a power failure must not undo the deletes.
        if !self.checkpoint() {
            return Ok(());
        }
        match self.files.sweep(&referenced) {
            Ok(files) if records + files > 0 => {
                tracing::info!(records, files, "unused attachments removed");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "attachment files not swept"),
        }
        Ok(())
    }

    /// Moves the WAL into the database file and empties it. Fails while another
    /// program reads the database, without waiting for it.
    pub fn checkpoint(&self) -> bool {
        let busy = self.conn.busy_timeout(Duration::ZERO).and_then(|()| {
            self.conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
        });
        let _ = self.conn.busy_timeout(migrations::BUSY_TIMEOUT);
        let done = matches!(busy, Ok(false));
        if !done {
            tracing::warn!(?busy, "checkpoint failed");
        }
        done
    }

    fn transaction(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    pub fn create_session(&self, settings: SessionSettings) -> Result<Session> {
        let now = self.clock.now();
        let session = Session {
            id: SessionId::generate(),
            title: None,
            created_at: now,
            updated_at: now,
            archived_at: None,
            settings,
        };
        self.conn.execute(
            "INSERT INTO sessions (id, created_at, updated_at, endpoint_id, model, system_prompt, params,
                                   tools)
             VALUES (?1, ?2, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                session.id,
                now,
                session.settings.endpoint_id,
                session.settings.model,
                session.settings.system_prompt,
                params_column(&session.settings.params)?,
                tools_column(&session.settings.tools)?,
            ],
        )?;
        Ok(session)
    }

    pub fn empty_session(&self, settings: SessionSettings) -> Result<SessionSummary> {
        let empty = self
            .conn
            .prepare_cached(concat!(
                select_summary!(),
                " WHERE archived_at IS NULL AND NOT has_messages
                  ORDER BY updated_at DESC, id DESC LIMIT 1"
            ))?
            .query_row([], summary)
            .optional()?;
        if let Some(empty) = empty {
            self.update_session_settings(empty.id, &settings)?;
            return Ok(empty);
        }
        self.session_summary(self.create_session(settings)?.id)
    }

    pub fn session_summary(&self, id: SessionId) -> Result<SessionSummary> {
        self.conn
            .prepare_cached(concat!(select_summary!(), " WHERE id = ?1"))?
            .query_row([id], summary)
            .optional()?
            .ok_or(StoreError::NotFound)
    }

    pub fn count_archived(&self) -> Result<u64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM sessions WHERE archived_at IS NOT NULL",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn session(&self, id: SessionId) -> Result<Session> {
        self.conn
            .prepare_cached("SELECT * FROM sessions WHERE id = ?1")?
            .query_row([id], |row| {
                Ok(Session {
                    id: row.get("id")?,
                    title: row.get("title")?,
                    created_at: row.get("created_at")?,
                    updated_at: row.get("updated_at")?,
                    archived_at: row.get("archived_at")?,
                    settings: SessionSettings {
                        endpoint_id: row.get("endpoint_id")?,
                        model: row.get("model")?,
                        system_prompt: row.get("system_prompt")?,
                        params: json_or_default(row.get("params")?),
                        tools: json_or_default(row.get("tools")?),
                    },
                })
            })
            .optional()?
            .ok_or(StoreError::NotFound)
    }

    pub fn rename_session(&self, id: SessionId, title: &str) -> Result<()> {
        found(self.conn.execute(
            "UPDATE sessions SET title = ?2 WHERE id = ?1",
            params![id, title],
        )?)
    }

    pub fn update_session_settings(&self, id: SessionId, settings: &SessionSettings) -> Result<()> {
        write_settings(&self.conn, id, settings)
    }

    pub fn set_pinned(&self, id: SessionId, pinned: bool) -> Result<()> {
        found(self.conn.execute(
            "UPDATE sessions SET pinned = ?2 WHERE id = ?1",
            params![id, pinned],
        )?)
    }

    pub fn archive_session(&self, id: SessionId) -> Result<()> {
        // Archiving again keeps the first time.
        found(self.conn.execute(
            "UPDATE sessions SET archived_at = coalesce(archived_at, ?2) WHERE id = ?1",
            params![id, self.clock.now()],
        )?)
    }

    pub fn unarchive_session(&self, id: SessionId) -> Result<()> {
        found(
            self.conn
                .execute("UPDATE sessions SET archived_at = NULL WHERE id = ?1", [id])?,
        )
    }

    pub fn delete_session(&mut self, id: SessionId) -> Result<()> {
        let tx = self.transaction()?;
        let messages: usize = tx.query_row(
            "SELECT count(*) FROM messages WHERE session_id = ?1",
            [id],
            |row| row.get(0),
        )?;
        let linked = linked_attachments(&tx, id, 0..=i64::MAX)?;
        found(tx.execute("DELETE FROM sessions WHERE id = ?1", [id])?)?;

        // Only this session's: others may belong to a message not sent yet.
        let (attachments, unused) = delete_unlinked(&tx, linked)?;
        tx.commit()?;
        // This also clears the chat's text from the WAL.
        let files = self.remove_files(&unused);
        tracing::info!(session = %id, messages, attachments, files, "session deleted");
        Ok(())
    }

    /// Removes the files of deleted attachments and returns how many.
    fn remove_files(&self, unused: &[String]) -> usize {
        // Until the delete is on disk a power failure can undo it, so its files
        // must stay; the next sweep removes them.
        if !self.checkpoint() {
            return 0;
        }
        unused.iter().filter(|name| self.files.remove(name)).count()
    }

    pub fn begin_turn(&mut self, id: SessionId, turn: NewTurn) -> Result<BegunTurn> {
        let now = self.clock.now();
        let tx = self.transaction()?;
        if let Some(settings) = &turn.settings {
            write_settings(&tx, id, settings)?;
        }
        set_first_title(&tx, id, turn.title.as_deref())?;
        // This also clears the old text from the WAL.
        let clear_wal = turn.edit.is_some() || turn.delete_from.is_some();
        let mut unused = Vec::new();
        if let Some(edit) = &turn.edit {
            unused.extend(edit_message(&tx, id, edit)?);
        }
        if let Some(first) = turn.delete_from {
            unused.extend(delete_messages(&tx, id, first)?);
        }
        let messages = insert_messages(&tx, id, turn.messages, now)?;
        let reply = NewMessage {
            role: Role::Assistant,
            parts: vec![],
            attachments: vec![],
            status: MessageStatus::Streaming,
            model: Some(turn.model),
        };
        let reply = insert_message(&tx, id, reply, now)?;
        tx.commit()?;
        if clear_wal {
            self.remove_files(&unused);
        }
        Ok(BegunTurn { messages, reply })
    }

    pub fn list_sessions(
        &self,
        filter: SessionFilter,
        after: Option<Cursor>,
        limit: u32,
    ) -> Result<SessionPage> {
        let after = after.unwrap_or(Cursor {
            pinned: true,
            at: UnixMillis::MAX,
            id: SessionId(Uuid::max()),
        });
        let sessions = self
            .conn
            .prepare_cached(list_sql(filter))?
            .query_map(params![after.pinned, after.at, after.id, limit], summary)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let next = sessions
            .last()
            .filter(|_| sessions.len() >= limit as usize)
            .map(SessionSummary::cursor);
        Ok(SessionPage { sessions, next })
    }

    pub fn append_message(&mut self, session_id: SessionId, new: NewMessage) -> Result<Message> {
        let now = self.clock.now();
        let tx = self.transaction()?;
        let message = insert_message(&tx, session_id, new, now)?;
        tx.commit()?;
        Ok(message)
    }

    pub fn append_messages(
        &mut self,
        session: SessionId,
        title: Option<&str>,
        messages: Vec<NewMessage>,
    ) -> Result<Vec<Message>> {
        let now = self.clock.now();
        let tx = self.transaction()?;
        set_first_title(&tx, session, title)?;
        let messages = insert_messages(&tx, session, messages, now)?;
        tx.commit()?;
        Ok(messages)
    }

    pub fn update_message(&mut self, id: MessageId, update: &MessageUpdate) -> Result<()> {
        let now = self.clock.now();
        let (status, error) = status_columns(&update.status);
        let tx = self.transaction()?;
        if update.status != MessageStatus::Streaming {
            tx.prepare_cached(
                "UPDATE sessions SET updated_at = ?2 WHERE id =
                 (SELECT session_id FROM messages WHERE id = ?1 AND status = 'streaming')",
            )?
            .execute(params![id, now])?;
        }
        let changed = tx
            .prepare_cached(
                "UPDATE messages
                 SET parts = ?2, status = ?3, error = ?4, input_tokens = ?5, output_tokens = ?6
                 WHERE id = ?1",
            )?
            .execute(params![
                id,
                Parts(update.parts.as_slice()),
                status,
                error,
                update.usage.input_tokens,
                update.usage.output_tokens,
            ])?;
        found(changed)?;
        tx.commit()?;
        Ok(())
    }

    pub fn save_tool_results(&mut self, message: &Message) -> Result<()> {
        let now = self.clock.now();
        let tx = self.transaction()?;
        if !replace_content(&tx, message.id, &message.parts, &message.attachments)? {
            insert(&tx, message)?;
            link_attachments(&tx, message.id, &message.attachments)?;
        }
        touch_session(&tx, message.session_id, now)?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_messages(&self, session_id: SessionId) -> Result<Vec<Message>> {
        let mut attachments: HashMap<MessageId, Vec<AttachmentId>> = HashMap::new();
        let mut links = self.conn.prepare_cached(
            "SELECT l.message_id, l.attachment_id FROM messages m
             JOIN message_attachments l ON l.message_id = m.id
             WHERE m.session_id = ?1 ORDER BY l.position",
        )?;
        let mut rows = links.query([session_id])?;
        while let Some(row) = rows.next()? {
            attachments
                .entry(row.get(0)?)
                .or_default()
                .push(row.get(1)?);
        }

        let messages = self
            .conn
            .prepare_cached("SELECT * FROM messages WHERE session_id = ?1 ORDER BY seq")?
            .query_map([session_id], |row| {
                let id = row.get("id")?;
                let Parts(parts) = row.get("parts")?;
                let mut status = row.get("status")?;
                if let MessageStatus::Failed { error } = &mut status {
                    *error = row.get("error")?;
                }
                Ok(Message {
                    id,
                    session_id,
                    role: row.get("role")?,
                    parts,
                    attachments: attachments.remove(&id).unwrap_or_default(),
                    created_at: row.get("created_at")?,
                    status,
                    usage: Usage {
                        input_tokens: row.get("input_tokens")?,
                        output_tokens: row.get("output_tokens")?,
                    },
                    model: row.get("model")?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(messages)
    }

    pub fn add_attachment(&self, info: AttachmentInfo, contents: Staged) -> Result<Attachment> {
        let attachment = Attachment {
            id: AttachmentId::generate(),
            sha256: contents.sha256.clone(),
            file_name: info.file_name,
            media_type: info.media_type,
            byte_size: contents.byte_size,
            kind: info.kind,
            source: info.source,
        };
        self.files.publish(contents)?;
        self.conn.execute(
            "INSERT INTO attachments
                 (id, sha256, file_name, media_type, byte_size, kind, created_at, source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                attachment.id,
                attachment.sha256,
                attachment.file_name,
                attachment.media_type,
                attachment.byte_size,
                attachment.kind,
                self.clock.now(),
                attachment.source.as_ref().map(to_json).transpose()?,
            ],
        )?;
        Ok(attachment)
    }

    pub fn discard_attachments(&mut self, ids: &[AttachmentId]) -> Result<()> {
        let tx = self.transaction()?;
        let mut attachments = Vec::new();
        for id in ids {
            let sha256 = tx
                .prepare_cached("SELECT sha256 FROM attachments WHERE id = ?1")?
                .query_row([id], |row| row.get(0))
                .optional()?;
            attachments.extend(sha256.map(|sha256| (*id, sha256)));
        }
        let (_, unused) = delete_unlinked(&tx, attachments)?;
        tx.commit()?;
        self.remove_files(&unused);
        Ok(())
    }

    pub fn list_attachments(&self, session_id: SessionId) -> Result<Vec<Attachment>> {
        let attachments = self
            .conn
            .prepare_cached(
                "SELECT * FROM attachments WHERE id IN (
                     SELECT l.attachment_id FROM messages m
                     JOIN message_attachments l ON l.message_id = m.id
                     WHERE m.session_id = ?1)",
            )?
            .query_map([session_id], |row| {
                Ok(Attachment {
                    id: row.get("id")?,
                    sha256: row.get("sha256")?,
                    file_name: row.get("file_name")?,
                    media_type: row.get("media_type")?,
                    byte_size: row.get("byte_size")?,
                    kind: row.get("kind")?,
                    source: json_or_default(row.get("source")?),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(attachments)
    }

    /// Without those that cannot be read, e.g. of a newer version.
    pub fn model_lists(&self) -> Result<Vec<(EndpointId, ModelList)>> {
        let rows = self
            .conn
            .prepare("SELECT endpoint_id, fetched_at, models FROM model_cache")?
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let lists = rows.into_iter().filter_map(|(id, fetched_at, models)| {
            let models = serde_json::from_str(&models).ok()?;
            let list = ModelList { fetched_at, models };
            Some((EndpointId::from(id.as_str()), list))
        });
        Ok(lists.collect())
    }

    pub fn save_model_list(&self, endpoint: &EndpointId, list: &ModelList) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO model_cache (endpoint_id, fetched_at, models)
             VALUES (?1, ?2, ?3)",
            params![endpoint.as_str(), list.fetched_at, to_json(&list.models)?],
        )?;
        Ok(())
    }

    /// Those that cannot be read are fetched again.
    pub fn tool_caches(&self) -> Result<Vec<(ServerId, ToolCache)>> {
        let rows = self
            .conn
            .prepare("SELECT server_id, tools FROM mcp_tool_cache")?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let caches = rows.into_iter().filter_map(|(id, tools)| {
            let tools = serde_json::from_str(&tools).ok()?;
            Some((ServerId::from(id.as_str()), tools))
        });
        Ok(caches.collect())
    }

    pub fn save_tool_cache(&self, server: &ServerId, cache: &ToolCache) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO mcp_tool_cache (server_id, fetched_at, tools)
             VALUES (?1, ?2, ?3)",
            params![server.as_str(), self.clock.now(), to_json(cache)?],
        )?;
        Ok(())
    }

    pub fn delete_tool_cache(&self, server: &ServerId) -> Result<()> {
        self.conn.execute(
            "DELETE FROM mcp_tool_cache WHERE server_id = ?1",
            [server.as_str()],
        )?;
        Ok(())
    }

    pub fn delete_model_list(&self, endpoint: &EndpointId) -> Result<()> {
        self.conn.execute(
            "DELETE FROM model_cache WHERE endpoint_id = ?1",
            [endpoint.as_str()],
        )?;
        Ok(())
    }
}

fn summary(row: &Row<'_>) -> rusqlite::Result<SessionSummary> {
    Ok(SessionSummary {
        id: row.get("id")?,
        title: row.get("title")?,
        updated_at: row.get("updated_at")?,
        archived_at: row.get("archived_at")?,
        pinned: row.get("pinned")?,
        has_messages: row.get("has_messages")?,
    })
}

/// Parameters: the cursor's pin, time and id, and the limit.
fn list_sql(filter: SessionFilter) -> &'static str {
    match filter {
        SessionFilter::Active => {
            concat!(
                select_summary!(),
                " WHERE archived_at IS NULL AND (pinned, updated_at, id) < (?1, ?2, ?3)
                  ORDER BY pinned DESC, updated_at DESC, id DESC LIMIT ?4"
            )
        }
        SessionFilter::Archived => {
            concat!(
                select_summary!(),
                " WHERE archived_at IS NOT NULL AND (archived_at, id) < (?2, ?3)
                  ORDER BY archived_at DESC, id DESC LIMIT ?4"
            )
        }
    }
}

/// Only for a session without one.
fn set_first_title(tx: &Transaction, session: SessionId, title: Option<&str>) -> Result<()> {
    if let Some(title) = title {
        tx.execute(
            "UPDATE sessions SET title = ?2 WHERE id = ?1 AND title IS NULL",
            params![session, title],
        )?;
    }
    Ok(())
}

fn insert_messages(
    tx: &Transaction,
    session: SessionId,
    messages: Vec<NewMessage>,
    now: UnixMillis,
) -> Result<Vec<Message>> {
    let messages = messages.into_iter();
    messages
        .map(|message| insert_message(tx, session, message, now))
        .collect()
}

fn insert_message(
    tx: &Transaction,
    session_id: SessionId,
    new: NewMessage,
    now: UnixMillis,
) -> Result<Message> {
    let message = Message {
        id: MessageId::generate(),
        session_id,
        role: new.role,
        parts: new.parts,
        attachments: new.attachments,
        created_at: now,
        status: new.status,
        usage: Usage::default(),
        model: new.model,
    };
    insert(tx, &message)?;
    link_attachments(tx, message.id, &message.attachments)?;
    Ok(message)
}

/// At the end of its session, without the attachments.
fn insert(tx: &Transaction, message: &Message) -> Result<()> {
    let (status, error) = status_columns(&message.status);
    touch_session(tx, message.session_id, message.created_at)?;
    tx.prepare_cached(
        "INSERT INTO messages
             (id, session_id, seq, role, parts, status, error, model, created_at)
         VALUES (?1, ?2,
             (SELECT coalesce(max(seq), 0) + 1 FROM messages WHERE session_id = ?2),
             ?3, ?4, ?5, ?6, ?7, ?8)",
    )?
    .execute(params![
        message.id,
        message.session_id,
        message.role,
        Parts(message.parts.as_slice()),
        status,
        error,
        message.model,
        message.created_at,
    ])?;
    Ok(())
}

fn link_attachments(
    tx: &Transaction,
    message: MessageId,
    attachments: &[AttachmentId],
) -> Result<()> {
    for (position, attachment) in attachments.iter().enumerate() {
        tx.prepare_cached(
            "INSERT INTO message_attachments (message_id, attachment_id, position)
             VALUES (?1, ?2, ?3)",
        )?
        .execute(params![message, attachment, position])?;
    }
    Ok(())
}

/// Replaces the text and attachments. Returns the files no longer used.
fn edit_message(tx: &Transaction, session: SessionId, edit: &MessageEdit) -> Result<Vec<String>> {
    let seq = seq(tx, session, edit.id)?;
    let linked = linked_attachments(tx, session, seq..=seq)?;
    replace_content(tx, edit.id, &edit.parts(), &edit.attachments)?;
    Ok(delete_unlinked(tx, linked)?.1)
}

/// `false` if there is no such message.
fn replace_content(
    tx: &Transaction,
    id: MessageId,
    parts: &[MessagePart],
    attachments: &[AttachmentId],
) -> Result<bool> {
    let changed = tx
        .prepare_cached("UPDATE messages SET parts = ?2 WHERE id = ?1")?
        .execute(params![id, Parts(parts)])?;
    if changed == 0 {
        return Ok(false);
    }
    tx.execute(
        "DELETE FROM message_attachments WHERE message_id = ?1",
        [id],
    )?;
    link_attachments(tx, id, attachments)?;
    Ok(true)
}

/// The message's place in the session.
fn seq(tx: &Transaction, session: SessionId, message: MessageId) -> Result<i64> {
    tx.query_row(
        "SELECT seq FROM messages WHERE id = ?1 AND session_id = ?2",
        params![message, session],
        |row| row.get(0),
    )
    .optional()?
    .ok_or(StoreError::NotFound)
}

fn write_settings(conn: &Connection, id: SessionId, settings: &SessionSettings) -> Result<()> {
    found(conn.execute(
        "UPDATE sessions SET endpoint_id = ?2, model = ?3, system_prompt = ?4, params = ?5, tools = ?6
         WHERE id = ?1",
        params![
            id,
            settings.endpoint_id,
            settings.model,
            settings.system_prompt,
            params_column(&settings.params)?,
            tools_column(&settings.tools)?,
        ],
    )?)
}

/// Deletes this message and those after it. Returns the files no longer used.
fn delete_messages(tx: &Transaction, session: SessionId, first: MessageId) -> Result<Vec<String>> {
    let seq = seq(tx, session, first)?;
    let linked = linked_attachments(tx, session, seq..=i64::MAX)?;
    tx.execute(
        "DELETE FROM messages WHERE session_id = ?1 AND seq >= ?2",
        params![session, seq],
    )?;
    Ok(delete_unlinked(tx, linked)?.1)
}

/// Attachments of the session's messages in these places, with their files.
fn linked_attachments(
    tx: &Transaction,
    session: SessionId,
    seqs: RangeInclusive<i64>,
) -> Result<Vec<(AttachmentId, String)>> {
    let linked = tx
        .prepare_cached(
            "SELECT DISTINCT a.id, a.sha256 FROM messages m
             JOIN message_attachments l ON l.message_id = m.id
             JOIN attachments a ON a.id = l.attachment_id
             WHERE m.session_id = ?1 AND m.seq BETWEEN ?2 AND ?3",
        )?
        .query_map(params![session, seqs.start(), seqs.end()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(linked)
}

/// Deletes those of the attachments that no message refers to. Returns how many
/// and the hashes of the files to remove after the commit.
fn delete_unlinked(
    tx: &Transaction<'_>,
    attachments: Vec<(AttachmentId, String)>,
) -> Result<(usize, Vec<String>)> {
    let mut deleted = 0;
    let mut unused = Vec::new();
    for (id, sha256) in attachments {
        let gone = tx
            .prepare_cached(
                "DELETE FROM attachments WHERE id = ?1
                 AND NOT EXISTS (SELECT 1 FROM message_attachments WHERE attachment_id = ?1)",
            )?
            .execute([id])?;
        deleted += gone;
        // Only the last attachment with these contents finds no other.
        let shared = tx
            .prepare_cached("SELECT 1 FROM attachments WHERE sha256 = ?1")?
            .exists([&sha256])?;
        if gone > 0 && !shared {
            unused.push(sha256);
        }
    }
    Ok((deleted, unused))
}

/// Fails for a link without its target, which may only be unavailable now.
fn is_missing_or_empty(path: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(std::fs::metadata(path)?.len() == 0),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

/// Appends the time to the name of a file or directory, if it exists.
fn set_aside(path: &Path, now: UnixMillis) -> io::Result<()> {
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".{now}"));
    match std::fs::rename(path, aside) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn found(changed_rows: usize) -> Result<()> {
    if changed_rows == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

/// Records activity in the session.
fn touch_session(tx: &Transaction<'_>, id: SessionId, now: UnixMillis) -> Result<()> {
    found(
        tx.prepare_cached("UPDATE sessions SET updated_at = ?2 WHERE id = ?1")?
            .execute(params![id, now])?,
    )
}

#[cfg(test)]
mod tests;
