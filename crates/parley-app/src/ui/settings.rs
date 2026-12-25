//! Settings view: one function per section.

use std::path::Path;

use iced::widget::{Column, button, checkbox, column, pick_list, row, scrollable, space, text};
use iced::{Alignment, Element, Length};
use parley_core::os::Os;
use parley_core::settings::ThemePreference;

use super::style::STYLE;
use super::{MainView, about};
use crate::app::{Message, WindowKind};

pub const KEEP_IN_DOCK_LABEL: &str = "Keep running in the Dock when the window is closed";

pub fn view<'a>(view: &MainView<'a>) -> Element<'a, Message> {
    let header = row![
        text("Settings").size(STYLE.title_size),
        space::horizontal(),
        button(text("Close").size(STYLE.text_size)).on_press(Message::CloseSettings),
    ]
    .align_y(Alignment::Center);
    let save_error = view
        .save_error
        .map(|e| text(format!("Could not save settings: {e}")).size(STYLE.small_text_size));

    scrollable(
        column![
            header,
            save_error,
            appearance(view.settings.theme),
            (view.os == Os::MacOs).then(|| window(view.settings.keep_in_dock)),
            diagnostics(view.log_dir),
            about_section(),
        ]
        .spacing(STYLE.padding)
        .padding(STYLE.padding),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn section(title: &str) -> Column<'_, Message> {
    column![text(title).size(STYLE.heading_size)].spacing(STYLE.spacing)
}

fn appearance<'a>(theme: ThemePreference) -> Column<'a, Message> {
    section("Appearance").push(
        row![
            text("Theme").size(STYLE.text_size),
            pick_list(ThemePreference::ALL, Some(theme), Message::ThemeChanged)
                .text_size(STYLE.text_size),
        ]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center),
    )
}

/// Only macOS keeps an app running without a window.
fn window<'a>(keep_in_dock: bool) -> Column<'a, Message> {
    section("Window").push(
        checkbox(keep_in_dock)
            .label(KEEP_IN_DOCK_LABEL)
            .text_size(STYLE.text_size)
            .on_toggle(Message::KeepInDockChanged),
    )
}

fn diagnostics(log_dir: &Path) -> Column<'_, Message> {
    section("Diagnostics")
        .push(text("Log folder").size(STYLE.text_size))
        .push(
            text(log_dir.to_string_lossy())
                .size(STYLE.small_text_size)
                .wrapping(text::Wrapping::WordOrGlyph),
        )
}

fn about_section<'a>() -> Column<'a, Message> {
    section("About")
        .push(text(about::VERSION_LABEL).size(STYLE.text_size))
        .push(text(about::COPYRIGHT).size(STYLE.small_text_size))
        .push(
            button(text(about::TITLE).size(STYLE.text_size))
                .on_press(Message::ShowWindow(WindowKind::About)),
        )
}
