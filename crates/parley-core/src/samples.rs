//! Data for benchmarks and measurements.

use crate::domain::{Role, SessionId, SessionSettings};
use crate::store::{NewMessage, Result, Store};

/// Adds a chat with 200 messages. Every reply has a code block.
pub async fn add_long_chat(store: &Store) -> Result<SessionId> {
    let session = store.create_session(SessionSettings::default()).await?.id;
    let paragraph = "Some **longer** text with `code` and a [link](https://a.example). ".repeat(6);
    let code = "/// Adds.\nfn add(a: u32, b: u32) -> u32 {\n    a + b // sum\n}\n\n".repeat(5);
    let reply = format!("## Answer\n\n{paragraph}\n\n- one\n- two\n\n```rust\n{code}```\n");
    for i in 0..100 {
        let question = NewMessage::text(Role::User, format!("Question {i}?"));
        store.append_message(session, question).await?;
        let reply = NewMessage::text(Role::Assistant, reply.clone());
        store.append_message(session, reply).await?;
    }
    Ok(session)
}
