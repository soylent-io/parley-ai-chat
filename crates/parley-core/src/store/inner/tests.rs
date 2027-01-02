mod search;

use std::fs;
use std::path::PathBuf;

use super::*;
use crate::clock::FakeClock;
use crate::domain::{AttachmentKind, McpSource, MessagePart};
use crate::llm::{Capabilities, ModelInfo, Params, ReasoningEffort};
use crate::mcp::{McpServer, McpTool, OAuthClient, Transport};
use crate::store::AttachmentSource;

struct Fixture {
    dir: tempfile::TempDir,
    clock: Arc<FakeClock>,
    store: StoreInner,
}

impl Fixture {
    /// How SQLite runs this query.
    fn plan(&self, sql: &str, params: impl rusqlite::Params) -> String {
        let sql = format!("EXPLAIN QUERY PLAN {sql}");
        let mut query = self.store.conn.prepare(&sql).unwrap();
        let steps = query.query_map(params, |row| row.get("detail")).unwrap();
        let steps: Vec<String> = steps.map(|step| step.unwrap()).collect();
        steps.join("; ")
    }

    fn new() -> Self {
        let clock = Arc::new(FakeClock::new(1_000_000_000));
        Self::open(tempfile::tempdir().unwrap(), clock)
    }

    fn open(dir: tempfile::TempDir, clock: Arc<FakeClock>) -> Self {
        let store = StoreInner::open(dir.path(), clock.clone()).unwrap();
        Self { dir, clock, store }
    }

    /// Like an app restart.
    fn reopen(self) -> Self {
        let Self { dir, clock, store } = self;
        drop(store);
        Self::open(dir, clock)
    }

    fn session(&self) -> SessionId {
        self.clock.advance(1);
        self.store
            .create_session(SessionSettings::default())
            .unwrap()
            .id
    }

    fn append(&mut self, session: SessionId, new: NewMessage) -> Message {
        self.clock.advance(1);
        self.store.append_message(session, new).unwrap()
    }

    fn attach(&self, contents: &str) -> Attachment {
        self.attach_from(AttachmentSource::Bytes(contents.into()), "a.txt")
    }

    fn attach_from(&self, source: AttachmentSource, file_name: &str) -> Attachment {
        let contents = self.store.files.stage(source).unwrap();
        let info = AttachmentInfo {
            file_name: file_name.into(),
            media_type: "text/plain".into(),
            kind: AttachmentKind::Text,
            source: None,
        };
        self.store.add_attachment(info, contents).unwrap()
    }

    fn list(&self, filter: SessionFilter) -> Vec<SessionId> {
        let page = self.store.list_sessions(filter, None, 1000).unwrap();
        page.sessions.into_iter().map(|s| s.id).collect()
    }

    fn updated_at(&self, session: SessionId) -> UnixMillis {
        self.store.session(session).unwrap().updated_at
    }

    fn file(&self, attachment: &Attachment) -> PathBuf {
        self.store.files.path(&attachment.sha256)
    }

    fn files(&self) -> usize {
        fs::read_dir(self.dir.path().join("attachments"))
            .unwrap()
            .count()
    }

    fn rows(&self, table: &str) -> usize {
        self.store
            .conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
}

fn text(text: &str) -> Vec<MessagePart> {
    vec![MessagePart::text(text)]
}

fn user(content: &str, attachments: &[&Attachment]) -> NewMessage {
    NewMessage {
        role: Role::User,
        parts: text(content),
        attachments: attachments.iter().map(|a| a.id).collect(),
        status: MessageStatus::Complete,
        model: None,
    }
}

fn reply() -> NewMessage {
    NewMessage {
        role: Role::Assistant,
        parts: vec![],
        attachments: vec![],
        status: MessageStatus::Streaming,
        model: Some("m".into()),
    }
}

fn update(content: &str, status: MessageStatus) -> MessageUpdate {
    MessageUpdate {
        parts: text(content),
        status,
        usage: Usage {
            input_tokens: Some(10),
            output_tokens: Some(20),
        },
    }
}

#[test]
fn restart_keeps_chats() {
    let mut f = Fixture::new();
    let settings = SessionSettings {
        endpoint_id: Some("e".into()),
        model: Some("m".into()),
        system_prompt: Some("p".into()),
        params: Params {
            temperature: Some(0.3),
            max_tokens: Some(100),
            reasoning: Some(ReasoningEffort::High),
        },
        ..SessionSettings::default()
    };
    let session = f.store.create_session(settings.clone()).unwrap();
    assert_eq!(f.store.session(session.id).unwrap(), session);
    f.store.rename_session(session.id, "Title").unwrap();
    let (a, b) = (f.attach("a"), f.attach("b"));
    f.append(session.id, user("hi", &[&b, &a]));
    let answer = f.append(session.id, reply());
    f.store
        .update_message(answer.id, &update("hello", MessageStatus::Complete))
        .unwrap();
    let failed = f.append(session.id, reply());
    let error = "timeout".to_owned();
    f.store
        .update_message(failed.id, &update("", MessageStatus::Failed { error }))
        .unwrap();
    let before = f.store.list_messages(session.id).unwrap();
    assert_eq!(before.len(), 3);
    assert_eq!(before[0].attachments, [b.id, a.id]);
    assert_eq!(before[1].parts, text("hello"));
    assert_eq!(before[1].usage.output_tokens, Some(20));
    assert_eq!(before[1].model.as_deref(), Some("m"));

    let f = f.reopen();
    assert_eq!(f.store.list_messages(session.id).unwrap(), before);
    let session = f.store.session(session.id).unwrap();
    assert_eq!(session.title.as_deref(), Some("Title"));
    assert_eq!(session.settings, settings);
    let mut attachments = f.store.list_attachments(session.id).unwrap();
    attachments.sort_by_key(|attachment| attachment.id);
    let mut expected = [a, b];
    expected.sort_by_key(|attachment| attachment.id);
    assert_eq!(attachments, expected);
}

#[test]
fn params_are_null_unless_set() {
    let f = Fixture::new();
    let id = f.session();
    let column = || -> Option<String> {
        let sql = "SELECT params FROM sessions";
        let column = f.store.conn.query_row(sql, [], |row| row.get(0));
        column.unwrap()
    };
    assert_eq!(column(), None);
    let mut settings = SessionSettings::default();
    settings.params.max_tokens = Some(5);
    f.store.update_session_settings(id, &settings).unwrap();
    assert_eq!(column().as_deref(), Some(r#"{"max_tokens":5}"#));
    assert_eq!(f.store.session(id).unwrap().settings, settings);
    f.store
        .update_session_settings(id, &SessionSettings::default())
        .unwrap();
    assert_eq!(column(), None);

    // The chat stays usable.
    let broken = "UPDATE sessions SET params = '['";
    f.store.conn.execute(broken, []).unwrap();
    let settings = f.store.session(id).unwrap().settings;
    assert_eq!(settings, SessionSettings::default());
}

#[test]
fn model_lists_are_cached_per_endpoint() {
    let f = Fixture::new();
    assert_eq!(f.store.model_lists().unwrap(), []);
    let list = |id: &str, fetched_at| ModelList {
        fetched_at,
        models: vec![ModelInfo {
            id: id.into(),
            display_name: id.to_uppercase(),
            free: true,
            capabilities: Some(Capabilities {
                temperature: false,
                max_temperature: Some(1.5),
                reasoning: [ReasoningEffort::Off, ReasoningEffort::XHigh].into(),
                max_output_tokens: Some(8192),
                ..Capabilities::default()
            }),
        }],
    };
    let (a, b) = (EndpointId::from("a"), EndpointId::from("b"));
    f.store.save_model_list(&a, &list("old", 1)).unwrap();
    f.store.save_model_list(&a, &list("new", 2)).unwrap();
    f.store.save_model_list(&b, &list("other", 3)).unwrap();
    let f = f.reopen();
    let expected = [(a.clone(), list("new", 2)), (b.clone(), list("other", 3))];
    assert_eq!(f.store.model_lists().unwrap(), expected);

    let broken = "UPDATE model_cache SET models = '[1]' WHERE endpoint_id = 'b'";
    f.store.conn.execute(broken, []).unwrap();
    assert_eq!(f.store.model_lists().unwrap(), expected[..1]);
    f.store.delete_model_list(&a).unwrap();
    f.store.delete_model_list(&a).unwrap();
    assert_eq!(f.store.model_lists().unwrap(), []);
}

#[test]
fn tool_caches_are_kept_per_server() {
    let f = Fixture::new();
    let cache = |tool: &str| ToolCache {
        identity: "i".into(),
        server_name: "files".into(),
        server_version: "1".into(),
        tools: vec![McpTool {
            name: tool.into(),
            description: String::new(),
            input_schema: serde_json::json!({"type": "object"}),
            read_only: Some(true),
            destructive: None,
        }],
    };
    let (a, b) = (ServerId::from("a"), ServerId::from("b"));
    f.store.save_tool_cache(&a, &cache("old")).unwrap();
    f.store.save_tool_cache(&a, &cache("new")).unwrap();
    f.store.save_tool_cache(&b, &cache("other")).unwrap();
    let f = f.reopen();
    let expected = [(a.clone(), cache("new")), (b.clone(), cache("other"))];
    assert_eq!(f.store.tool_caches().unwrap(), expected);

    let broken = "UPDATE mcp_tool_cache SET tools = '[1]' WHERE server_id = 'b'";
    f.store.conn.execute(broken, []).unwrap();
    f.store.delete_tool_cache(&a).unwrap();
    assert_eq!(f.store.tool_caches().unwrap(), []);
}

#[test]
fn a_session_keeps_its_choice_of_tools() {
    let f = Fixture::new();
    let server = McpServer::new(
        "Files",
        Transport::Http {
            url: "http://localhost".into(),
            headers: vec![],
            client: OAuthClient::default(),
        },
    );
    let mut settings = SessionSettings::default();
    settings.tools.set_server(&server, false);
    let created = f.store.create_session(settings.clone()).unwrap().id;
    assert_eq!(f.store.session(created).unwrap().settings, settings);
    settings.tools.set_tool(&server, "read", false);
    f.store.update_session_settings(created, &settings).unwrap();
    assert_eq!(f.store.session(created).unwrap().settings, settings);

    let broken = "UPDATE sessions SET tools = '[1]'";
    f.store.conn.execute(broken, []).unwrap();
    let defaults = SessionSettings::default();
    assert_eq!(f.store.session(created).unwrap().settings, defaults);
}

#[test]
fn only_messages_count_as_activity() {
    let mut f = Fixture::new();
    let (old, new) = (f.session(), f.session());
    let created = f.updated_at(old);
    f.clock.advance(10);
    f.store.rename_session(old, "Renamed").unwrap();
    f.store
        .update_session_settings(
            old,
            &SessionSettings {
                model: Some("m2".into()),
                ..SessionSettings::default()
            },
        )
        .unwrap();
    f.store.set_pinned(old, true).unwrap();
    f.store.set_pinned(old, false).unwrap();
    f.store.archive_session(old).unwrap();
    f.store.unarchive_session(old).unwrap();
    let session = f.store.session(old).unwrap();
    assert_eq!(session.updated_at, created);
    assert_eq!(session.settings.model.as_deref(), Some("m2"));
    assert_eq!(f.list(SessionFilter::Active), [new, old]);

    let message = f.append(old, user("hi", &[]));
    assert_eq!(f.updated_at(old), message.created_at);
    assert_eq!(f.list(SessionFilter::Active), [old, new]);
}

#[test]
fn updated_at_moves_when_a_message_finishes() {
    let mut f = Fixture::new();
    let session = f.session();
    let message = f.append(session, reply());
    f.clock.advance(5);
    f.store
        .update_message(message.id, &update("par", MessageStatus::Streaming))
        .unwrap();
    assert_eq!(f.updated_at(session), message.created_at);
    let saved = &f.store.list_messages(session).unwrap()[0];
    assert_eq!(saved.parts, text("par"));
    assert_eq!(saved.status, MessageStatus::Streaming);

    f.store
        .update_message(message.id, &update("partial", MessageStatus::Stopped))
        .unwrap();
    assert_eq!(f.updated_at(session), message.created_at + 5);
    f.clock.advance(5);
    f.store
        .update_message(message.id, &update("edited", MessageStatus::Complete))
        .unwrap();
    assert_eq!(f.updated_at(session), message.created_at + 5);
}

#[test]
fn archive_and_unarchive_move_between_lists() {
    let mut f = Fixture::new();
    let (a, b, c) = (f.session(), f.session(), f.session());
    f.append(a, user("hi", &[]));
    let messages = f.store.list_messages(a).unwrap();
    f.clock.advance(1);
    f.store.archive_session(c).unwrap();
    f.clock.advance(1);
    f.store.archive_session(a).unwrap();
    assert_eq!(f.list(SessionFilter::Active), [b]);
    assert_eq!(f.list(SessionFilter::Archived), [a, c]);
    assert_eq!(f.store.list_messages(a).unwrap(), messages);

    // Again: keeps its place.
    f.clock.advance(1);
    f.store.archive_session(c).unwrap();
    assert_eq!(f.list(SessionFilter::Archived), [a, c]);

    f.store.unarchive_session(a).unwrap();
    f.store.unarchive_session(c).unwrap();
    assert_eq!(f.list(SessionFilter::Active), [a, c, b]);
    assert_eq!(f.list(SessionFilter::Archived), []);
}

#[test]
fn pinned_sessions_come_first() {
    let mut f = Fixture::new();
    let [a, b, c, other] = [(); 4].map(|()| f.session());
    for id in [a, c] {
        f.store.set_pinned(id, true).unwrap();
        assert!(f.store.session_summary(id).unwrap().pinned);
    }
    assert_eq!(f.list(SessionFilter::Active), [c, a, other, b]);
    f.append(a, user("hi", &[]));
    f.append(b, user("hi", &[]));
    assert_eq!(f.list(SessionFilter::Active), [a, c, b, other]);

    let f = f.reopen();
    assert_eq!(f.list(SessionFilter::Active), [a, c, b, other]);
    f.store.set_pinned(c, false).unwrap();
    assert!(!f.store.session_summary(c).unwrap().pinned);
    assert_eq!(f.list(SessionFilter::Active), [a, b, other, c]);
}

#[test]
fn the_archive_keeps_pins_but_not_their_order() {
    let f = Fixture::new();
    let (a, b, c) = (f.session(), f.session(), f.session());
    f.store.set_pinned(a, true).unwrap();
    for id in [a, b] {
        f.clock.advance(1);
        f.store.archive_session(id).unwrap();
    }
    assert_eq!(f.list(SessionFilter::Archived), [b, a]);
    let first = f.store.list_sessions(SessionFilter::Archived, None, 1);
    let next = f
        .store
        .list_sessions(SessionFilter::Archived, first.unwrap().next, 1);
    assert_eq!(next.unwrap().sessions[0].id, a);
    f.store.unarchive_session(a).unwrap();
    assert_eq!(f.list(SessionFilter::Active), [a, c]);
}

/// The rest of the list in pages of 50.
fn pages(
    f: &Fixture,
    filter: SessionFilter,
    mut after: Option<Cursor>,
) -> Vec<Vec<SessionSummary>> {
    let mut pages = Vec::new();
    loop {
        let page = f.store.list_sessions(filter, after, 50).unwrap();
        pages.push(page.sessions);
        after = page.next;
        if after.is_none() {
            return pages;
        }
    }
}

#[test]
fn pages_return_every_session_once() {
    let mut f = Fixture::new();
    let mut ids = Vec::new();
    for i in 0..120 {
        // Groups of 7 with equal times.
        f.clock.advance((i % 7) / 6);
        let settings = SessionSettings::default();
        let id = f.store.create_session(settings).unwrap().id;
        // More than a page.
        f.store.set_pinned(id, i % 2 == 0).unwrap();
        ids.push(id);
    }
    let sizes = |pages: &[Vec<SessionSummary>]| pages.iter().map(Vec::len).collect::<Vec<_>>();

    let active = pages(&f, SessionFilter::Active, None);
    assert_eq!(sizes(&active), [50, 50, 20]);
    let rows = active.concat();
    assert!(
        rows.is_sorted_by(|a, b| {
            (a.pinned, a.updated_at, a.id) > (b.pinned, b.updated_at, b.id)
        })
    );

    // A listed session with new activity moves up and does not come again.
    let first = f
        .store
        .list_sessions(SessionFilter::Active, None, 50)
        .unwrap();
    f.append(first.sessions[30].id, user("hi", &[]));
    let rest = pages(&f, SessionFilter::Active, first.next);
    let mut listed: Vec<_> = first
        .sessions
        .iter()
        .chain(rest.iter().flatten())
        .map(|s| s.id)
        .collect();
    listed.sort();
    ids.sort();
    assert_eq!(listed, ids);

    for (i, id) in ids.iter().enumerate() {
        f.clock.advance(i64::from(i % 5 == 0));
        f.store.archive_session(*id).unwrap();
    }
    let archived = pages(&f, SessionFilter::Archived, None);
    assert_eq!(sizes(&archived), [50, 50, 20]);
    let rows = archived.concat();
    assert!(rows.is_sorted_by(|a, b| (a.archived_at, a.id) > (b.archived_at, b.id)));
}

#[test]
fn lists_use_the_indexes() {
    let f = Fixture::new();
    for (filter, index) in [
        (SessionFilter::Active, "sessions_active"),
        (SessionFilter::Archived, "sessions_archived"),
    ] {
        let plan = f.plan(list_sql(filter), params![true, 1, "x", 1]);
        let search = format!("SEARCH sessions USING INDEX {index} (");
        assert!(
            plan.contains(&search) && !plan.contains("TEMP B-TREE"),
            "{plan}"
        );
    }
}

#[test]
fn summary_tells_whether_there_are_messages() {
    let mut f = Fixture::new();
    let (empty, used) = (f.session(), f.session());
    f.append(used, user("hi", &[]));
    let rows = f
        .store
        .list_sessions(SessionFilter::Active, None, 10)
        .unwrap()
        .sessions;
    let flags: Vec<_> = rows.iter().map(|s| (s.id, s.has_messages)).collect();
    assert_eq!(flags, [(used, true), (empty, false)]);
}

#[test]
fn new_chat_reuses_the_empty_active_session() {
    let mut f = Fixture::new();
    let settings = SessionSettings {
        model: Some("m".into()),
        ..SessionSettings::default()
    };
    let first = f.store.empty_session(settings.clone()).unwrap();
    assert!(!first.has_messages);
    assert_eq!(f.store.session(first.id).unwrap().settings, settings);
    f.clock.advance(1);
    // The defaults may have changed since.
    let changed = SessionSettings {
        model: Some("m2".into()),
        ..SessionSettings::default()
    };
    assert_eq!(f.store.empty_session(changed.clone()).unwrap(), first);
    assert_eq!(f.store.session(first.id).unwrap().settings, changed);

    f.append(first.id, user("hi", &[]));
    let second = f.store.empty_session(settings.clone()).unwrap();
    assert_ne!(second.id, first.id);
    f.store.archive_session(second.id).unwrap();
    let third = f.store.empty_session(settings).unwrap();
    assert!(![first.id, second.id].contains(&third.id));
}

#[test]
fn turn_is_begun_as_a_whole() {
    let mut f = Fixture::new();
    let id = f.session();
    let settings = SessionSettings {
        model: Some("m2".into()),
        ..SessionSettings::default()
    };
    let turn = |title: &str| NewTurn {
        settings: Some(settings.clone()),
        title: Some(title.into()),
        messages: vec![user("hi", &[])],
        model: "m2".into(),
        ..NewTurn::default()
    };
    f.clock.advance(1);
    let begun = f.store.begin_turn(id, turn("auto")).unwrap();
    assert_eq!(begun.reply.status, MessageStatus::Streaming);
    assert_eq!(begun.reply.model.as_deref(), Some("m2"));
    let messages = [begun.messages[0].clone(), begun.reply];
    assert_eq!(f.store.list_messages(id).unwrap(), messages);
    let session = f.store.session(id).unwrap();
    assert_eq!(session.settings, settings);
    assert_eq!(session.updated_at, f.clock.now());
    assert_eq!(session.title.as_deref(), Some("auto"));

    f.store.rename_session(id, "mine").unwrap();
    f.store.begin_turn(id, turn("auto")).unwrap();
    let title = f.store.session(id).unwrap().title;
    assert_eq!(title.as_deref(), Some("mine"));
}

#[test]
fn turn_replaces_messages() {
    let mut f = Fixture::new();
    let id = f.session();
    let (own, shared) = (f.attach("own"), f.attach("shared"));
    let kept = f.append(id, user("a", &[&shared]));
    let first = f.append(id, user("b", &[&own, &shared]));
    f.append(id, user("c", &[]));
    let turn = |first| NewTurn {
        delete_from: Some(first),
        ..NewTurn::default()
    };
    let begun = f.store.begin_turn(id, turn(first.id)).unwrap();
    assert_eq!(begun.messages, []);
    let expected = [kept, begun.reply];
    assert_eq!(f.store.list_messages(id).unwrap(), expected);
    assert!(f.file(&shared).exists());
    assert!(!f.file(&own).exists());
    assert_eq!(f.rows("attachments"), 1);

    // It is gone: nothing changes.
    let again = NewTurn {
        title: Some("t".into()),
        ..turn(first.id)
    };
    let result = f.store.begin_turn(id, again);
    assert!(matches!(result, Err(StoreError::NotFound)));
    assert_eq!(f.store.session(id).unwrap().title, None);
    assert_eq!(f.store.list_messages(id).unwrap(), expected);
}

#[test]
fn turn_edits_a_message() {
    let mut f = Fixture::new();
    let id = f.session();
    let (kept, removed, shared) = (f.attach("kept"), f.attach("removed"), f.attach("shared"));
    let (later, twice) = (f.attach("later"), f.attach("twice"));
    let first = f.append(id, user("a", &[&shared]));
    let all = [&removed, &shared, &twice, &kept];
    let mut edited = f.append(id, user("b", &all));
    let next = f.append(id, user("c", &[&later, &twice]));
    let turn = NewTurn {
        edit: Some(MessageEdit {
            id: edited.id,
            text: "new".into(),
            attachments: vec![kept.id],
        }),
        delete_from: Some(next.id),
        ..NewTurn::default()
    };
    let changed = |edit: Option<MessageEdit>, delete_from| NewTurn {
        delete_from,
        edit,
        ..turn.clone()
    };
    let other = MessageEdit {
        id: MessageId::generate(),
        ..turn.edit.clone().unwrap()
    };
    for turn in [
        changed(Some(other), turn.delete_from),
        // After the message was changed.
        changed(turn.edit.clone(), Some(MessageId::generate())),
    ] {
        let result = f.store.begin_turn(id, turn);
        assert!(matches!(result, Err(StoreError::NotFound)));
        let unchanged = [first.clone(), edited.clone(), next.clone()];
        assert_eq!(f.store.list_messages(id).unwrap(), unchanged);
        assert_eq!(f.files(), 5);
    }

    let begun = f.store.begin_turn(id, turn).unwrap();
    edited.parts = text("new");
    edited.attachments = vec![kept.id];
    let expected = [first, edited, begun.reply];
    assert_eq!(f.store.list_messages(id).unwrap(), expected);
    for (attachment, exists) in [
        (&kept, true),
        (&shared, true),
        (&removed, false),
        (&later, false),
        (&twice, false),
    ] {
        assert_eq!(f.file(attachment).exists(), exists);
    }
    assert_eq!(f.rows("attachments"), 2);
}

#[test]
fn summary_and_archived_count_follow_changes() {
    let mut f = Fixture::new();
    let (a, b) = (f.session(), f.session());
    assert_eq!(f.store.count_archived().unwrap(), 0);
    f.append(a, user("hi", &[]));
    f.store.archive_session(a).unwrap();
    f.store.archive_session(b).unwrap();
    assert_eq!(f.store.count_archived().unwrap(), 2);
    let listed = f
        .store
        .list_sessions(SessionFilter::Archived, None, 10)
        .unwrap()
        .sessions;
    for row in listed {
        assert_eq!(f.store.session_summary(row.id).unwrap(), row);
    }
    f.store.delete_session(b).unwrap();
    assert_eq!(f.store.count_archived().unwrap(), 1);
    assert!(matches!(
        f.store.session_summary(b),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn unknown_ids_are_not_found() {
    let mut f = Fixture::new();
    let session = SessionId::generate();
    let message = update("", MessageStatus::Complete);
    let settings = SessionSettings::default();
    for result in [
        f.store.session(session).map(|_| ()),
        f.store.rename_session(session, "t"),
        f.store.update_session_settings(session, &settings),
        f.store.set_pinned(session, true),
        f.store.archive_session(session),
        f.store.unarchive_session(session),
        f.store.delete_session(session),
        f.store.append_message(session, user("hi", &[])).map(|_| ()),
        f.store.update_message(MessageId::generate(), &message),
    ] {
        assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
    }
    assert_eq!(f.rows("messages"), 0);
}

#[test]
fn failed_append_changes_nothing() {
    let mut f = Fixture::new();
    let session = f.session();
    let updated_at = f.updated_at(session);
    let mut attachment = f.attach("a");
    attachment.id = AttachmentId::generate();
    f.clock.advance(1);
    let result = f.store.append_message(session, user("hi", &[&attachment]));
    assert!(matches!(result, Err(StoreError::Sqlite(_))), "{result:?}");
    assert_eq!(f.store.list_messages(session).unwrap(), []);
    assert_eq!(f.updated_at(session), updated_at);
}

#[test]
fn identical_files_are_stored_once() {
    let f = Fixture::new();
    let source = f.dir.path().join("original");
    fs::write(&source, "same").unwrap();
    let first = f.attach("same");
    let second = f.attach_from(AttachmentSource::Path(source.clone()), "b.md");

    assert_ne!(first.id, second.id);
    assert_eq!(second.file_name, "b.md");
    assert_eq!(second.byte_size, 4);
    // printf same | sha256sum
    assert_eq!(
        first.sha256,
        "0967115f2813a3541eaef77de9d9d5773f1c0c04314b0bbfe4ff3b3b1c55b5d5"
    );
    assert_eq!(first.sha256, second.sha256);
    assert_eq!(f.rows("attachments"), 2);
    assert_eq!(f.files(), 1);
    assert_eq!(fs::read(f.file(&first)).unwrap(), b"same");
    assert!(source.exists());
}

#[test]
fn delete_removes_everything_of_the_session() {
    let mut f = Fixture::new();
    let (a, b) = (f.session(), f.session());
    let only_a = f.attach("only a");
    let (shared_a, shared_b) = (f.attach("shared"), f.attach("shared"));
    let pending = f.attach("not sent yet");
    f.append(a, user("hi", &[&only_a, &shared_a]));
    f.append(b, user("hi", &[&shared_b]));

    f.store.delete_session(a).unwrap();
    assert!(matches!(f.store.session(a), Err(StoreError::NotFound)));
    assert_eq!(f.store.list_messages(a).unwrap(), []);
    assert!(!f.file(&only_a).exists());
    assert_eq!(fs::read(f.file(&shared_b)).unwrap(), b"shared");
    assert!(f.file(&pending).exists());
    assert_eq!(f.store.list_attachments(b).unwrap()[0], shared_b);
    assert_eq!(f.rows("attachments"), 2);

    f.store.delete_session(b).unwrap();
    assert!(!f.file(&shared_b).exists());
    assert_eq!(f.rows("messages"), 0);
    assert_eq!(f.rows("message_attachments"), 0);
}

#[test]
fn deleted_text_leaves_the_database() {
    let mut f = Fixture::new();
    let session = f.session();
    f.append(session, user(&"secret".repeat(10_000), &[]));
    f.append(session, user("secret", &[]));
    f.store.delete_session(session).unwrap();
    let path = database_path(f.dir.path());
    for path in [wal_path(f.dir.path()), path] {
        let bytes = fs::read(&path).unwrap();
        let found = bytes.windows(6).any(|window| window == b"secret");
        assert!(!found, "{}", path.display());
    }
}

#[cfg(unix)]
#[test]
fn only_the_user_can_read_the_database() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.session();
    let path = database_path(f.dir.path());
    let lock = f.dir.path().join("parley.lock");
    for path in [wal_path(f.dir.path()), path, lock] {
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{}", path.display());
    }
}

#[test]
fn failed_delete_keeps_everything() {
    let mut f = Fixture::new();
    let session = f.session();
    let attachment = f.attach("a");
    f.append(session, user("hi", &[&attachment]));
    f.store
        .conn
        .execute_batch(
            "CREATE TEMP TRIGGER fail BEFORE DELETE ON attachments
             BEGIN SELECT RAISE(ABORT, 'injected'); END",
        )
        .unwrap();
    let result = f.store.delete_session(session);
    assert!(matches!(result, Err(StoreError::Sqlite(_))), "{result:?}");
    assert_eq!(f.store.list_messages(session).unwrap().len(), 1);
    assert!(f.file(&attachment).exists());
}

#[test]
fn startup_removes_unused_files() {
    let mut f = Fixture::new();
    let session = f.session();
    let used = f.attach("used");
    f.append(session, user("hi", &[&used]));
    let dir = f.dir.path().join("attachments");
    // As left by a crash while adding, and between a delete and its file removal.
    fs::write(dir.join(".tmp-abc"), "").unwrap();
    let orphan = dir.join("0".repeat(64));
    fs::write(&orphan, "").unwrap();
    let foreign = dir.join("notes.txt");
    fs::write(&foreign, "").unwrap();

    let f = f.reopen();
    assert!(f.file(&used).exists());
    assert!(foreign.exists());
    assert_eq!(f.files(), 2);
}

#[test]
fn files_without_their_database_are_set_aside() {
    let f = Fixture::new();
    let attachment = f.attach("a");
    let Fixture { dir, clock, store } = f;
    drop(store);
    fs::remove_file(database_path(dir.path())).unwrap();
    fs::write(wal_path(dir.path()), "wal").unwrap();
    let f = Fixture::open(dir, clock).reopen();
    assert_eq!(f.files(), 0);
    let kept = |name: &str| f.dir.path().join(format!("{name}.{}", f.clock.now()));
    let file = kept("attachments").join(attachment.sha256);
    assert_eq!(fs::read(file).unwrap(), b"a");
    assert_eq!(fs::read(kept("parley.sqlite3-wal")).unwrap(), b"wal");
}

#[cfg(unix)]
#[test]
fn unavailable_database_changes_nothing() {
    let f = Fixture::new();
    let attachment = f.attach("a");
    let Fixture { dir, clock, store } = f;
    drop(store);
    let path = database_path(dir.path());
    fs::remove_file(&path).unwrap();
    let target = dir.path().join("elsewhere");
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(StoreInner::open(dir.path(), clock).is_err());
    assert!(!target.exists());
    let file = attachments_dir(dir.path()).join(attachment.sha256);
    assert_eq!(fs::read(file).unwrap(), b"a");
}

#[test]
fn files_stay_until_the_delete_is_on_disk() {
    let mut f = Fixture::new();
    let session = f.session();
    let attachment = f.attach("a");
    f.append(session, user("hi", &[&attachment]));
    // A reader, such as a backup tool, blocks the checkpoint.
    let reader = Connection::open(database_path(f.dir.path())).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM sessions;")
        .unwrap();
    f.store.delete_session(session).unwrap();
    assert!(matches!(
        f.store.session(session),
        Err(StoreError::NotFound)
    ));
    assert!(f.file(&attachment).exists());
    let f = f.reopen();
    assert!(f.file(&attachment).exists());
    drop(reader);
    let f = f.reopen();
    assert!(!f.file(&attachment).exists());
}

#[test]
fn startup_removes_attachments_never_sent() {
    let mut f = Fixture::new();
    let session = f.session();
    let sent = f.attach("sent");
    f.append(session, user("hi", &[&sent]));
    let unsent = f.attach("unsent");

    f.clock.advance(UNLINKED_ATTACHMENT_AGE);
    let f = f.reopen();
    assert!(f.file(&unsent).exists());

    f.clock.advance(1);
    let f = f.reopen();
    assert!(!f.file(&unsent).exists());
    assert!(f.file(&sent).exists());
    assert_eq!(f.rows("attachments"), 1);
}

#[test]
fn discarded_attachments_leave_nothing() {
    let mut f = Fixture::new();
    let session = f.session();
    let sent = f.attach("sent");
    f.append(session, user("hi", &[&sent]));
    let (unsent, shared) = (f.attach("unsent"), f.attach("sent"));
    let unknown = AttachmentId::generate();
    let ids = [unsent.id, shared.id, sent.id, unknown];
    f.store.discard_attachments(&ids).unwrap();
    assert!(!f.file(&unsent).exists());
    assert!(f.file(&sent).exists());
    assert_eq!(f.store.list_attachments(session).unwrap(), [sent]);
    assert_eq!((f.rows("attachments"), f.files()), (1, 1));
}

#[test]
fn startup_survives_a_file_it_cannot_remove() {
    let f = Fixture::new();
    // Removing a directory as a file fails on every OS, also for root.
    let stuck = f.dir.path().join("attachments").join("0".repeat(64));
    fs::create_dir(&stuck).unwrap();
    let f = f.reopen();
    assert!(stuck.exists());
    fs::remove_dir(&stuck).unwrap();
    fs::write(&stuck, "").unwrap();
    let f = f.reopen();
    assert_eq!(f.files(), 0);
}

#[test]
fn interrupted_reply_is_stopped_at_startup() {
    let mut f = Fixture::new();
    let session = f.session();
    let message = f.append(session, reply());
    f.store
        .update_message(message.id, &update("partial", MessageStatus::Streaming))
        .unwrap();
    f.clock.advance(5);
    let f = f.reopen();
    let messages = f.store.list_messages(session).unwrap();
    assert_eq!(messages[0].status, MessageStatus::Stopped);
    assert_eq!(messages[0].parts, text("partial"));
    assert_eq!(f.updated_at(session), message.created_at);
}

#[test]
fn newer_database_is_refused_unchanged() {
    let f = Fixture::new();
    f.session();
    // Keeps the change in the WAL, as after a crash of the newer version.
    f.store
        .conn
        .set_db_config(
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
            true,
        )
        .unwrap();
    f.store
        .conn
        .pragma_update(None, "user_version", 1000)
        .unwrap();
    let Fixture { dir, clock, store } = f;
    drop(store);
    let path = database_path(dir.path());
    let wal = wal_path(dir.path());
    let before = (fs::read(&path).unwrap(), fs::read(&wal).unwrap());
    assert_ne!(before.1, b"");

    let result = StoreInner::open(dir.path(), clock);
    assert!(matches!(
        result.err(),
        Some(StoreError::NewerSchema { found: 1000, .. })
    ));
    assert_eq!(before, (fs::read(&path).unwrap(), fs::read(&wal).unwrap()));
}

#[test]
fn unreadable_parts_are_not_quoted_in_the_error() {
    let mut f = Fixture::new();
    let session = f.session();
    f.append(session, user("hi", &[]));
    f.store
        .conn
        .execute(r#"UPDATE messages SET parts = '["secret text"]'"#, [])
        .unwrap();
    let error = f.store.list_messages(session).unwrap_err();
    assert!(
        !format!("{error} {error:?}").contains("secret"),
        "{error:?}"
    );
}

/// Each result updates the message, which keeps its place.
#[test]
fn tool_results_are_added_and_updated() {
    let mut f = Fixture::new();
    let session = f.session();
    f.append(session, user("q", &[]));
    f.append(session, reply());
    let result = |id: &str| MessagePart::ToolResult {
        tool_use_id: id.into(),
        content: vec![],
        is_error: false,
        outcome: crate::domain::ToolOutcome::Ok,
        inputs: vec![],
        resources: vec![],
    };
    let mut message = Message {
        id: MessageId::generate(),
        session_id: session,
        role: Role::Tool,
        parts: vec![result("1")],
        attachments: vec![],
        created_at: 5,
        status: MessageStatus::Complete,
        usage: Usage::default(),
        model: None,
    };
    f.store.save_tool_results(&message).unwrap();
    assert_eq!(f.store.list_messages(session).unwrap()[2], message);

    let image = f.attach("image");
    message.parts.push(result("2"));
    message.attachments.push(image.id);
    for _ in 0..2 {
        f.store.save_tool_results(&message).unwrap();
        let messages = f.store.list_messages(session).unwrap();
        assert_eq!((messages.len(), &messages[2]), (3, &message));
    }
    let mut f = f.reopen();
    assert!(f.file(&image).exists(), "it is in use");

    f.store.delete_session(session).unwrap();
    let error = f.store.save_tool_results(&message).unwrap_err();
    assert!(matches!(error, StoreError::NotFound), "{error:?}");
    assert_eq!(f.rows("messages"), 0);
}

#[test]
fn messages_of_a_prompt_are_added_together() {
    let mut f = Fixture::new();
    let id = f.session();
    let source = McpSource::McpPrompt {
        server_id: "s".into(),
        name: "review".into(),
    };
    let from_prompt = |role, text: &str| NewMessage {
        parts: vec![MessagePart::Text {
            text: text.into(),
            source: Some(source.clone()),
        }],
        ..NewMessage::text(role, "")
    };
    let first = [
        from_prompt(Role::User, "a"),
        from_prompt(Role::Assistant, "b"),
    ];
    let added = f.store.append_messages(id, Some("Title"), first.to_vec());
    let mut expected = added.unwrap();
    let title = f.store.session(id).unwrap().title;
    assert_eq!(title.as_deref(), Some("Title"));
    let turn = NewTurn {
        messages: [first.to_vec(), vec![from_prompt(Role::User, "c")]].concat(),
        model: "m".into(),
        ..NewTurn::default()
    };
    let begun = f.store.begin_turn(id, turn).unwrap();
    expected.extend(begun.messages);
    expected.push(begun.reply);
    assert_eq!(f.store.list_messages(id).unwrap(), expected);
    assert_eq!(expected[3].parts, first[1].parts);

    // All or none.
    let unknown = NewMessage {
        attachments: vec![AttachmentId::generate()],
        ..user("d", &[])
    };
    let messages = vec![user("c", &[]), unknown];
    assert!(f.store.append_messages(id, None, messages).is_err());
    assert_eq!(f.store.list_messages(id).unwrap().len(), expected.len());
}

#[test]
fn sources_of_attachments_are_kept() {
    let mut f = Fixture::new();
    let id = f.session();
    let source = McpSource::McpResource {
        server_id: "s".into(),
        uri: "file:///a".into(),
        mime_type: Some("text/x".into()),
    };
    let info = AttachmentInfo {
        file_name: "a".into(),
        media_type: "text/plain".into(),
        kind: AttachmentKind::Text,
        source: Some(source),
    };
    let contents = f
        .store
        .files
        .stage(AttachmentSource::Bytes(b"a".into()))
        .unwrap();
    let resource = f.store.add_attachment(info, contents).unwrap();
    let file = f.attach("b");
    f.append(id, user("", &[&resource, &file]));
    let stored = f.store.list_attachments(id).unwrap();
    assert!(stored.contains(&resource) && stored.contains(&file));
}
