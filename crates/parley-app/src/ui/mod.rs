//! Views.

pub mod about;
pub mod chats_error;
pub mod confirm;
mod map_events;
pub mod settings;
mod sidebar;
pub mod style;

use std::path::Path;

use iced::widget::{Stack, center, row, rule, text};
use iced::{Element, Length};
use parley_core::settings::Settings;

use crate::app::Message;
use crate::providers::Providers;
use crate::sidebar::{Sidebar, title};
use confirm::Confirm;
use style::STYLE;

/// Full app name: main window title, About window.
pub const APP_NAME: &str = "Parley - AI Chat";
/// Short name where space is tight.
pub const SHORT_NAME: &str = "parley";

/// What the main window shows.
pub struct MainView<'a> {
    pub sidebar: &'a Sidebar,
    /// Covers everything else.
    pub dialog: Option<&'a Confirm>,
    pub settings_open: bool,
    pub settings: &'a Settings,
    pub providers: &'a Providers,
    pub log_dir: &'a Path,
    pub save_error: Option<&'a str>,
    pub window_section: settings::WindowSection,
}

pub fn main_window<'a>(view: &MainView<'a>) -> Element<'a, Message> {
    let pane = if view.settings_open {
        settings::view(view)
    } else {
        let label = view.sidebar.selected().map_or("No chat selected", title);
        center(text(label).size(STYLE.text_size)).into()
    };
    let window = row![sidebar::view(view.sidebar), rule::vertical(1), pane]
        .width(Length::Fill)
        .height(Length::Fill);
    // Always a stack, so opening an overlay keeps the state of the widgets.
    Stack::with_children([window.into()])
        .extend(sidebar::menu(view.sidebar))
        .extend(view.dialog.map(confirm::view))
        .into()
}
