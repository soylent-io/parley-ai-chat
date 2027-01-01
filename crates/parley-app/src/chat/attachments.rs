//! Attachments: chips in the composer, images in the messages.

use std::path::PathBuf;

use iced::widget::image::Handle;
use jiff::ZonedDateTime;
use parley_core::Redacted;
use parley_core::attachment::{
    self, AttachError, MAX_COUNT, MAX_EDGE, MAX_TOTAL, PendingAttachment, RgbaImage, fits,
};
use parley_core::domain::{Attachment, AttachmentId, AttachmentKind, SessionId};
use parley_core::endpoint::Endpoint;
use parley_core::llm::ModelInfo;
use parley_core::store::Store;
use parley_platform::clipboard::Clip;

use super::Effect;
use crate::services::Services;
use crate::ui::format;

/// In pixels; shown at half of it, for displays with a scale factor of 2.
pub const THUMBNAIL_SIZE: u32 = 320;

/// Something to attach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    /// A copied image: a PNG file with this name.
    Image(String, Redacted<Vec<u8>>),
}

impl Source {
    fn name(&self) -> String {
        match self {
            Self::File(path) => attachment::file_name(path),
            Self::Image(name, _) => name.clone(),
        }
    }

    /// Checks and stores it. The error is for the user.
    pub async fn store(self, store: Store) -> Result<PendingAttachment, String> {
        let name = self.name();
        let stored = match self {
            Self::File(path) => attachment::ingest_file(&store, &path).await,
            Self::Image(name, png) => {
                attachment::ingest_bytes(&store, png.into_inner(), name, None).await
            }
        };
        stored.map_err(|error| {
            if let AttachError::Unreadable(_) | AttachError::Store(_) = error {
                tracing::warn!(%error, "file not attached");
            }
            format!("{name}: {error}")
        })
    }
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
                vec![Source::Image(name.to_string(), png)]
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
    pub stored: Option<PendingAttachment>,
}

pub(super) fn all_stored(chips: &[Chip]) -> bool {
    chips.iter().all(|chip| chip.stored.is_some())
}

pub(super) fn stored(chips: &[Chip]) -> impl Iterator<Item = &Attachment> {
    let stored = chips.iter().filter_map(|chip| chip.stored.as_ref());
    stored.map(|pending| &pending.attachment)
}

/// For chips that will not be sent.
pub(super) fn discard(chips: &[Chip]) -> Option<Effect> {
    let ids: Vec<_> = stored(chips).map(|attachment| attachment.id).collect();
    (!ids.is_empty()).then_some(Effect::Discard(ids))
}

/// For an attachment whose chip is gone.
pub(super) fn discard_unused(unused: &PendingAttachment) -> Effect {
    Effect::Discard(vec![unused.attachment.id])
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
                let text = format!("A message can have at most {MAX_COUNT} attachments.");
                add_error(self.error, &text);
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

    /// The chip is stored, or not.
    pub fn attached(
        &mut self,
        chip: u64,
        result: Result<PendingAttachment, String>,
    ) -> Option<Effect> {
        let Some(index) = self.chips.iter().position(|c| c.id == chip) else {
            // Removed in the meantime.
            return result.ok().as_ref().map(discard_unused);
        };
        let (error, discarded) = match result {
            Ok(pending) => {
                let attachment = &pending.attachment;
                let sizes = stored(self.chips).map(|attachment| attachment.byte_size);
                if fits(sizes, attachment.byte_size) {
                    self.chips[index].stored = Some(pending);
                    return None;
                }
                let error = format!(
                    "{}: The attachments of a message can have at most {} together.",
                    attachment.file_name,
                    format::size(MAX_TOTAL)
                );
                (error, Some(discard_unused(&pending)))
            }
            Err(error) => (error, None),
        };
        self.chips.remove(index);
        add_error(self.error, &error);
        discarded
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

/// An image over the messages.
#[derive(Debug, Clone)]
pub struct Preview {
    pub id: AttachmentId,
    pub name: String,
    /// The thumbnail until the image is loaded.
    pub image: Handle,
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
