//! The async store handle.

use parley_core::domain::{MessagePart, MessageStatus, Role, SessionId, SessionSettings};
use parley_core::store::{NewMessage, Store};

fn numbered(number: usize) -> NewMessage {
    NewMessage {
        role: Role::User,
        parts: vec![MessagePart::Text {
            text: number.to_string(),
        }],
        attachments: vec![],
        status: MessageStatus::Complete,
        model: None,
    }
}

async fn new_session(store: &Store) -> SessionId {
    let settings = SessionSettings::default();
    store.create_session(settings).await.unwrap().id
}

#[tokio::test]
async fn concurrent_appends_keep_each_session_ordered() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let mut writers = Vec::new();
    for _ in 0..2 {
        let session = new_session(&store).await;
        let store = store.clone();
        writers.push(tokio::spawn(async move {
            let mut sent = Vec::new();
            for number in 0..50 {
                sent.push(
                    store
                        .append_message(session, numbered(number))
                        .await
                        .unwrap(),
                );
            }
            (session, sent)
        }));
    }
    for writer in writers {
        let (session, sent) = writer.await.unwrap();
        assert_eq!(store.list_messages(session).await.unwrap(), sent);
    }
}

#[tokio::test]
async fn calls_run_in_the_order_they_are_made() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let session = new_session(&store).await;
    // Dropped results do not stop the calls.
    for number in 0..50 {
        drop(store.append_message(session, numbered(number)));
    }
    store.close().await.unwrap();
    let wal = std::fs::metadata(dir.path().join("parley.sqlite3-wal")).unwrap();
    assert_eq!(wal.len(), 0);
    drop(store);

    let store = Store::open(dir.path()).unwrap();
    let stored = store.list_messages(session).await.unwrap();
    let expected: Vec<_> = (0..50).map(|number| numbered(number).parts).collect();
    let stored: Vec<_> = stored.into_iter().map(|message| message.parts).collect();
    assert_eq!(stored, expected);
}
