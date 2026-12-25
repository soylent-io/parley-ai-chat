//! Views.

pub mod about;
mod chat;
pub mod chats_error;
pub mod confirm;
#[cfg(target_os = "macos")]
pub mod fonts;
pub mod format;
mod map_events;
mod models;
mod params;
pub mod settings;
mod sidebar;
pub mod style;

use std::path::Path;

use iced::widget::{Stack, row, rule};
use iced::{Element, Length, Theme};
use parley_core::settings::Settings;

use crate::app::Message;
use crate::chat::Chat;
use crate::models::Models;
use crate::providers::Providers;
use crate::sidebar::Sidebar;
use confirm::Confirm;

/// Full app name: main window title, About window.
pub const APP_NAME: &str = "Parley - AI Chat";
/// Short name where space is tight.
pub const SHORT_NAME: &str = "parley";

/// What the main window shows.
pub struct MainView<'a> {
    pub sidebar: &'a Sidebar,
    pub chat: &'a Chat,
    /// Colours the Markdown.
    pub theme: Theme,
    /// Covers everything else.
    pub dialog: Option<&'a Confirm>,
    pub settings_open: bool,
    pub settings: &'a Settings,
    pub providers: &'a Providers,
    pub models: &'a Models,
    pub log_dir: &'a Path,
    pub save_error: Option<&'a str>,
    pub window_section: settings::WindowSection,
}

pub fn main_window<'a>(view: &MainView<'a>) -> Element<'a, Message> {
    let pane = if view.settings_open {
        settings::view(view)
    } else {
        chat::view(view.chat, view.settings, view.models, &view.theme)
    };
    let window = row![
        sidebar::view(view.sidebar, &view.theme),
        rule::vertical(1),
        pane
    ]
    .width(Length::Fill)
    .height(Length::Fill);
    // Always a stack, so opening an overlay keeps the state of the widgets.
    Stack::with_children([window.into()])
        .extend(sidebar::menu(view.sidebar))
        .extend(view.dialog.map(confirm::view))
        .into()
}
