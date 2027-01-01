use std::time::Instant;

use super::*;
use crate::search::{Query, marked};
use crate::store::SearchHit;
use crate::store::inner::search::CANDIDATES;

impl Fixture {
    fn search(&self, input: &str) -> Vec<SearchHit> {
        self.store.search(&Query::new(input).unwrap(), 50).unwrap()
    }

    fn found(&self, input: &str) -> Vec<SessionId> {
        self.search(input)
            .iter()
            .map(|hit| hit.session.id)
            .collect()
    }

    fn titled(&self, title: &str) -> SessionId {
        let id = self.session();
        self.store.rename_session(id, title).unwrap();
        id
    }

    /// Compares the index with a new one.
    fn assert_index_is_current(&self) {
        let conn = &self.store.conn;
        conn.execute_batch(
            "INSERT INTO search_index (search_index) VALUES ('integrity-check');
             CREATE VIRTUAL TABLE temp.new USING fts5 (
                 text, tokenize = 'trigram', detail = none, content = '');
             INSERT INTO new (rowid, text) SELECT id, text FROM search_texts;
             CREATE VIRTUAL TABLE temp.new_parts USING fts5vocab (temp, new, instance);
             CREATE VIRTUAL TABLE temp.parts USING fts5vocab (main, search_index, instance);",
        )
        .unwrap();
        let parts = |table| {
            conn.prepare(&format!("SELECT term, doc FROM {table}"))
                .unwrap()
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<HashSet<(String, i64)>>>()
                .unwrap()
        };
        assert_eq!(parts("parts"), parts("new_parts"));
        conn.execute_batch("DROP TABLE parts; DROP TABLE new_parts; DROP TABLE temp.new;")
            .unwrap();
        assert_eq!(self.rows("search_texts"), self.rows("search_rows"));
        let indexed = "messages WHERE role IN ('user', 'assistant')";
        assert_eq!(self.rows(indexed), self.rows("search_rows"));
    }
}

fn snippet(hit: &SearchHit) -> String {
    marked(&hit.message.as_ref().unwrap().1)
}

#[test]
fn finds_titles_and_messages() {
    let mut f = Fixture::new();
    let titled = f.titled("Kubernetes Einführung");
    let chinese = f.session();
    f.append(chinese, user("机器学习模型", &[]));
    let bread = f.session();
    f.append(
        bread,
        user("My sourdough\nstarter is \"dead\" OR -bar*", &[]),
    );
    let archived = f.session();
    f.append(archived, user("Archived text", &[]));
    f.store.archive_session(archived).unwrap();
    for (input, expected) in [
        ("bernet", vec![titled]),
        ("EINFÜHRUNG", vec![titled]),
        ("学习模", vec![chinese]),
        ("starter", vec![bread]),
        ("starter sourdough", vec![bread]),
        ("sourdough xyzzy", vec![]),
        (r#""dead" -bar*"#, vec![bread]),
        (r#""foo" OR -bar*"#, vec![]),
        ("archived", vec![archived]),
        ("xyzzy", vec![]),
        // Titles only.
        ("Ku", vec![titled]),
        ("fü kuber", vec![titled]),
        ("学习", vec![]),
        ("my", vec![]),
    ] {
        assert_eq!(f.found(input), expected, "{input}");
    }
    assert!(f.search("archived")[0].session.archived_at.is_some());
    let hit = &f.search("starter dead")[0];
    assert_eq!(
        snippet(hit),
        "My sourdough [starter] is \"[dead]\" OR -bar*"
    );
    assert_eq!(marked(&hit.title), "");
}

#[test]
fn thinking_and_tool_results_are_not_found() {
    let mut f = Fixture::new();
    let session = f.session();
    let mut thought = reply();
    thought.parts = vec![MessagePart::Thinking {
        text: "secret plan".into(),
        signature: None,
        redacted: false,
    }];
    f.append(session, thought);
    let mut tool = user("tool output", &[]);
    tool.role = Role::Tool;
    f.append(session, tool);
    assert_eq!(f.found("secret"), []);
    assert_eq!(f.found("output"), []);
    f.assert_index_is_current();
}

#[test]
fn index_follows_every_change() {
    let mut f = Fixture::new();
    let session = f.titled("first title");
    let other = f.titled("other");
    f.append(other, user("stays", &[]));
    let message = f.append(session, reply()).id;
    for (content, status) in [
        ("partial", MessageStatus::Streaming),
        ("partial text", MessageStatus::Streaming),
        ("whole", MessageStatus::Complete),
    ] {
        let update = update(content, status);
        f.store.update_message(message, &update).unwrap();
        assert_eq!(f.found(content), [session]);
        f.assert_index_is_current();
    }
    assert_eq!(f.found("partial"), []);

    f.store.rename_session(session, "second title").unwrap();
    assert_eq!(f.found("first"), []);
    assert_eq!(f.found("second"), [session]);
    f.assert_index_is_current();

    let turn = NewTurn {
        delete_from: Some(message),
        messages: vec![user("question", &[])],
        ..NewTurn::default()
    };
    let begun = f.store.begin_turn(session, turn).unwrap();
    assert_eq!(f.found("whole"), []);
    assert_eq!(f.found("question"), [session]);
    let edit = MessageEdit {
        id: begun.messages[0].id,
        text: "corrected".into(),
        attachments: vec![],
    };
    let turn = NewTurn {
        edit: Some(edit),
        ..NewTurn::default()
    };
    f.store.begin_turn(session, turn).unwrap();
    assert_eq!(f.found("question"), []);
    assert_eq!(f.found("corrected"), [session]);
    f.assert_index_is_current();

    f.store.delete_session(session).unwrap();
    assert_eq!(f.found("second"), []);
    assert_eq!(f.found("corrected"), []);
    assert_eq!(f.found("stays"), [other]);
    f.assert_index_is_current();
}

#[test]
fn each_session_is_found_once_with_its_best_match() {
    let mut f = Fixture::new();
    let long = format!("{} needle {}", "hay ".repeat(100), "hay ".repeat(100));
    let session = f.session();
    f.append(session, user(&long, &[]));
    let best = f.append(session, user("needle needle", &[])).id;
    for _ in 0..3 {
        f.append(session, user(&long, &[]));
    }
    let hits = f.search("needle");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].message.as_ref().unwrap().0, best);
    assert_eq!(snippet(&hits[0]), "[needle] [needle]");
}

#[test]
fn titles_come_first_then_the_better_and_later_message() {
    let mut f = Fixture::new();
    let title = f.titled("needle");
    let best = f.session();
    f.append(best, user("needle needle", &[]));
    let older = f.session();
    f.append(older, user("needle", &[]));
    let newer = f.session();
    f.append(newer, user("needle", &[]));
    let both = f.titled("needle");
    f.append(both, user("needle", &[]));
    assert_eq!(f.found("needle"), [both, title, best, newer, older]);
    let hits = f.search("needle");
    assert_eq!(hits[0].message, None);
    assert_eq!(marked(&hits[0].title), "[needle]");
    assert_eq!(f.found("ne"), [both, title]);
    for limit in 1..5 {
        let hits = f.store.search(&Query::new("needle").unwrap(), limit);
        assert_eq!(hits.unwrap().len(), limit);
    }
}

/// FTS5 and Rust do not have the same lower case for every letter.
#[test]
fn letters_of_any_script_are_found() {
    let mut f = Fixture::new();
    for (text, input) in [
        ("İstanbul", "İstanbul"),
        ("ΛΌΓΟΣ", "λόγος"),
        ("λόγος", "ΛΌΓΟΣ"),
        ("ПРИВЕТ", "привет"),
        ("ᏣᎳᎩ", "ᏣᎳᎩ"),
        ("STRAẞE", "straße"),
    ] {
        let session = f.session();
        f.append(session, user(text, &[]));
        assert!(f.found(input).contains(&session), "{input}");
    }
}

/// The parts of a word alone are no match.
#[test]
fn candidates_are_checked() {
    let mut f = Fixture::new();
    let session = f.session();
    f.append(session, user("abc bcd", &[]));
    assert_eq!(f.found("abcd"), []);
    assert_eq!(f.found("bcd abc"), [session]);
}

/// The latest candidates are read first and the others not at all.
#[test]
fn candidates_are_read_in_order() {
    let f = Fixture::new();
    let plan = f.plan(CANDIDATES, params!["\"abc\"", 1]);
    assert!(plan.contains("search_index"), "{plan}");
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
}

/// The most frequent one has the number 0.
fn word(number: usize) -> String {
    let (consonants, vowels) = ("tnshrdlcmwfgypbvkzjq", "eaiou");
    let mut word = String::new();
    // Mixed, so that similar numbers do not begin alike.
    let mut n = (number + 1) * 7919 % 1_000_003 + 100;
    while n > 0 {
        word += &consonants[n % 20..=n % 20];
        word += &vowels[n / 20 % 5..=n / 20 % 5];
        n /= 100;
    }
    word
}

/// Adds sessions with this many messages in total, of words that are as unevenly
/// frequent as in a language.
fn fill(f: &mut Fixture, sessions: usize, messages: usize) {
    // Marsaglia's xorshift.
    let mut state = 88_172_645_463_325_252_u64;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        f64::from(u32::try_from(state % 1_000_000).unwrap()) / 1e6
    };
    let mut text = |words: usize| {
        // Zipf's law.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let words = (0..words).map(|_| word(20_000_f64.powf(random()) as usize - 1));
        words.collect::<Vec<_>>().join(" ")
    };
    let tx = f.store.transaction().unwrap();
    for i in 0..sessions {
        let id = SessionId::generate();
        let time = i64::try_from(i).unwrap();
        tx.execute(
            "INSERT INTO sessions (id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![id, text(5), time],
        )
        .unwrap();
        for _ in 0..messages / sessions {
            insert_message(&tx, id, user(&text(80), &[]), time).unwrap();
        }
    }
    tx.commit().unwrap();
}

#[test]
fn generated_chats_have_the_stated_counts() {
    let mut f = Fixture::new();
    fill(&mut f, 20, 400);
    assert_eq!(f.rows("sessions"), 20);
    assert_eq!(f.rows("messages"), 400);
    f.assert_index_is_current();
}

/// `cargo test --release -p parley-core -- --ignored --nocapture search_speed`
#[test]
#[ignore = "a measurement"]
fn search_speed() {
    let mut f = Fixture::new();
    let start = Instant::now();
    fill(&mut f, 10_000, 200_000);
    println!("filled in {:.1?}", start.elapsed());
    f.store.checkpoint();
    let size = |sql: &str| -> i64 { f.store.conn.query_row(sql, [], |row| row.get(0)).unwrap() };
    let text = size("SELECT sum(length(CAST(parts AS BLOB))) FROM messages");
    let index = size("SELECT sum(length(block)) FROM search_index_data");
    let file = fs::metadata(database_path(f.dir.path())).unwrap().len();
    println!("messages {text}, index {index}, file {file} bytes");
    let frequent = [word(0), word(1), word(2)].join(" ");
    let absent = word(0).repeat(3);
    let inputs = [
        "ka",
        &word(0)[..3],
        &word(0),
        &word(30),
        &word(3000),
        &frequent,
        // Its parts are frequent.
        &absent,
        "xyzzy",
    ];
    for input in inputs {
        for _ in 0..2 {
            let start = Instant::now();
            let hits = f.search(input).len();
            println!("{input:?}: {hits} hits in {:.1?}", start.elapsed());
        }
    }
    let session = f.session();
    let message = f.append(session, reply()).id;
    let long = "some streamed words ".repeat(1000);
    for _ in 0..3 {
        let long = format!("{long}{:?}", Instant::now());
        let start = Instant::now();
        let update = update(&long, MessageStatus::Streaming);
        f.store.update_message(message, &update).unwrap();
        println!("20 kB saved in {:.1?}", start.elapsed());
    }
    let session = f.found(&word(3000))[0];
    let start = Instant::now();
    f.store.delete_session(session).unwrap();
    println!("session deleted in {:.1?}", start.elapsed());
}
