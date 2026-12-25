//! Where the user writes: a text field with Send or Stop.

use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::widget::text_editor::{Binding, KeyPress, Status};
use iced::widget::{button, column, row, text};
use iced::{Alignment, Element};
use parley_core::os::Os;
use parley_core::settings::Settings;

use crate::app::Message;
use crate::chat::{Action, COMPOSER_ID, Chat, OpenChat, Readiness};
use crate::shortcut::Shortcut;
use crate::ui::map_events::without_shortcuts;
use crate::ui::style::STYLE;

/// Longer texts scroll.
const MAX_LINES: f32 = 8.0;
const LINE_HEIGHT: f32 = 1.3;
const PADDING: f32 = 8.0;

pub fn view<'a>(chat: &Chat, open: &'a OpenChat, settings: &'a Settings) -> Element<'a, Message> {
    let readiness = open.readiness(settings);
    let is_replying = chat.is_replying(open.id);
    let problem = match readiness {
        Readiness::NoEndpoint => Some("No provider set up".to_owned()),
        Readiness::NoModel(endpoint) => Some(format!("{endpoint} has no default model")),
        Readiness::Loading | Readiness::Ready => None,
    };
    let enabled = problem.is_none();
    let field = iced::widget::text_editor(&open.composer)
        .id(COMPOSER_ID)
        .placeholder("Write a message")
        .size(STYLE.text_size)
        .line_height(LINE_HEIGHT)
        .padding(PADDING)
        .max_height(STYLE.text_size * LINE_HEIGHT * MAX_LINES + 2.0 * PADDING)
        .key_binding(move |press| binding(press, is_replying));
    let field = if enabled {
        field.on_action(|action| Message::Chat(Action::Edit(action)))
    } else {
        field
    };
    let press = if is_replying {
        let stop = button(text("Stop").size(STYLE.text_size));
        stop.style(button::secondary)
            .on_press(Message::Chat(Action::Stop))
    } else {
        let can_send = open.has_text() && readiness == Readiness::Ready;
        button(text("Send").size(STYLE.text_size))
            .on_press_maybe(can_send.then_some(Message::Chat(Action::Send)))
    };
    let press = press.padding([PADDING, 2.0 * PADDING]);
    let prompt = problem.map(|problem| {
        row![
            text(problem).size(STYLE.text_size),
            button(text("Open Settings").size(STYLE.text_size)).on_press(Message::OpenSettings),
        ]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
    });
    column![
        prompt,
        row![without_shortcuts(field), press]
            .spacing(STYLE.spacing)
            .align_y(Alignment::End),
    ]
    .spacing(STYLE.spacing)
    .into()
}

/// What a key does in the field.
fn binding(press: KeyPress, is_replying: bool) -> Option<Binding<Message>> {
    if !matches!(press.status, Status::Focused { .. }) {
        return None;
    }
    let KeyPress {
        key,
        physical_key,
        modifiers,
        ..
    } = &press;
    if *key == Key::Named(Named::Enter) {
        return Some(if modifiers.shift() {
            Binding::Enter
        } else {
            Binding::Custom(Message::Chat(Action::Send))
        });
    }
    match Shortcut::for_key(Os::current(), key, *physical_key, *modifiers) {
        Some(Shortcut::Escape) if is_replying => Some(Binding::Custom(Message::Chat(Action::Stop))),
        Some(Shortcut::Escape) | None => Binding::from_key_press(press),
        // The app's, which gets only what the field leaves.
        Some(_) => None,
    }
}
