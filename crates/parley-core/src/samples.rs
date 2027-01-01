//! Data for benchmarks and measurements.

use std::io::Cursor;

use image::{ImageFormat, Rgb, RgbImage};

use crate::attachment::{AttachError, ingest_bytes};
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

/// The file of a red image.
pub fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    RgbImage::from_pixel(width, height, Rgb([200, 30, 30]))
        .write_to(&mut bytes, ImageFormat::Png)
        .expect("written to memory");
    bytes.into_inner()
}

/// Adds a chat with 10 different photo-sized images, one per message.
pub async fn add_image_chat(store: &Store) -> std::result::Result<SessionId, AttachError> {
    let session = store.create_session(SessionSettings::default()).await?.id;
    for i in 0..10_u8 {
        let gradient = |x: u32, y: u32| {
            let [_, _, _, x] = (x / 8).to_be_bytes();
            let [_, _, _, y] = (y / 8).to_be_bytes();
            Rgb([x, y, i * 25])
        };
        let mut jpeg = Cursor::new(Vec::new());
        RgbImage::from_fn(2048, 1536, gradient)
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .expect("written to memory");
        let name = format!("photo-{i}.jpg");
        let pending = ingest_bytes(store, jpeg.into_inner(), name, None).await?;
        let message = NewMessage::from_user(&format!("Photo {i}"), vec![pending.attachment.id]);
        store.append_message(session, message).await?;
    }
    Ok(session)
}

/// Adds a chat with 150 different displayed formulas in 30 replies.
pub async fn add_math_chat(store: &Store) -> Result<SessionId> {
    let session = store.create_session(SessionSettings::default()).await?.id;
    for i in 0..30 {
        let question = NewMessage::text(Role::User, format!("Question {i}?"));
        store.append_message(session, question).await?;
        let reply = format!(
            r"With $x_{i} \ge 0$ and \(\alpha = {i}\):

$$x_{{{i}}} = \frac{{-b \pm \sqrt{{b^2 - {i}ac}}}}{{2a}}$$

\[\sum_{{k=1}}^{{{i}}} k^2 = \int_0^{{{i}}} f(x)\,dx\]

$$A_{{{i}}} = \begin{{pmatrix}} a & b \\ c & {i} \end{{pmatrix}}$$

$$
f_{{{i}}}(x) = \begin{{cases}} x^2 & \text{{if }} x \ge {i} \\ -x & \text{{otherwise}} \end{{cases}}
$$

$$\begin{{aligned}} a_{{{i}}} &= b + c \\ &= {i} \end{{aligned}}$$
"
        );
        let reply = NewMessage::text(Role::Assistant, reply);
        store.append_message(session, reply).await?;
    }
    Ok(session)
}
