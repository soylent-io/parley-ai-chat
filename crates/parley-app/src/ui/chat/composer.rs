//! Where the user writes: a text field with Send or Stop.

use iced::advanced::text::highlighter::PlainText;
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::widget::text_editor::{Binding, Content, KeyPress, Status, TextEditor};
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
const MAX_LINES: u8 = 8;
const LINE_HEIGHT: f32 = 1.3;
const PADDING: f32 = 8.0;
pub const MAX_HEIGHT: f32 = STYLE.text_size * LINE_HEIGHT * MAX_LINES as f32 + 2.0 * PADDING;
/// About as many characters fit in a line.
const LINE_CHARS: usize = 100;

pub fn view<'a>(chat: &Chat, open: &'a OpenChat, settings: &'a Settings) -> Element<'a, Message> {
    let readiness = open.readiness(settings);
    let is_replying = chat.is_replying(open.id);
    let problem = match readiness {
        Readiness::NoEndpoint => Some("No provider set up".to_owned()),
        Readiness::NoModel(endpoint) => Some(format!("{endpoint} has no default model")),
        Readiness::Loading | Readiness::Ready => None,
    };
    let enabled = problem.is_none();
    let escape = is_replying.then_some(Action::Stop);
    let field = field(&open.composer, COMPOSER_ID, Action::Send, escape)
        .placeholder("Write a message")
        .max_height(MAX_HEIGHT);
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

/// A field for a message; `enter` and `escape` are what these keys do.
pub fn field<'a>(
    content: &'a Content,
    id: &'static str,
    enter: Action,
    escape: Option<Action>,
) -> TextEditor<'a, PlainText, Message> {
    iced::widget::text_editor(content)
        .id(id)
        .size(STYLE.text_size)
        .line_height(LINE_HEIGHT)
        .padding(PADDING)
        .key_binding(move |press| binding(press, &enter, escape.as_ref()))
}

/// Roughly, whether the text needs more than [`MAX_HEIGHT`].
pub fn is_long(content: &Content) -> bool {
    let rows = content.lines().map(|line| 1 + line.text.len() / LINE_CHARS);
    let max = usize::from(MAX_LINES);
    // No more lines than needed.
    rows.take(max + 1).sum::<usize>() > max
}

/// What a key does in the field.
fn binding(press: KeyPress, enter: &Action, escape: Option<&Action>) -> Option<Binding<Message>> {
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
            Binding::Custom(Message::Chat(enter.clone()))
        });
    }
    match Shortcut::for_key(Os::current(), key, *physical_key, *modifiers) {
        Some(Shortcut::Escape) if let Some(escape) = escape => {
            Some(Binding::Custom(Message::Chat(escape.clone())))
        }
        Some(Shortcut::Escape) | None => Binding::from_key_press(press),
        // The app's, which gets only what the field leaves.
        Some(_) => None,
    }
}
