//! Embedded schema migrations; `PRAGMA user_version` counts the applied ones.

use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::{Connection, TransactionBehavior};

use super::StoreError;

/// For locks held by other programs.
pub(super) const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// In order; released files never change.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_init.sql"),
    include_str!("migrations/0002_model_selection.sql"),
    include_str!("migrations/0003_search.sql"),
    include_str!("migrations/0004_mcp.sql"),
    include_str!("migrations/0005_attachment_source.sql"),
    include_str!("migrations/0006_pinned.sql"),
];

/// Refuses a database with a newer schema, which stays unchanged.
pub(super) fn check_version(conn: &Connection) -> Result<(), StoreError> {
    // Until the version is known, closing must not move the WAL into the file.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    let found = version(conn)?;
    let supported = u32::try_from(MIGRATIONS.len()).unwrap_or(u32::MAX);
    if found > supported {
        return Err(StoreError::NewerSchema { found, supported });
    }
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    Ok(())
}

/// Configures the connection and migrates.
pub(super) fn prepare(conn: &mut Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // macOS: a checkpoint must reach the disk, not only its cache.
    conn.pragma_update(None, "checkpoint_fullfsync", true)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    // Deleted chats must not stay readable in the file.
    conn.pragma_update(None, "secure_delete", true)?;
    migrate(conn, MIGRATIONS)
}

fn version(conn: &Connection) -> rusqlite::Result<u32> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
}

/// Applies the pending migrations, each in its own transaction.
fn migrate(conn: &mut Connection, migrations: &[&str]) -> rusqlite::Result<()> {
    let applied = version(conn)?;
    for (number, sql) in (1u32..).zip(migrations).skip(applied as usize) {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", number)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Per migration, rows as an app at that version wrote them, and a query
    /// that is true after the upgrade to the latest version if they were kept.
    /// Every migration adds its entry.
    const FIXTURES: &[(&str, &str)] = &[
        (
            "INSERT INTO sessions VALUES ('s1', 'Title', 1, 2, NULL, 'e', 'm', 'p');
             INSERT INTO messages VALUES
                 ('m1', 's1', 1, 'user', '[{\"type\":\"text\",\"text\":\"hi\"}]',
                  'complete', NULL, 3, 4, 'm', 2);
             INSERT INTO attachments VALUES ('a1', 'ff', 'a.txt', 'text/plain', 5, 'text', 2);
             INSERT INTO message_attachments VALUES ('m1', 'a1', 0);",
            "SELECT count(*) = 1 FROM sessions s
             JOIN messages m ON m.session_id = s.id
             JOIN message_attachments l ON l.message_id = m.id
             JOIN attachments a ON a.id = l.attachment_id
             WHERE s.title = 'Title' AND s.updated_at = 2 AND m.output_tokens = 4
                 AND m.parts ->> '$[0].text' = 'hi' AND a.file_name = 'a.txt'
                 AND s.params IS NULL",
        ),
        (
            "INSERT INTO sessions VALUES
                 ('s2', NULL, 1, 2, NULL, 'e', 'm', NULL, '{\"max_tokens\":5}');
             INSERT INTO model_cache VALUES ('e', 7, '[]');",
            "SELECT count(*) = 1 FROM sessions s
             JOIN model_cache c ON c.endpoint_id = s.endpoint_id
             WHERE s.id = 's2' AND s.params ->> 'max_tokens' = 5 AND c.fetched_at = 7",
        ),
        (
            "INSERT INTO sessions VALUES ('s3', 'Title', 1, 2, NULL, NULL, NULL, NULL, NULL);
             INSERT INTO messages VALUES
                 ('m3', 's3', 1, 'user', '[{\"type\":\"text\",\"text\":\"indexed text\"}]',
                  'complete', NULL, NULL, NULL, NULL, 2);",
            "SELECT count(*) = 1 FROM search_index JOIN search_texts t ON t.id = search_index.rowid
             WHERE search_index MATCH 'ind' AND t.message_id = 'm3'",
        ),
        (
            "INSERT INTO sessions VALUES
                 ('s4', NULL, 1, 2, NULL, NULL, NULL, NULL, NULL, '{\"servers\":{\"a\":false}}');
             INSERT INTO mcp_tool_cache VALUES ('a', 7, '{}');",
            "SELECT count(*) = 1 FROM sessions s JOIN mcp_tool_cache c ON c.server_id = 'a'
             WHERE s.id = 's4' AND s.tools ->> '$.servers.a' = 0 AND c.fetched_at = 7
                 AND (SELECT count(*) FROM sessions WHERE id <> 's4' AND tools IS NOT NULL) = 0",
        ),
        (
            "INSERT INTO attachments VALUES
                 ('a5', 'ff', 'a.txt', 'text/plain', 5, 'text', 2, '{\"uri\":\"file:///a\"}');",
            "SELECT count(*) = 1 FROM attachments WHERE id = 'a5'
                 AND source ->> 'uri' = 'file:///a'
                 AND (SELECT count(*) FROM attachments WHERE id <> 'a5' AND source IS NOT NULL) = 0",
        ),
        (
            "INSERT INTO sessions VALUES
                 ('s6', NULL, 1, 2, NULL, NULL, NULL, NULL, NULL, NULL, 1);",
            "SELECT group_concat(id) = 's6' FROM sessions WHERE pinned",
        ),
    ];

    fn schema(conn: &Connection) -> Vec<(String, String)> {
        conn.prepare("SELECT name, coalesce(sql, '') FROM sqlite_schema ORDER BY name")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn fresh() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        prepare(&mut conn).unwrap();
        conn
    }

    #[test]
    fn fresh_database_has_the_latest_schema() {
        let conn = fresh();
        assert_eq!(version(&conn).unwrap() as usize, MIGRATIONS.len());
        let names: Vec<_> = schema(&conn).into_iter().map(|(name, _)| name).collect();
        for name in [
            "sessions",
            "sessions_active",
            "sessions_archived",
            "messages",
            "messages_streaming",
            "attachments",
            "attachments_sha256",
            "message_attachments",
            "message_attachments_attachment",
            "model_cache",
            "mcp_tool_cache",
            "search_index",
            "search_rows",
        ] {
            assert!(names.iter().any(|n| n == name), "{name} missing: {names:?}");
        }
        let foreign_keys: bool = conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        assert!(foreign_keys);
    }

    #[test]
    fn upgrades_from_every_earlier_version() {
        assert_eq!(FIXTURES.len(), MIGRATIONS.len(), "one fixture each");
        let latest = schema(&fresh());
        for start in 0..=MIGRATIONS.len() {
            let mut conn = Connection::open_in_memory().unwrap();
            for number in 1..=start {
                migrate(&mut conn, &MIGRATIONS[..number]).unwrap();
                conn.execute_batch(FIXTURES[number - 1].0).unwrap();
            }
            prepare(&mut conn).unwrap();
            assert_eq!(version(&conn).unwrap() as usize, MIGRATIONS.len());
            assert_eq!(schema(&conn), latest, "from version {start}");
            for (_, kept) in &FIXTURES[..start] {
                let kept: bool = conn.query_row(kept, [], |row| row.get(0)).unwrap();
                assert!(kept, "data lost from version {start}");
            }
        }
    }

    #[test]
    fn search_finds_what_was_there_before() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn, &MIGRATIONS[..2]).unwrap();
        conn.execute_batch(
            r#"INSERT INTO sessions VALUES ('s', 'Baking', 1, 2, NULL, NULL, NULL, NULL, NULL);
               INSERT INTO sessions VALUES ('untitled', NULL, 1, 2, NULL, NULL, NULL, NULL, NULL);
               INSERT INTO messages VALUES
                   ('m1', 's', 1, 'user', '[{"type":"text","text":"sourdough"}]',
                    'complete', NULL, NULL, NULL, NULL, 1),
                   ('m2', 's', 2, 'assistant',
                    '[{"type":"thinking","text":"secret plan"},{"type":"text","text":"one"},
                      {"type":"text","text":"two"}]',
                    'complete', NULL, NULL, NULL, NULL, 1),
                   ('m3', 's', 3, 'assistant', '[]', 'stopped', NULL, NULL, NULL, NULL, 1),
                   ('m4', 's', 4, 'tool', '[{"type":"text","text":"tool output"}]',
                    'complete', NULL, NULL, NULL, NULL, 1),
                   ('m5', 's', 5, 'user', 'damaged', 'complete', NULL, NULL, NULL, NULL, 1);"#,
        )
        .unwrap();
        prepare(&mut conn).unwrap();
        let rows: Vec<(String, Option<String>)> = conn
            .prepare("SELECT message_id, text FROM search_texts ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let expected = [
            ("m1", Some("sourdough")),
            ("m2", Some("one\ntwo")),
            ("m3", None),
            ("m5", None),
        ];
        let expected = expected.map(|(id, text)| (id.to_owned(), text.map(str::to_owned)));
        assert_eq!(rows, expected);
        for (part, expected) in [("sou", 1), ("two", 1), ("sec", 0), ("too", 0)] {
            let sql = "SELECT count(*) FROM search_index WHERE search_index MATCH ?1";
            let found: i64 = conn.query_row(sql, [part], |row| row.get(0)).unwrap();
            assert_eq!(found, expected, "{part}");
        }
    }

    #[test]
    fn failed_migration_changes_nothing() {
        let mut conn = Connection::open_in_memory().unwrap();
        let migrations = ["CREATE TABLE a (x)", "CREATE TABLE b (x); broken"];
        assert!(migrate(&mut conn, &migrations).is_err());
        assert_eq!(version(&conn).unwrap(), 1);
        let names: Vec<_> = schema(&conn).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["a"]);
    }
}
