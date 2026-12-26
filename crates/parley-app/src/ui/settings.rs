//! Settings view: one function or module per section.

mod new_chats;
mod providers;

use std::path::Path;

use iced::widget::{Column, button, checkbox, column, pick_list, row, scrollable, space, text};
use iced::{Alignment, Element, Length};
use parley_core::settings::ThemePreference;

use super::style::STYLE;
use super::{MainView, about};
use crate::app::{Message, WindowKind};

pub const KEEP_RUNNING_LABEL: &str = "Keep running when the window is closed";
pub const NO_TRAY_HINT: &str = "No system tray found, so Parley quits when its window is closed. \
     On GNOME, install the \"AppIndicator and KStatusNotifierItem Support\" extension and restart Parley.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSection {
    /// The [`KEEP_RUNNING_LABEL`] setting.
    KeepRunning,
    /// Linux: how to get a tray icon.
    NoTray,
    Hidden,
}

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
            window(view),
            new_chats::view(view),
            providers::view(view.providers, view.settings),
            downloads(view),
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

fn window<'a>(view: &MainView<'a>) -> Option<Column<'a, Message>> {
    let content: Element<'a, Message> = match view.window_section {
        WindowSection::KeepRunning => checkbox(view.settings.keep_running)
            .label(KEEP_RUNNING_LABEL)
            .text_size(STYLE.text_size)
            .on_toggle(Message::KeepRunningChanged)
            .into(),
        WindowSection::NoTray => text(NO_TRAY_HINT).size(STYLE.small_text_size).into(),
        WindowSection::Hidden => return None,
    };
    Some(section("Window").push(content))
}

fn downloads<'a>(view: &MainView<'a>) -> Column<'a, Message> {
    let folder = view.downloads.folder(view.settings);
    section("Downloads").push(super::downloads::settings(
        view.settings.downloads.mode,
        folder,
    ))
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
