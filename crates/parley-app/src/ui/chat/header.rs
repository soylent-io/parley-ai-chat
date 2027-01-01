//! Above the messages: the chat's menu and the panels it opens.

use std::fmt;

use iced::Element;
use iced::Widget;
use iced::widget::{column, row, space};
use parley_core::endpoint::EndpointId;

use super::{centered, tools};
use crate::app::Message;
use crate::chat::{Action, CHAT_MENU_ID, OpenChat, Panel};
use crate::downloads::{SessionFormat, Subject, save_message};
use crate::models;
use crate::ui::MainView;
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
    Tools(bool),
    Export(SessionFormat),
}

impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refresh(_, false) => f.write_str("Refresh models"),
            Self::Refresh(_, true) => f.write_str("Refreshing models…"),
            Self::Parameters(false) => f.write_str("Parameters"),
            Self::Parameters(true) => f.write_str("Hide parameters"),
            Self::Tools(false) => f.write_str("Tools"),
            Self::Tools(true) => f.write_str("Hide tools"),
            Self::Export(format) => f.write_str(&format.export_label()),
        }
    }
}

pub fn view<'a>(view: &MainView<'a>, open: &'a OpenChat) -> Element<'a, Message> {
    let (chat, settings, models) = (view.chat, view.settings, view.models);
    let target = open.target(settings);
    let mut entries = vec![];
    if let Some(target) = target {
        let id = &target.endpoint.id;
        entries.push(Entry::Refresh(id.clone(), models.is_fetching(id)));
        entries.push(Entry::Parameters(chat.panel == Some(Panel::Params)));
    }
    let has_servers = !settings.mcp_servers.is_empty();
    if has_servers {
        entries.push(Entry::Tools(chat.panel == Some(Panel::Tools)));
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
                Entry::Tools(_) => Message::Chat(Action::TogglePanel(Panel::Tools)),
                Entry::Export(format) => save_message(Subject::Session(id, format)),
            },
        );
        // Another chat's is not open.
        keyed(id, menu)
    });
    let panel = match chat.panel {
        Some(Panel::Params) => target.map(|target| {
            let on_pick = |choice| Message::Chat(Action::Pick(choice));
            params::view(models, target, open.params(), on_pick)
        }),
        Some(Panel::Tools) if has_servers => tools::view(view, open),
        _ => None,
    };
    let panel = panel.map(centered);
    column![
        // As high without the menu, or the messages would move.
        row![space::horizontal().height(icons::BUTTON), menu].padding([4.0, STYLE.spacing]),
        panel
    ]
    .boxed()
}
