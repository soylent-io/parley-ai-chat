//! Above the messages: the chat's menu and the parameters it opens.

use std::fmt;

use iced::Element;
use iced::Widget;
use iced::widget::{column, row, space};
use parley_core::endpoint::EndpointId;
use parley_core::settings::Settings;

use super::centered;
use crate::app::Message;
use crate::chat::{Action, CHAT_MENU_ID, Chat, OpenChat, Panel};
use crate::downloads::{SessionFormat, Subject, save_message};
use crate::models::{self, Models};
use crate::ui::icons;
use crate::ui::map_events::keyed;
use crate::ui::menu::menu;
use crate::ui::params;
use crate::ui::style::STYLE;

#[derive(Debug, Clone)]
enum Entry {
    /// Whether it runs already.
    Refresh(EndpointId, bool),
    /// Whether they are shown.
    Parameters(bool),
    Export(SessionFormat),
}

impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refresh(_, false) => f.write_str("Refresh models"),
            Self::Refresh(_, true) => f.write_str("Refreshing models…"),
            Self::Parameters(false) => f.write_str("Parameters"),
            Self::Parameters(true) => f.write_str("Hide parameters"),
            Self::Export(format) => f.write_str(&format.export_label()),
        }
    }
}

pub fn view<'a>(
    chat: &Chat,
    open: &OpenChat,
    settings: &Settings,
    models: &'a Models,
) -> Element<'a, Message> {
    let target = open.target(settings);
    let mut entries = vec![];
    if let Some(target) = target {
        let id = &target.endpoint.id;
        entries.push(Entry::Refresh(id.clone(), models.is_fetching(id)));
        entries.push(Entry::Parameters(chat.panel == Some(Panel::Params)));
    }
    if !open.messages.is_empty() {
        entries.extend(SessionFormat::ALL.map(Entry::Export));
    }
    let id = open.id;
    let menu = (!entries.is_empty()).then(|| {
        let menu = menu(
            CHAT_MENU_ID,
            icons::MENU,
            "Chat menu",
            entries,
            move |entry| match entry {
                Entry::Refresh(id, _) => Message::Models(models::Message::Refresh(id)),
                Entry::Parameters(_) => Message::Chat(Action::TogglePanel(Panel::Params)),
                Entry::Export(format) => save_message(Subject::Session(id, format)),
            },
        );
        // Another chat's is not open.
        keyed(id, menu)
    });
    let panel = target
        .filter(|_| chat.panel == Some(Panel::Params))
        .map(|target| {
            let on_pick = |choice| Message::Chat(Action::Pick(choice));
            centered(params::view(models, target, open.params(), on_pick))
        });
    column![
        // As high without the menu, or the messages would move.
        row![space::horizontal().height(icons::BUTTON), menu].padding([4.0, STYLE.spacing]),
        panel
    ]
    .boxed()
}
