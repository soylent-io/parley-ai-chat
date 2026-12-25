//! The chat pane: the open session's header, messages and composer.

mod attachments;
mod composer;
mod header;
mod markdown;
mod messages;
mod thumbnail;

use iced::widget::{button, center, column, container, rule, scrollable, sensor, stack, text};
use iced::{Element, Length, Theme};
use parley_core::settings::Settings;

use super::style::{STYLE, muted, small};
use crate::app::Message;
use crate::chat::{Action, Chat, Event, MESSAGES_ID, OpenChat, Position};
use crate::models::Models;

/// Longer lines are hard to read.
const MAX_WIDTH: f32 = 820.0;

/// `theme` colours the Markdown.
pub fn view<'a>(
    chat: &'a Chat,
    settings: &'a Settings,
    models: &'a Models,
    theme: &Theme,
) -> Element<'a, Message> {
    let Some(open) = chat.open_chat() else {
        return center(text("No chat selected").size(STYLE.text_size)).into();
    };
    let error = open.error.as_ref();
    let error = error.map(|error| small(error).style(text::danger));
    let notice = open.notice.as_ref();
    let notice = notice.map(muted);
    let bottom = column![notice, error, composer::view(chat, open, settings)]
        .spacing(STYLE.spacing)
        .max_width(MAX_WIDTH);
    let header = container(header::view(chat, open, settings, models)).max_width(MAX_WIDTH);
    let chat_view = column![
        container(header)
            .center_x(Length::Fill)
            .padding(iced::Padding::new(STYLE.spacing).horizontal(STYLE.padding)),
        rule::horizontal(1),
        message_list(chat, open, settings, theme),
        container(bottom)
            .center_x(Length::Fill)
            .padding(iced::Padding::new(STYLE.padding).top(STYLE.spacing)),
    ];
    let preview = open.preview.as_ref().map(attachments::preview);
    let drop_target = chat.is_drop_target.then(attachments::drop_target);
    // Always a stack, so the widgets below keep their state.
    stack![chat_view, preview, drop_target].into()
}

fn message_list<'a>(
    chat: &'a Chat,
    open: &'a OpenChat,
    settings: &'a Settings,
    theme: &Theme,
) -> Element<'a, Message> {
    let column = messages::view(chat, open, settings, theme);
    let content = container(column.max_width(MAX_WIDTH + 2.0 * messages::FRAME))
        .center_x(Length::Fill)
        .padding(STYLE.padding - messages::FRAME);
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
