//! Files in the composer and in messages, and what covers the chat for them.

use iced::widget::{Row, button, center, column, container, image, mouse_area, opaque, row, text};
use iced::{Alignment, Color, ContentFit, Element, Length, Theme, border};
use parley_core::domain::{Attachment, AttachmentId, AttachmentKind};

use super::messages::small_button;
use super::thumbnail::Thumbnail as ThumbnailImage;
use crate::app::Message;
use crate::chat::{Action, Chip, OpenChat, Preview, Thumbnail};
use crate::ui::format;
use crate::ui::style::{STYLE, body, muted};

const THUMBNAIL: f32 = 160.0;
/// In characters. The end of a longer name is kept, for its extension.
const MAX_NAME: usize = 32;

/// Above the text field.
pub fn chips(chips: &[Chip]) -> Option<Element<'_, Message>> {
    (!chips.is_empty()).then(|| wrapped(chips.iter().map(chip)))
}

fn chip(chip: &Chip) -> Element<'_, Message> {
    let stored = chip.stored.as_ref();
    let details = match stored {
        Some(pending) => format::size(pending.attachment.byte_size),
        None => "Reading…".into(),
    };
    let kind = stored.map(|pending| pending.attachment.kind);
    let source = stored.and_then(|pending| pending.source.as_deref());
    let label = label(kind, &chip.name, details, source);
    boxed(label.push(remove(Action::RemoveChip(chip.id))))
}

fn remove<'a>(action: Action) -> Element<'a, Message> {
    small_button("×")
        .style(button::text)
        .on_press(Message::Chat(action))
        .into()
}

/// Of a message while it is edited.
pub fn edited<'a>(open: &'a OpenChat, ids: &[AttachmentId]) -> Option<Element<'a, Message>> {
    let files: Vec<_> = open
        .attachments(ids)
        .map(|file| boxed(file_label(file).push(remove(Action::RemoveAttachment(file.id)))))
        .collect();
    (!files.is_empty()).then(|| wrapped(files))
}

/// Of a sent message.
pub fn sent<'a>(open: &'a OpenChat, ids: &[AttachmentId]) -> Option<Element<'a, Message>> {
    let files = ids.iter().filter_map(|id| open.files.get(id));
    let elements: Vec<_> = files
        .map(|file| match &file.thumbnail {
            Thumbnail::Loading => thumbnail(None),
            Thumbnail::Ready(handle) => button(thumbnail(Some(handle)))
                .padding(0)
                .style(button::text)
                .on_press(Message::Chat(Action::OpenPreview(file.attachment.id)))
                .into(),
            Thumbnail::None => boxed(file_label(&file.attachment)),
        })
        .collect();
    (!elements.is_empty()).then(|| wrapped(elements))
}

fn file_label(file: &Attachment) -> Row<'_, Message> {
    let size = format::size(file.byte_size);
    label(Some(file.kind), &file.file_name, size, None)
}

/// It has its size before the image is there, so nothing moves.
fn thumbnail(handle: Option<&image::Handle>) -> Element<'_, Message> {
    container(handle.map(ThumbnailImage::new))
        .center(THUMBNAIL)
        .style(container::rounded_box)
        .into()
}

fn wrapped<'a>(elements: impl IntoIterator<Item = Element<'a, Message>>) -> Element<'a, Message> {
    Row::with_children(elements)
        .spacing(STYLE.spacing)
        .wrap()
        .into()
}

fn boxed(content: Row<'_, Message>) -> Element<'_, Message> {
    container(content.spacing(STYLE.spacing).align_y(Alignment::Center))
        .padding([4.0, 8.0])
        .style(container::rounded_box)
        .into()
}

fn label<'a>(
    kind: Option<AttachmentKind>,
    name: &str,
    details: String,
    source: Option<&'a str>,
) -> Row<'a, Message> {
    let badge = kind.map(|kind| {
        muted(match kind {
            AttachmentKind::Image => "IMG",
            AttachmentKind::Pdf => "PDF",
            AttachmentKind::Text => "TXT",
            AttachmentKind::Other => "FILE",
        })
    });
    row![
        badge,
        column![body(short_name(name)), source.map(muted)],
        muted(details)
    ]
}

fn short_name(name: &str) -> String {
    let count = name.chars().count();
    if count <= MAX_NAME {
        return name.to_owned();
    }
    let end = 10;
    let start = name.chars().take(MAX_NAME - end - 1);
    let rest = name.chars().skip(count - end);
    start.chain(['…']).chain(rest).collect()
}

/// While files are dragged over the window.
pub fn drop_target<'a>() -> Element<'a, Message> {
    center(text("Drop files to attach").size(STYLE.title_size))
        .style(|theme: &Theme| {
            let palette = theme.extended_palette();
            let background = Color {
                a: 0.9,
                ..palette.background.base.color
            };
            container::background(background)
                .border(border::width(2).color(palette.primary.base.color))
        })
        .into()
}

/// A click anywhere closes it.
pub fn preview(preview: &Preview) -> Element<'_, Message> {
    let image = image(&preview.image)
        .content_fit(ContentFit::ScaleDown)
        .width(Length::Fill)
        .height(Length::Fill);
    let content = column![image, muted(&preview.name)]
        .spacing(STYLE.spacing)
        .align_x(Alignment::Center);
    let content = center(content)
        .padding(STYLE.padding)
        .style(|theme: &Theme| container::background(theme.palette().background));
    opaque(mouse_area(content).on_press(Message::Chat(Action::ClosePreview)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_keep_their_extension() {
        assert_eq!(short_name("a.png"), "a.png");
        let short = short_name(&format!("{}-ä2026.png", "ö".repeat(60)));
        assert_eq!(short.chars().count(), MAX_NAME);
        assert!(
            short.ends_with("-ä2026.png") && short.contains('…'),
            "{short}"
        );
    }
}
