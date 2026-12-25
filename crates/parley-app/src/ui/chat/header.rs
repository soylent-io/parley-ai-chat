//! Above the messages: what the chat is sent to, and with which parameters.

use iced::widget::{button, column, row};
use iced::{Alignment, Element};
use parley_core::settings::Settings;

use crate::app::Message;
use crate::chat::{Action, Chat, OpenChat};
use crate::models::{Models, Place};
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
    column![
        row![picker, toggle]
            .spacing(STYLE.spacing)
            .align_y(Alignment::Center),
        ui_models::status(models, target),
        panel,
    ]
    .spacing(STYLE.spacing / 2.0)
    .into()
}
