//! Replaces the main window's contents when the chats cannot be opened.

use std::path::Path;

use iced::Widget;
use iced::widget::{button, center, column, text};
use iced::{Element, Length};

use super::style::STYLE;
use crate::app::Message;

pub fn view<'a>(error: &'a str, database: &'a Path) -> Element<'a, Message> {
    let line = |line| {
        text(line)
            .size(STYLE.text_size)
            .wrapping(text::Wrapping::WordOrGlyph)
    };
    center(
        column![
            text("Parley cannot open your chats").size(STYLE.title_size),
            line(error.into()),
            line(database.to_string_lossy()),
            button(text("Quit").size(STYLE.text_size)).on_press(Message::Quit),
        ]
        .spacing(STYLE.spacing)
        .width(Length::Fit.max(480)),
    )
    .padding(STYLE.padding)
    .height(Length::Fill)
    .boxed()
}
