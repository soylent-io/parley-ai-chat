//! Files in the composer and in messages, and what covers the chat for them.

use iced::Widget;
use iced::widget::{Row, button, center, column, container, image, mouse_area, opaque, row, text};
use iced::{Alignment, Color, ContentFit, Element, Length, Theme, border};
use parley_core::domain::{Attachment, AttachmentId, AttachmentKind};

use super::thumbnail::Thumbnail as ThumbnailImage;
use crate::app::Message;
use crate::chat::{Action, Chip, OpenChat, Preview, Thumbnail};
use crate::downloads::{Subject, save_message};
use crate::ui::format;
use crate::ui::style::{STYLE, body, muted, small_button};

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
        .boxed()
}

fn save(file: &Attachment) -> Element<'_, Message> {
    small_button("Save")
        .style(button::text)
        .on_press_with(|| save_message(Subject::Attachment(Box::new(file.clone()))))
        .boxed()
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
                .boxed(),
            Thumbnail::None => boxed(file_label(&file.attachment).push(save(&file.attachment))),
        })
        .collect();
    (!elements.is_empty()).then(|| wrapped(elements))
}

fn file_label(file: &Attachment) -> Row<Element<'_, Message>> {
    let size = format::size(file.byte_size);
    label(Some(file.kind), &file.file_name, size, None)
}

/// It has its size before the image is there, so nothing moves.
pub fn thumbnail(handle: Option<&image::Handle>) -> Element<'_, Message> {
    container(handle.map(ThumbnailImage::new))
        .center(THUMBNAIL)
        .style(container::rounded_box)
        .boxed()
}

fn wrapped<'a>(elements: impl IntoIterator<Item = Element<'a, Message>>) -> Element<'a, Message> {
    Row::with_children(elements)
        .spacing(STYLE.spacing)
        .wrap()
        .boxed()
}

fn boxed(content: Row<Element<'_, Message>>) -> Element<'_, Message> {
    container(content.spacing(STYLE.spacing).align_y(Alignment::Center))
        .padding([4.0, 8.0])
        .style(container::rounded_box)
        .boxed()
}

fn label<'a>(
    kind: Option<AttachmentKind>,
    name: &str,
    details: String,
    source: Option<&'a str>,
) -> Row<Element<'a, Message>> {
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
            let palette = theme.palette();
            let background = Color {
                a: 0.9,
                ..palette.background.base.color
            };
            container::background(background)
                .border(border::width(2).color(palette.primary.base.color))
        })
        .boxed()
}

/// A click anywhere else than on Save closes it.
pub fn preview<'a>(open: &'a OpenChat, preview: &'a Preview) -> Element<'a, Message> {
    let image = image(&preview.image)
        .content_fit(ContentFit::ScaleDown)
        .width(Length::Fill)
        .height(Length::Fill);
    let file = open.files.get(&preview.id);
    let save = file.map(|file| save(&file.attachment));
    let content = column![image, caption(&preview.name, save)]
        .spacing(STYLE.spacing)
        .align_x(Alignment::Center);
    let content = center(content)
        .padding(STYLE.padding)
        .style(|theme: &Theme| container::background(theme.seed().background));
    opaque(mouse_area(content).on_press(Message::Chat(Action::ClosePreview))).boxed()
}

/// A long name leaves room for the button.
fn caption<'a>(name: &'a str, save: Option<Element<'a, Message>>) -> Element<'a, Message> {
    row![muted(name), save]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
        .wrap()
        .align_x(Alignment::Center)
        .boxed()
}

#[cfg(test)]
mod tests {
    use iced::Size;
    use iced_test::Simulator;

    use super::*;

    #[test]
    fn a_long_name_leaves_room_for_save() {
        let name = "Photo of a mountain lake ".repeat(8);
        let bounds = |name: &str| {
            let save = button("Save").on_press(Message::Chat(Action::ClosePreview));
            let mut ui = Simulator::with_size(
                iced::Settings::default(),
                Size::new(420.0, 300.0),
                caption(name, Some(save.boxed())),
            );
            ui.find("Save").unwrap().visible_bounds().unwrap()
        };
        assert!((bounds(&name).width - bounds("a.png").width).abs() < 0.1);
    }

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
