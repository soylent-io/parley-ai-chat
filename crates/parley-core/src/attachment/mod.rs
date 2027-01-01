//! Files attached to messages: what is accepted, how it is stored, and what a
//! model gets.

mod classify;
mod images;
mod request;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;

use crate::domain::{Attachment, AttachmentKind, McpSource};
use crate::store::{AttachmentInfo, AttachmentSource, Store, StoreError};

pub use image::RgbaImage;
pub use images::{MAX_EDGE, decode_scaled, load_scaled};
pub use request::{Resolved, load, refusals, wrapped_resource};

use classify::{Class, SNIFFED, classify};

const MB: u64 = 1_000_000;

/// Per message.
pub const MAX_COUNT: usize = 20;
/// Of all attachments of a message together, as stored.
pub const MAX_TOTAL: u64 = 30 * MB;

/// Decoded images are large, so only a few are handled at a time.
static WORKERS: Semaphore = Semaphore::const_new(2);

/// Something to attach that is not in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub file_name: String,
    /// As given with the contents.
    pub media_type: Option<String>,
    pub data: Data,
    pub source: Option<McpSource>,
}

/// In `Debug` output only the size is shown.
#[derive(Clone, PartialEq, Eq)]
pub enum Data {
    /// What they are is found out.
    Bytes(Vec<u8>),
    /// Is text, whatever it looks like.
    Text(String),
}

impl fmt::Debug for Data {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bytes(bytes) => write!(f, "Bytes({})", bytes.len()),
            Self::Text(text) => write!(f, "Text({})", text.len()),
        }
    }
}

/// Why something cannot be attached. The text is for the user.
#[derive(Debug)]
pub enum AttachError {
    Unsupported,
    Empty,
    TooLarge(AttachmentKind),
    /// With its size in bytes.
    LongText(u64),
    TooManyPixels,
    BrokenImage,
    Unreadable(io::Error),
    Store(StoreError),
}

impl fmt::Display for AttachError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("Parley can attach images, PDFs and text files."),
            Self::Empty => f.write_str("The file is empty."),
            Self::TooLarge(kind) => {
                let what = match kind {
                    AttachmentKind::Image => "Images",
                    AttachmentKind::Pdf => "PDFs",
                    AttachmentKind::Text | AttachmentKind::Other => "Text files",
                };
                write!(f, "{what} can have at most {} MB.", max_size(*kind) / MB)
            }
            Self::LongText(size) => {
                // Rounded up: it must not look like the limit.
                let size = size.div_ceil(MB / 10);
                let (whole, tenth) = (size / 10, size % 10);
                let max = max_size(AttachmentKind::Text) / MB;
                write!(f, "The text has {whole}.{tenth} MB; the limit is {max} MB.")
            }
            Self::TooManyPixels => write!(
                f,
                "Images can have at most {} megapixels.",
                images::MAX_PIXELS / 1_000_000
            ),
            Self::BrokenImage => f.write_str("The image cannot be read."),
            Self::Unreadable(error) => write!(f, "The file cannot be read: {error}"),
            Self::Store(error) => write!(f, "The file could not be stored: {error}"),
        }
    }
}

impl std::error::Error for AttachError {}

impl From<io::Error> for AttachError {
    fn from(error: io::Error) -> Self {
        Self::Unreadable(error)
    }
}

impl From<StoreError> for AttachError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

const fn max_size(kind: AttachmentKind) -> u64 {
    match kind {
        AttachmentKind::Image => 30 * MB,
        AttachmentKind::Pdf => 32 * MB,
        AttachmentKind::Text | AttachmentKind::Other => MB,
    }
}

/// `start` may be only the start of a file with this size.
fn check(file_name: &str, start: &[u8], size: u64) -> Result<Class, AttachError> {
    let class = classify(file_name, start).ok_or(AttachError::Unsupported)?;
    let kind = class.kind();
    if size > max_size(kind) {
        return Err(AttachError::TooLarge(kind));
    }
    Ok(class)
}

/// Whether a message with attachments of these sizes may have one more.
pub fn fits(sizes: impl IntoIterator<Item = u64>, new: u64) -> bool {
    sizes.into_iter().sum::<u64>() + new <= MAX_TOTAL
}

/// Checks the contents and brings them into the form that is stored and sent.
/// `declared` is the media type given with the contents; it only names a kind of
/// text.
fn prepare(
    bytes: Vec<u8>,
    file_name: String,
    declared: Option<&str>,
) -> Result<(Vec<u8>, AttachmentInfo), AttachError> {
    if bytes.is_empty() {
        return Err(AttachError::Empty);
    }
    let class = check(&file_name, &bytes, bytes.len() as u64)?;
    let (bytes, media_type) = match class {
        Class::Image(format) => images::prepare(bytes, format)?,
        Class::Pdf => (bytes, "application/pdf"),
        Class::Text(known) => {
            let declared = declared.filter(|declared| declared.starts_with("text/"));
            let media_type = known.or(declared).unwrap_or("text/plain");
            (classify::to_utf8(bytes), media_type)
        }
    };
    let info = AttachmentInfo {
        file_name,
        media_type: media_type.to_owned(),
        kind: class.kind(),
        source: None,
    };
    Ok((bytes, info))
}

fn prepare_text(
    text: String,
    file_name: String,
    declared: Option<String>,
) -> Result<(Vec<u8>, AttachmentInfo), AttachError> {
    if text.is_empty() {
        return Err(AttachError::Empty);
    }
    let size = text.len() as u64;
    if size > max_size(AttachmentKind::Text) {
        return Err(AttachError::LongText(size));
    }
    let info = AttachmentInfo {
        file_name,
        media_type: declared.unwrap_or_else(|| "text/plain".into()),
        kind: AttachmentKind::Text,
        source: None,
    };
    Ok((text.into_bytes(), info))
}

/// Reads a file no further than needed to reject it.
fn read_file(path: &Path, file_name: &str) -> Result<Vec<u8>, AttachError> {
    let metadata = fs::metadata(path)?;
    // Reading a pipe or device may never end.
    if !metadata.is_file() {
        return Err(AttachError::Unsupported);
    }
    let mut file = File::open(path)?;
    let mut bytes = Vec::new();
    file.by_ref().take(SNIFFED as u64).read_to_end(&mut bytes)?;
    let size = metadata.len();
    let class = check(file_name, &bytes, size)?;
    // One more byte to find the end.
    let rest = size.saturating_sub(bytes.len() as u64) + 1;
    bytes.reserve_exact(usize::try_from(rest).unwrap_or(0));
    // It may be growing.
    file.take(max_size(class.kind())).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The last part of the path.
pub fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// Stores a file for a message to be sent.
pub async fn ingest_file(store: &Store, path: &Path) -> Result<Attachment, AttachError> {
    let path = path.to_owned();
    let prepare = move || {
        let name = file_name(&path);
        prepare(read_file(&path, &name)?, name, None)
    };
    ingest(store, None, prepare).await
}

/// Stores contents that are not in a file for a message to be sent.
pub async fn ingest_bytes(
    store: &Store,
    bytes: Vec<u8>,
    file_name: String,
    media_type: Option<String>,
) -> Result<Attachment, AttachError> {
    let item = Item {
        file_name,
        media_type,
        data: Data::Bytes(bytes),
        source: None,
    };
    ingest_item(store, item).await
}

/// Like [`ingest_bytes`].
pub async fn ingest_item(store: &Store, mut item: Item) -> Result<Attachment, AttachError> {
    let source = item.source.take();
    ingest(store, source, move || prepare_item(item)).await
}

fn prepare_item(item: Item) -> Result<(Vec<u8>, AttachmentInfo), AttachError> {
    match item.data {
        Data::Bytes(bytes) => prepare(bytes, item.file_name, item.media_type.as_deref()),
        Data::Text(text) => prepare_text(text, item.file_name, item.media_type),
    }
}

/// What the screen shows of an item.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Image(RgbaImage),
    Text(String),
}

/// Checks an item without storing it. `None` if it is of a kind that is not shown.
pub async fn content(item: Item) -> Result<Option<Content>, AttachError> {
    let _worker = WORKERS.acquire().await;
    let read = move || {
        let (bytes, info) = prepare_item(item)?;
        Ok(match info.kind {
            AttachmentKind::Image => {
                let image = images::scaled(&bytes, MAX_EDGE).ok_or(AttachError::BrokenImage)?;
                Some(Content::Image(image))
            }
            AttachmentKind::Text => {
                Some(Content::Text(String::from_utf8_lossy(&bytes).into_owned()))
            }
            AttachmentKind::Pdf | AttachmentKind::Other => None,
        })
    };
    spawn_blocking(read).await.map_err(io::Error::from)?
}

async fn ingest(
    store: &Store,
    source: Option<McpSource>,
    prepare: impl FnOnce() -> Result<(Vec<u8>, AttachmentInfo), AttachError> + Send + 'static,
) -> Result<Attachment, AttachError> {
    let _worker = WORKERS.acquire().await;
    let (bytes, info) = spawn_blocking(prepare).await.map_err(io::Error::from)??;
    let info = AttachmentInfo { source, ..info };
    let stored = store.add_attachment(AttachmentSource::Bytes(bytes), info);
    Ok(stored.await?)
}

#[cfg(test)]
mod tests;
