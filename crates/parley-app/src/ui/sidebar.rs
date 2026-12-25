//! Left sidebar: chat history (placeholder) and the Settings button.

use iced::widget::{button, column, container, text};
use iced::{Element, Length};

use super::style::STYLE;
use crate::app::Message;

/// Logical pixels.
const WIDTH: f32 = 260.0;

pub fn view<'a>() -> Element<'a, Message> {
    column![
        container(text("No chats yet").size(STYLE.text_size)).height(Length::Fill),
        button(text("⚙ Settings").size(STYLE.text_size))
            .style(button::text)
            .on_press(Message::OpenSettings),
    ]
    .width(WIDTH)
    .padding(STYLE.padding)
    .into()
}
