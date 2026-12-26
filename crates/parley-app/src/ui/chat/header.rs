//! Above the messages: what the chat is sent to, with which parameters, and
//! its export.

use iced::widget::{button, column, container, row, space};
use iced::{Alignment, Element, Length};
use parley_core::settings::Settings;

use crate::app::Message;
use crate::chat::{Action, Chat, EXPORT_MENU_ID, OpenChat};
use crate::downloads::{SessionFormat, Subject, save_message};
use crate::models::{Models, Place};
use crate::ui::menu::{MENU_HEIGHT, menu};
use crate::ui::style::{STYLE, body, toggle_style};
use crate::ui::{models as ui_models, params};

pub fn view<'a>(
    chat: &Chat,
    open: &OpenChat,
    settings: &Settings,
    models: &'a Models,
) -> Element<'a, Message> {
    let on_pick = |choice| Message::Chat(Action::Pick(choice));
    // None also while the chat loads, so that the height stays the same.
    let target = open.target(settings);
    let picker = ui_models::picker(models, Place::Chat, settings, target, on_pick);
    let toggle = button(body("Parameters"))
        .style(toggle_style(chat.params_open))
        .on_press_maybe(target.map(|_| Message::Chat(Action::ToggleParams)));
    let panel = target
        .filter(|_| chat.params_open)
        .map(|target| params::view(models, target, open.params(), on_pick));
    let id = open.id;
    let export: Element<_> = if open.messages.is_empty() {
        // As high, or the messages would move with the first one.
        space().height(MENU_HEIGHT).into()
    } else {
        menu(
            EXPORT_MENU_ID,
            "Export",
            SessionFormat::ALL,
            move |format| save_message(Subject::Session(id, format)),
        )
    };
    column![
        row![picker, toggle]
            .spacing(STYLE.spacing)
            .align_y(Alignment::Center),
        // Not above, where it would take the place of the model's name.
        row![
            container(ui_models::status(models, target)).width(Length::Fill),
            export
        ]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center),
        panel,
    ]
    .spacing(STYLE.spacing / 2.0)
    .into()
}
