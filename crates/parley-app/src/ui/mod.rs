//! Views.

pub mod about;
mod chat;
pub mod chats_error;
pub mod confirm;
mod downloads;
pub mod fonts;
pub use parley_core::format;
pub mod icons;
mod map_events;
pub mod menu;
mod models;
mod params;
mod selectable;
pub mod settings;
pub mod sidebar;
pub mod style;

use std::path::Path;

use iced::Widget;
use iced::widget::{Stack, container, row, stack};
use iced::{Element, Length, Theme};
use parley_core::os::Os;
use parley_core::settings::Settings;

use crate::app::Message;
use crate::chat::Chat;
use crate::downloads::Downloads;
use crate::models::Models;
use crate::providers::Providers;
use crate::sidebar::Sidebar;
use confirm::Confirm;
#[cfg(test)]
pub use models::{ENDPOINT_ID, ENDPOINT_WIDTH};

/// Full app name: main window title, About window.
pub const APP_NAME: &str = "Parley - AI Chat";

/// Settings and About are in it, not in the window.
pub const HAS_APP_MENU: bool = matches!(Os::current(), Os::MacOs);

/// In the macOS app menu.
#[cfg(target_os = "macos")]
pub fn menu_name() -> &'static str {
    APP_NAME.split(' ').next().unwrap_or(APP_NAME)
}

/// Short name where space is tight.
pub const SHORT_NAME: &str = "parley";

/// What the main window shows.
pub struct MainView<'a> {
    pub sidebar: &'a Sidebar,
    pub sidebar_width: f32,
    /// The divider is being dragged.
    pub sidebar_resizing: bool,
    pub chat: &'a Chat,
    pub downloads: &'a Downloads,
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
    let notices = downloads::notices(view.downloads);
    let pane = if view.settings_open {
        // Always a stack, so what is typed stays.
        stack![settings::view(view), notices.map(at_bottom)].boxed()
    } else {
        chat::view(view.chat, view.settings, view.models, &view.theme, notices)
    };
    let width = view.sidebar_width;
    let window = row![
        sidebar::view(view.sidebar, width, &view.theme),
        sidebar::divider(),
        pane
    ]
    .width(Length::Fill)
    .height(Length::Fill);
    // Always a stack, so opening an overlay keeps the state of the widgets.
    Stack::with_children([window.boxed()])
        .extend(sidebar::menu(view.sidebar, width))
        .extend(view.sidebar_resizing.then(sidebar::resize_cursor))
        .extend(view.dialog.map(confirm::view))
        .boxed()
}

/// Over the start of what is behind it.
fn at_top<'a>(content: impl Widget<Message> + 'a) -> Element<'a, Message> {
    container(content)
        .center_x(Length::Fill)
        .padding(style::STYLE.spacing)
        .boxed()
}

/// Over the end of what is behind it.
fn at_bottom<'a>(content: impl Widget<Message> + 'a) -> Element<'a, Message> {
    container(content)
        .center_x(Length::Fill)
        .align_bottom(Length::Fill)
        .padding(style::STYLE.spacing)
        .boxed()
}
