//! Store logs contain no chat content. Alone in its process: the subscriber is
//! global because store calls run on other threads.

use std::fs::File;

use parley_core::domain::{
    AttachmentKind, MessagePart, MessageStatus, Role, SessionSettings, Usage,
};
use parley_core::search::Query;
use parley_core::store::{AttachmentInfo, AttachmentSource, MessageUpdate, NewMessage, Store};

fn secret_text() -> Vec<MessagePart> {
    vec![MessagePart::Text {
        text: "secret-text".into(),
    }]
}

#[tokio::test]
async fn logs_contain_no_chat_content() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(File::create(&log).unwrap())
        .init();

    let store = Store::open(dir.path()).unwrap();
    let settings = SessionSettings {
        system_prompt: Some("secret-prompt".into()),
        ..SessionSettings::default()
    };
    let deleted = store.create_session(settings.clone()).await.unwrap().id;
    let kept = store.create_session(settings).await.unwrap().id;
    store
        .rename_session(deleted, "secret-title".into())
        .await
        .unwrap();
    let info = AttachmentInfo {
        file_name: "secret-file.txt".into(),
        media_type: "text/plain".into(),
        kind: AttachmentKind::Text,
    };
    let source = AttachmentSource::Bytes(b"secret-contents".into());
    let attachment = store.add_attachment(source, info.clone()).await.unwrap();
    for session in [deleted, kept] {
        let message = NewMessage {
            role: Role::Assistant,
            parts: secret_text(),
            attachments: vec![attachment.id],
            status: MessageStatus::Streaming,
            model: None,
        };
        let message = store.append_message(session, message).await.unwrap();
        let update = MessageUpdate {
            parts: secret_text(),
            status: MessageStatus::Streaming,
            usage: Usage::default(),
        };
        store.update_message(message.id, update).await.unwrap();
    }
    for input in ["secret-text", "\"secret", "se"] {
        let query = Query::new(input).unwrap();
        store.search(query, 50).await.unwrap();
    }
    store.delete_session(deleted).await.unwrap();
    let missing = AttachmentSource::Path(dir.path().join("secret-file.txt"));
    let error = store.add_attachment(missing, info).await.unwrap_err();
    tracing::info!(%error, ?error, "as a caller logs it");
    drop(store);

    // The sweep: one file to remove, one that cannot be removed.
    let attachments = dir.path().join("attachments");
    std::fs::write(attachments.join(".tmp-x"), "secret-contents").unwrap();
    std::fs::create_dir(attachments.join("0".repeat(64))).unwrap();
    Store::open(dir.path()).unwrap();

    let log = std::fs::read_to_string(log).unwrap();
    for line in [
        "session deleted",
        &deleted.to_string(),
        "interrupted messages marked as stopped",
        "unused attachments removed",
        "attachment file not removed",
        "as a caller logs it",
    ] {
        assert!(log.contains(line), "{line:?} missing:\n{log}");
    }
    assert!(!log.contains("secret"), "{log}");
}
