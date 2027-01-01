//! Attachments: chips in the composer, images in the messages.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;

use iced::widget::image::Handle;
use jiff::ZonedDateTime;
use parley_core::attachment::{
    self, AttachError, Content, Data, Item, MAX_COUNT, MAX_EDGE, MAX_TOTAL, RgbaImage, fits,
};
use parley_core::domain::{
    Attachment, AttachmentId, AttachmentKind, ResourceRef, ResultContent, SessionId,
};
use parley_core::endpoint::Endpoint;
use parley_core::llm::ModelInfo;
use parley_core::markdown::is_web_link;
use parley_core::mcp::ServerId;
use parley_core::store::Store;
use parley_core::text::visible;
use parley_mcp::Mcp;
use parley_platform::clipboard::Clip;

use super::{Action, Effect, OpenChat};
use crate::services::Services;
use crate::ui::format;

/// In pixels; shown at half of it, for displays with a scale factor of 2.
pub const THUMBNAIL_SIZE: u32 = 320;

/// In bytes; longer texts are cut off in the preview.
const MAX_PREVIEW: usize = 100_000;

/// Something to attach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    /// A copied image, or contents in the result of a tool.
    Item(Box<Item>),
    /// To be stored again, as a file of its own.
    Stored(Box<Attachment>),
    /// To be read from the server.
    Resource {
        server: ServerId,
        uri: String,
        name: String,
    },
}

impl Source {
    fn name(&self) -> String {
        match self {
            Self::File(path) => attachment::file_name(path),
            Self::Item(item) => item.file_name.clone(),
            Self::Stored(file) => file.file_name.clone(),
            Self::Resource { uri, name, .. } => parley_mcp::file_name(uri, name),
        }
    }

    /// From the result of a tool if it has the contents, else from the server.
    pub fn of_result(open: &OpenChat, of: &ResourceRef, embedded: Option<&ResultContent>) -> Self {
        let file_name = parley_mcp::file_name(&of.uri, &of.name);
        match embedded {
            Some(ResultContent::Text { text }) => Self::Item(Box::new(Item {
                file_name,
                media_type: of.mime_type.clone(),
                data: Data::Text(embedded_text(of, text).to_owned()),
                source: Some(of.source()),
            })),
            Some(ResultContent::Attachment { id }) if let Some(file) = open.files.get(id) => {
                Self::Stored(Box::new(Attachment {
                    file_name,
                    source: Some(of.source()),
                    ..file.attachment.clone()
                }))
            }
            _ => Self::Resource {
                server: of.server_id.clone(),
                uri: of.uri.clone(),
                name: of.name.clone(),
            },
        }
    }

    /// Checks and stores it. A resource may have several contents. The errors are for
    /// the user.
    pub async fn store(self, store: Store, mcp: Mcp) -> Vec<Result<Attachment, String>> {
        let name = self.name();
        let item = match self {
            Self::File(path) => {
                let stored = attachment::ingest_file(&store, &path).await;
                return vec![stored.map_err(|error| not_attached(&name, &error))];
            }
            Self::Item(item) => *item,
            Self::Stored(file) => match tokio::fs::read(store.attachment_path(&file)).await {
                Ok(bytes) => Item {
                    file_name: name,
                    media_type: Some(file.media_type),
                    data: Data::Bytes(bytes),
                    source: file.source,
                },
                Err(error) => return vec![Err(not_attached(&name, &error.into()))],
            },
            Self::Resource { server, uri, name } => {
                return read_and_ingest(&store, &mcp, &server, uri, &name).await;
            }
        };
        vec![ingest(&store, item).await]
    }
}

fn embedded_text<'a>(of: &ResourceRef, text: &'a str) -> &'a str {
    text.strip_prefix(&ResourceRef::heading(&of.uri))
        .unwrap_or(text)
}

/// What "Open" does with what a tool gave or refers to. Only web pages leave Parley.
pub fn opened(of: &ResourceRef, embedded: Option<&ResultContent>) -> Action {
    if is_web_link(&of.uri) {
        return Action::OpenLinkOfCard(of.uri.clone());
    }
    match embedded {
        Some(ResultContent::Text { text }) => {
            Action::ShowText(of.name.clone(), embedded_text(of, text).to_owned())
        }
        Some(ResultContent::Attachment { id }) => Action::OpenPreview(*id),
        None => Action::OpenResource(Box::new(of.clone())),
    }
}

/// Each of the contents of a resource. No more than a message can have.
pub(super) async fn read_and_ingest(
    store: &Store,
    mcp: &Mcp,
    server: &ServerId,
    uri: String,
    name: &str,
) -> Vec<Result<Attachment, String>> {
    let shown = parley_mcp::file_name(&uri, name);
    let items = match mcp.read(server, uri, name).await {
        Ok(items) => items,
        Err(error) => return vec![Err(format!("{shown}: {error}"))],
    };
    let is_cut = items.len() > MAX_COUNT;
    let mut stored = vec![];
    for item in items.into_iter().take(MAX_COUNT) {
        stored.push(match item {
            Ok(item) => ingest(store, item).await,
            Err(error) => Err(error),
        });
    }
    if is_cut {
        stored.push(Err(format!("{shown}: {}", too_many())));
    }
    stored
}

fn not_attached(name: &str, error: &AttachError) -> String {
    if let AttachError::Unreadable(_) | AttachError::Store(_) = error {
        tracing::warn!(%error, "file not attached");
    }
    format!("{name}: {error}")
}

/// The error is for the user.
pub(super) async fn ingest(store: &Store, item: Item) -> Result<Attachment, String> {
    let name = item.file_name.clone();
    let stored = attachment::ingest_item(store, item).await;
    stored.map_err(|error| not_attached(&name, &error))
}

/// What a paste brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pasted {
    Attachments(Vec<Source>),
    Text(String),
}

impl Pasted {
    /// `now` names an image.
    pub fn from_clip(clip: Clip, now: &ZonedDateTime) -> Self {
        Self::Attachments(match clip {
            Clip::Files(paths) => paths.into_iter().map(Source::File).collect(),
            Clip::Image(png) => {
                let name = now.strftime("pasted-image-%Y%m%d-%H%M%S.png");
                vec![Source::Item(Box::new(Item {
                    file_name: name.to_string(),
                    media_type: None,
                    data: Data::Bytes(png.into_inner()),
                    source: None,
                }))]
            }
        })
    }
}

/// An attachment in the composer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub id: u64,
    pub name: String,
    /// `None` until it is stored.
    pub stored: Option<Attachment>,
}

pub(super) fn all_stored(chips: &[Chip]) -> bool {
    chips.iter().all(|chip| chip.stored.is_some())
}

pub(super) fn stored(chips: &[Chip]) -> impl Iterator<Item = &Attachment> {
    chips.iter().filter_map(|chip| chip.stored.as_ref())
}

/// For chips that will not be sent.
pub(super) fn discard(chips: &[Chip]) -> Option<Effect> {
    discard_files(stored(chips))
}

pub(super) fn discard_files<'a>(files: impl IntoIterator<Item = &'a Attachment>) -> Option<Effect> {
    let ids: Vec<_> = files.into_iter().map(|file| file.id).collect();
    (!ids.is_empty()).then_some(Effect::Discard(ids))
}

/// What the user wrote and did not send.
#[derive(Default)]
pub(super) struct Unsent {
    pub text: String,
    pub chips: Vec<Chip>,
}

impl Unsent {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.chips.is_empty()
    }

    /// With what was written since.
    pub fn followed_by(mut self, newer: Self) -> Self {
        if self.text.trim().is_empty() {
            self.text = newer.text;
        } else if !newer.text.trim().is_empty() {
            self.text = format!("{}\n\n{}", self.text.trim_end(), newer.text);
        }
        self.chips.extend(newer.chips);
        self
    }
}

/// Several files may fail together.
fn add_error(error: &mut Option<String>, text: &str) {
    match error {
        None => *error = Some(text.to_owned()),
        Some(error) if error.lines().any(|line| line == text) => {}
        Some(error) => {
            error.push('\n');
            error.push_str(text);
        }
    }
}

fn too_many() -> String {
    format!("A message can have at most {MAX_COUNT} attachments.")
}

/// Why a message with these files cannot have another one. `count`: also of those
/// that are not stored yet.
pub(super) fn no_room<'a>(
    count: usize,
    files: impl Iterator<Item = &'a Attachment>,
    new: &Attachment,
) -> Option<String> {
    if count >= MAX_COUNT {
        return Some(too_many());
    }
    let fits = fits(files.map(|file| file.byte_size), new.byte_size);
    (!fits).then(|| {
        format!(
            "{}: The attachments of a message can have at most {} together.",
            new.file_name,
            format::size(MAX_TOTAL)
        )
    })
}

/// The attachments of a message being written, and what went wrong with them.
pub(super) struct Composing<'a> {
    pub session: SessionId,
    pub chips: &'a mut Vec<Chip>,
    pub error: &'a mut Option<String>,
    /// Numbers the chips.
    pub last_chip: &'a mut u64,
}

impl Composing<'_> {
    pub fn attach(&mut self, sources: Vec<Source>) -> Vec<Effect> {
        // Dropped files arrive one by one; an error belongs to all of them.
        if all_stored(self.chips) {
            *self.error = None;
        }
        let mut effects = Vec::new();
        for source in sources {
            if self.chips.len() >= MAX_COUNT {
                add_error(self.error, &too_many());
                break;
            }
            *self.last_chip += 1;
            self.chips.push(Chip {
                id: *self.last_chip,
                name: source.name(),
                stored: None,
            });
            effects.push(Effect::Attach(self.session, *self.last_chip, source));
        }
        effects
    }

    /// What the chip stands for is stored, or not. Further files follow it.
    pub fn attached(
        &mut self,
        chip: u64,
        results: Vec<Result<Attachment, String>>,
    ) -> Option<Effect> {
        let files = results.iter().filter_map(|result| result.as_ref().ok());
        let Some(mut index) = self.chips.iter().position(|c| c.id == chip) else {
            // Removed in the meantime.
            return discard_files(files);
        };
        self.chips.remove(index);
        let mut unused = vec![];
        for result in results {
            match result {
                Ok(file) => match self.insert(index, file) {
                    None => index += 1,
                    Some(file) => unused.push(file),
                },
                Err(error) => add_error(self.error, &error),
            }
        }
        discard_files(&unused)
    }

    /// Files that are stored already. Returns the effect for those without room.
    pub fn add(&mut self, files: Vec<Attachment>) -> Option<Effect> {
        let mut unused = vec![];
        for file in files {
            unused.extend(self.insert(self.chips.len(), file));
        }
        discard_files(&unused)
    }

    /// Gives the file back if there is no room for it.
    fn insert(&mut self, index: usize, file: Attachment) -> Option<Attachment> {
        if let Some(error) = no_room(self.chips.len(), stored(self.chips), &file) {
            add_error(self.error, &error);
            return Some(file);
        }
        *self.last_chip += 1;
        let chip = Chip {
            id: *self.last_chip,
            name: file.file_name.clone(),
            stored: Some(file),
        };
        self.chips.insert(index, chip);
        None
    }

    pub fn remove(&mut self, chip: u64) -> Option<Effect> {
        let index = self.chips.iter().position(|c| c.id == chip)?;
        *self.error = None;
        discard(&[self.chips.remove(index)])
    }
}

/// An attachment of a message.
#[derive(Debug, Clone)]
pub struct SentFile {
    pub attachment: Attachment,
    pub thumbnail: Thumbnail,
}

#[derive(Debug, Clone)]
pub enum Thumbnail {
    Loading,
    Ready(Handle),
    /// Not an image, or not readable.
    None,
}

impl SentFile {
    /// With the effect that loads its thumbnail.
    pub(super) fn new(session: SessionId, attachment: Attachment) -> (Self, Option<Effect>) {
        let (thumbnail, load) = if attachment.kind == AttachmentKind::Image {
            let load = Effect::LoadImage(session, attachment.clone(), ImageSize::Thumbnail);
            (Thumbnail::Loading, Some(load))
        } else {
            (Thumbnail::None, None)
        };
        let file = Self {
            attachment,
            thumbnail,
        };
        (file, load)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageSize {
    Thumbnail,
    Preview,
}

/// A file or a resource over the messages.
#[derive(Debug, Clone)]
pub struct Preview {
    /// `None` for a resource that is only shown.
    pub file: Option<Attachment>,
    /// Of the request that loads it.
    pub(super) number: u64,
    pub name: String,
    pub shown: Shown,
}

#[derive(Debug, Clone)]
pub enum Shown {
    Loading,
    /// The thumbnail until the image is loaded.
    Image(Handle),
    Text(String),
    /// Why there is nothing to see.
    Nothing(String),
}

impl Preview {
    pub(super) fn is_loading(&self) -> bool {
        matches!(self.shown, Shown::Loading)
    }

    pub(super) fn is_of(&self, id: AttachmentId) -> bool {
        self.file.as_ref().is_some_and(|file| file.id == id)
    }
}

impl Shown {
    pub fn text(text: &str) -> Self {
        let end = text.floor_char_boundary(MAX_PREVIEW);
        let mut shown = visible(&text[..end]).into_owned();
        if end < text.len() {
            shown.push_str("\n…\n(The rest is not shown here.)");
        }
        Self::Text(shown)
    }
}

/// Reads a resource only to show it.
pub(super) async fn read_shown(mcp: Mcp, of: ResourceRef) -> Shown {
    let items = mcp.read(&of.server_id, of.uri, &of.name).await;
    // There is at least one.
    let item = items.and_then(|items| {
        items
            .into_iter()
            .next()
            .unwrap_or(Err("The resource is empty.".into()))
    });
    let content = match item {
        Ok(item) => attachment::content(item).await,
        Err(error) => return Shown::Nothing(error),
    };
    match content {
        Ok(Some(Content::Image(image))) => {
            let (width, height) = image.dimensions();
            Shown::Image(Handle::from_rgba(width, height, image.into_raw()))
        }
        Ok(Some(Content::Text(text))) => Shown::text(&text),
        Ok(None) => Shown::Nothing("There is no preview of this kind of file.".into()),
        Err(error) => Shown::Nothing(error.to_string()),
    }
}

pub(super) async fn load_text(path: PathBuf) -> Shown {
    let read = move || {
        let mut bytes = vec![];
        // One more, to see that there is more, and the rest of a character.
        let file = File::open(path)?.take(MAX_PREVIEW as u64 + 4);
        { file }.read_to_end(&mut bytes)?;
        std::io::Result::Ok(bytes)
    };
    match tokio::task::spawn_blocking(read).await {
        Ok(Ok(bytes)) => Shown::text(&String::from_utf8_lossy(&bytes)),
        _ => Shown::Nothing("The file cannot be read.".into()),
    }
}

pub(super) async fn load_image(path: PathBuf, size: ImageSize) -> Option<Handle> {
    let max_edge = match size {
        ImageSize::Thumbnail => THUMBNAIL_SIZE,
        ImageSize::Preview => MAX_EDGE,
    };
    let image = attachment::load_scaled(path, max_edge).await?;
    Some(image_handle(image))
}

pub fn image_handle(image: RgbaImage) -> Handle {
    let (width, height) = image.dimensions();
    Handle::from_rgba(width, height, image.into_raw())
}

/// New attachments the model may not accept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub(super) endpoint: Endpoint,
    pub(super) model: String,
    pub(super) attachments: Vec<Attachment>,
}

impl Check {
    /// `None` if there are only text files, which every model gets as text.
    pub(super) fn new(
        endpoint: &Endpoint,
        model: &str,
        mut attachments: Vec<Attachment>,
    ) -> Option<Self> {
        attachments.retain(|attachment| attachment.kind != AttachmentKind::Text);
        (!attachments.is_empty()).then(|| Self {
            endpoint: endpoint.clone(),
            model: model.to_owned(),
            attachments,
        })
    }

    /// Why the message cannot be sent, if so. `listed`: see [`Models::known`].
    ///
    /// [`Models::known`]: crate::models::Models::known
    pub(super) async fn refusal(
        &self,
        listed: Option<Vec<ModelInfo>>,
        services: &Services,
    ) -> Option<String> {
        // Without its key the request itself fails and says why.
        let protocol = services.protocol(&self.endpoint, listed).await.ok()?;
        let capabilities = protocol.attachment_support(&self.model).await;
        attachment::refusals(&self.model, &capabilities, &self.attachments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only web pages leave Parley.
    #[test]
    fn what_open_does() {
        let of = |uri: &str| ResourceRef {
            server_id: "s".into(),
            uri: uri.into(),
            name: "n".into(),
            mime_type: None,
            embedded: None,
        };
        let id = AttachmentId::generate();
        let text = ResultContent::Text {
            text: "Resource file:///a:\nin".into(),
        };
        let image = ResultContent::Attachment { id };
        for (uri, embedded, expected) in [
            (
                "https://a.b/",
                Some(&text),
                "OpenLinkOfCard(\"https://a.b/\")",
            ),
            ("HTTP://a.b/", None, "OpenLinkOfCard(\"HTTP://a.b/\")"),
            ("file:///a", Some(&text), "ShowText(\"n\", \"in\")"),
            ("file:///a", None, "OpenResource("),
            ("mailto:a@b.c", None, "OpenResource("),
            ("javascript:x", None, "OpenResource("),
            ("file:///a", Some(&image), "OpenPreview("),
        ] {
            let action = format!("{:?}", opened(&of(uri), embedded));
            assert!(action.starts_with(expected), "{uri}: {action}");
        }
    }
}
