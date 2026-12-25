//! The chat pane: the open session's messages above the composer.

mod composer;
mod markdown;
mod messages;

use iced::widget::{button, center, column, container, scrollable, sensor, stack, text};
use iced::{Element, Length, Theme};
use parley_core::settings::Settings;

use super::style::{STYLE, small};
use crate::app::Message;
use crate::chat::{Action, Chat, Event, MESSAGES_ID, OpenChat, Position};

/// Longer lines are hard to read.
const MAX_WIDTH: f32 = 820.0;

/// `theme` colours the Markdown.
pub fn view<'a>(chat: &'a Chat, settings: &'a Settings, theme: &Theme) -> Element<'a, Message> {
    let Some(open) = chat.open_chat() else {
        return center(text("No chat selected").size(STYLE.text_size)).into();
    };
    let error = open.error.as_ref();
    let error = error.map(|error| small(error).style(text::danger));
    let bottom = column![error, composer::view(chat, open, settings)]
        .spacing(STYLE.spacing)
        .max_width(MAX_WIDTH);
    column![
        message_list(chat, open, settings, theme),
        container(bottom)
            .center_x(Length::Fill)
            .padding(iced::Padding::new(STYLE.padding).top(STYLE.spacing)),
    ]
    .into()
}

fn message_list<'a>(
    chat: &'a Chat,
    open: &'a OpenChat,
    settings: &'a Settings,
    theme: &Theme,
) -> Element<'a, Message> {
    let messages = messages::view(open, chat.can_retry(open, settings), theme);
    let content = container(messages.max_width(MAX_WIDTH))
        .center_x(Length::Fill)
        .padding(STYLE.padding);
    // `on_scroll` is silent while everything fits.
    let content =
        sensor(content).on_resize(|size| Message::ChatEvent(Event::ContentResized(size.height)));
    let list = scrollable(content)
        .id(MESSAGES_ID)
        .on_scroll(|viewport| {
            Message::ChatEvent(Event::Scrolled(Position {
                offset: viewport.absolute_offset().y,
                height: viewport.bounds().height,
                content_height: viewport.content_bounds().height,
            }))
        })
        .width(Length::Fill)
        .height(Length::Fill);
    let list = sensor(list).on_resize(|size| Message::ChatEvent(Event::ListResized(size.height)));
    let jump = open.scroll.is_away().then(|| {
        container(
            button(text("↓ Jump to latest").size(STYLE.text_size))
                .style(button::secondary)
                .on_press(Message::Chat(Action::JumpToLatest)),
        )
        .center_x(Length::Fill)
        .align_bottom(Length::Fill)
        .padding(STYLE.spacing)
    });
    stack![list, jump].into()
}
