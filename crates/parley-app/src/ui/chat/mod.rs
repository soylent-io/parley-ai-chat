//! The chat pane: the open session's header, messages and composer.

mod attachments;
mod composer;
mod formula;
mod header;
mod markdown;
mod messages;
mod prompt_menu;
mod sheet;
mod thumbnail;
mod tool_card;
mod tools;

use iced::Widget;
use iced::widget::{button, center, column, container, scrollable, sensor, stack, text};
use iced::{Alignment, Element, Length, Theme, border};

use super::MainView;
use super::requests::RequestsView;
use super::style::{STYLE, muted, scrolled, secondary, slot, small};
use crate::app::Message;
use crate::chat::{Action, Chat, Event, MESSAGES_ID, MenuView, OpenChat, Position};
pub use attachments::thumbnail;
pub use composer::is_long;

/// Longer lines are hard to read.
const MAX_WIDTH: f32 = 720.0;
/// Of the messages, relative to the text size.
const LINE_HEIGHT: f32 = 1.5;

/// `notices` go over the end of the messages, or over the top of what covers them,
/// which has its buttons below.
pub fn view<'a>(
    view: &MainView<'a>,
    notices: Option<Element<'a, Message>>,
    requests: &RequestsView<'a>,
) -> Element<'a, Message> {
    let (chat, settings, models) = (view.chat, view.settings, view.models);
    let Some(open) = chat.open_chat() else {
        let hint = center(text("No chat selected").size(STYLE.text_size));
        return stack![hint, notices.map(at_bottom)].boxed();
    };
    let error = open.error.as_ref();
    let error = error.map(|error| small(error).style(text::danger));
    let notice = open.notice.as_ref();
    let notice = notice.map(muted);
    let menu = chat.menu(open);
    let bottom = column![
        slot(notice, STYLE.spacing),
        slot(error, STYLE.spacing),
        composer::view(chat, open, settings, models, menu.is_some())
    ];
    let (over_messages, over_preview) = if chat.is_covered() {
        (None, notices)
    } else {
        (notices, None)
    };
    let chat_view = column![
        header::view(view, open),
        message_list(chat, open, requests, &view.theme, over_messages, menu),
        centered(bottom),
    ];
    let sheet = open.sheet.as_ref();
    let sheet = sheet.map(|sheet| sheet::view(chat, open, sheet, settings));
    let preview = open.preview.as_ref().map(attachments::preview);
    let drop_target = chat.is_drop_target.then(attachments::drop_target);
    // Always a stack, so the widgets below keep their state.
    stack![
        chat_view,
        sheet,
        preview,
        over_preview.map(at_top),
        drop_target
    ]
    .boxed()
}

/// Above or below the messages, as wide as they are.
fn centered<'a>(content: impl Widget<Message> + 'a) -> Element<'a, Message> {
    container(container(content).width(Length::Fill.max(MAX_WIDTH)))
        .center_x(Length::Fill)
        .padding(iced::Padding::new(STYLE.spacing).horizontal(STYLE.padding))
        .boxed()
}

fn message_list<'a>(
    chat: &'a Chat,
    open: &'a OpenChat,
    requests: &RequestsView<'a>,
    theme: &Theme,
    notices: Option<Element<'a, Message>>,
    menu: Option<MenuView>,
) -> Element<'a, Message> {
    let content = container(messages::view(chat, open, theme, requests))
        .center_x(Length::Fill)
        .padding(messages::PADDING);
    // `on_scroll` is silent while everything fits.
    let content =
        sensor(content).on_resize(|size| Message::ChatEvent(Event::ContentResized(size.height)));
    let list = scrolled(content)
        .id(MESSAGES_ID)
        // iced adds the rest of an animation to where the app scrolls.
        .smooth_scroll(false)
        .on_scroll(|scrollable::Scroll { viewport, .. }| {
            Message::ChatEvent(Event::Scrolled(Position {
                offset: viewport.absolute_offset().y,
                height: viewport.bounds.height,
                content_height: viewport.content.height,
            }))
        })
        .width(Length::Fill)
        .height(Length::Fill);
    let list = sensor(list).on_resize(|size| Message::ChatEvent(Event::ListResized(size.height)));
    let jump = open.scroll.is_away().then(|| {
        button(text("↓ Jump to latest").size(STYLE.text_size))
            .style(|theme, status| button::Style {
                border: border::rounded(16),
                ..secondary(theme, status)
            })
            .padding([6.0, 14.0])
            .on_press(Message::Chat(Action::JumpToLatest))
    });
    let menu = menu.map(prompt_menu::view);
    // As wide as the composer.
    let menu = menu.map(|menu| {
        container(container(menu).width(Length::Fill.max(MAX_WIDTH)))
            .padding(iced::Padding::default().horizontal(STYLE.padding - STYLE.spacing))
    });
    let over_list = (jump.is_some() || notices.is_some() || menu.is_some()).then(|| {
        at_bottom(
            column![jump, notices, menu]
                .align_x(Alignment::Center)
                .spacing(STYLE.spacing),
        )
    });
    stack![list, over_list].boxed()
}

/// Over the start of what is behind it.
fn at_top<'a>(content: impl Widget<Message> + 'a) -> Element<'a, Message> {
    container(content)
        .center_x(Length::Fill)
        .padding(STYLE.spacing)
        .boxed()
}

/// Over the end of what is behind it.
fn at_bottom<'a>(content: impl Widget<Message> + 'a) -> Element<'a, Message> {
    container(content)
        .center_x(Length::Fill)
        .align_bottom(Length::Fill)
        .padding(STYLE.spacing)
        .boxed()
}
