//! Views.

pub mod about;
pub mod chats_error;
pub mod settings;
mod sidebar;
pub mod style;

use std::path::Path;

use iced::widget::{center, row, rule, text};
use iced::{Element, Length};
use parley_core::os::Os;
use parley_core::settings::Settings;

use crate::app::Message;
use style::STYLE;

/// Full app name: main window title, About window.
pub const APP_NAME: &str = "Parley - AI Chat";
/// Short name where space is tight.
pub const SHORT_NAME: &str = "parley";

/// What the main window shows.
pub struct MainView<'a> {
    pub os: Os,
    pub settings_open: bool,
    pub settings: &'a Settings,
    pub log_dir: &'a Path,
    pub save_error: Option<&'a str>,
}

pub fn main_window<'a>(view: &MainView<'a>) -> Element<'a, Message> {
    let pane = if view.settings_open {
        settings::view(view)
    } else {
        center(text("No chat selected").size(STYLE.text_size)).into()
    };
    row![sidebar::view(), rule::vertical(1), pane]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
