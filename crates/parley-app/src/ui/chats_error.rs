//! Replaces the main window's contents when the chats cannot be opened.

use std::path::Path;

use iced::Widget;
use iced::widget::{button, center, column, text};
use iced::{Element, Length};

use super::style::STYLE;
use super::updates;
use crate::app::Message;
use crate::updates::Updates;

/// A newer version may open them.
pub fn view<'a>(error: &'a str, database: &'a Path, updates: &'a Updates) -> Element<'a, Message> {
    let line = |line| {
        text(line)
            .size(STYLE.text_size)
            .wrapping(text::Wrapping::WordOrGlyph)
    };
    let error = center(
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
    .height(Length::Fill);
    column![updates::banner(updates), error].boxed()
}
