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
pub mod question;
mod requests;
mod selectable;
pub mod settings;
pub mod sidebar;
pub mod style;
pub mod updates;

use iced::Widget;
use std::any::Any;

use iced::Rectangle;
use iced::advanced::widget::operation::{Focusable, Outcome, focusable, scope};
use iced::advanced::widget::{Operation, operate};
use iced::widget::{Id, Stack, column, container, row};
use iced::{Element, Length, Task, Theme};
use parley_core::os::Os;
use parley_core::settings::Settings;

use crate::app::Message;
use crate::chat::Chat;
use crate::downloads::Downloads;
use crate::models::Models;
use crate::requests::Requests;
use crate::servers::{Question, Servers};
use crate::sidebar::Sidebar;
use crate::updates::Updates;
use confirm::Confirm;
#[cfg(test)]
pub use models::{ENDPOINT_ID, ENDPOINT_WIDTH};
use requests::RequestsView;

pub use parley_core::dirs::{APP as SHORT_NAME, APP_NAME};

/// Settings and About are in it, not in the window.
pub const HAS_APP_MENU: bool = matches!(Os::current(), Os::MacOs);

/// In the macOS app menu.
#[cfg(target_os = "macos")]
pub fn menu_name() -> &'static str {
    APP_NAME.split(' ').next().unwrap_or(APP_NAME)
}

/// What the main window shows.
pub struct MainView<'a> {
    pub sidebar: &'a Sidebar,
    pub sidebar_width: f32,
    /// The divider is being dragged.
    pub sidebar_resizing: bool,
    pub chat: &'a Chat,
    pub downloads: &'a Downloads,
    pub updates: &'a Updates,
    /// Colours the Markdown.
    pub theme: Theme,
    /// Covers everything else.
    pub dialog: Option<&'a Confirm>,
    /// As above; comes after `dialog`.
    pub question: Option<&'a Question>,
    /// On the tool cards, or below `dialog` and `question`.
    pub requests: &'a Requests,
    pub servers: &'a Servers,
    pub settings: &'a Settings,
    pub models: &'a Models,
}

pub fn main_window<'a>(view: &MainView<'a>) -> Element<'a, Message> {
    let notices = downloads::notices(view.downloads);
    let requests = RequestsView {
        requests: view.requests,
        settings: view.settings,
        models: view.models,
    };
    let pane = column![
        updates::banner(view.updates),
        chat::view(view, notices, &requests)
    ];
    let width = view.sidebar_width;
    let window = row![
        sidebar::view(view.sidebar, width, &view.theme),
        sidebar::divider(),
        pane
    ]
    .width(Length::Fill)
    .height(Length::Fill);
    // Always a stack, so opening an overlay keeps the state of the widgets.
    let window = Stack::with_children([window.boxed()])
        .extend(sidebar::menu(view.sidebar, width))
        .extend(view.sidebar_resizing.then(sidebar::resize_cursor))
        .extend(requests.sheet())
        .extend(view.dialog.map(confirm::view))
        .extend(view.question.map(question::view));
    container(window).id(MAIN_ID).boxed()
}

const MAIN_ID: Id = Id::new("main");

/// Focuses the widget of the main window and no other there. iced's `focus` also
/// takes the focus from the other windows.
pub fn focus<T: Send + 'static>(id: impl Into<Id>) -> Task<T> {
    operate(scope(MAIN_ID, focusable::focus(id.into())))
}

/// Whether a field of the main window has the focus or text there is selected.
pub fn in_use() -> Task<bool> {
    operate(scope(MAIN_ID, InUse(false)))
}

struct InUse(bool);

impl Operation<bool> for InUse {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<bool>)) {
        operate(self);
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        self.0 |= state.is_focused();
    }

    fn custom(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Any) {
        self.0 |= selectable::is_selected(state);
    }

    fn finish(&self) -> Outcome<bool> {
        Outcome::Some(self.0)
    }
}
