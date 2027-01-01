//! Where the user writes: a text field, and below it what the message is sent to
//! and Send or Stop.

use iced::Widget;
use iced::advanced::text::parser::PlainText;
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::widget::text_editor::{self, Binding, Content, KeyPress, TextEditor};
use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Border, Color, Element, Length, Theme, border};
use parley_core::os::Os;
use parley_core::settings::Settings;

use crate::app::{Message, WindowKind};
use crate::chat::{Action, COMPOSER_ID, Chat, OpenChat, Readiness, SheetAction};
use crate::models::Models;
use crate::shortcut::Shortcut;
use crate::sidebar::Direction;
use crate::ui::fonts;
use crate::ui::icons::{self, icon_button, main_button};
use crate::ui::map_events::{editor_without_shortcuts, keyed};
use crate::ui::models as ui_models;
use crate::ui::style::{STYLE, muted, quiet, slot, small_button};

use super::attachments;

/// Longer texts scroll.
const MAX_LINES: u8 = 8;
const LINE_HEIGHT: f32 = 1.3;
const PADDING: f32 = 8.0;
pub const MAX_HEIGHT: f32 = STYLE.chat_text_size * LINE_HEIGHT * MAX_LINES as f32 + 2.0 * PADDING;
/// About as many characters fit in a line.
const LINE_CHARS: usize = 80;

pub fn view<'a>(
    chat: &Chat,
    open: &'a OpenChat,
    settings: &'a Settings,
    models: &'a Models,
) -> Element<'a, Message> {
    let readiness = open.readiness(settings);
    let is_replying = chat.is_replying(open.id);
    let target = open.target(settings);
    let problem = match readiness {
        Readiness::NoEndpoint => Some("No provider set up"),
        Readiness::NoModel => Some("Choose a model below"),
        Readiness::Loading | Readiness::Ready => None,
    };
    let enabled = problem.is_none();
    let has_menu = chat.menu(open).is_some();
    let (enter, escape) = if has_menu {
        let pick = Action::Sheet(SheetAction::PickRow(None));
        (pick, Some(Action::Sheet(SheetAction::CloseMenu)))
    } else {
        (Action::Send, is_replying.then_some(Action::Stop))
    };
    let keys = Keys {
        enter,
        escape,
        has_menu,
        // Also of files and images.
        paste: Some(Action::Paste),
    };
    let field = field(&open.composer, COMPOSER_ID, keys)
        .placeholder("Write a message")
        .height(Length::Fit.max(MAX_HEIGHT))
        .style(|theme, status| text_editor::Style {
            background: Color::TRANSPARENT.into(),
            border: Border::default(),
            ..text_editor::default(theme, status)
        });
    let field = if enabled {
        field.on_action(|action| Message::Chat(Action::Edit(action)))
    } else {
        field
    };
    let press = if is_replying {
        main_button(icons::STOP, "Stop", Some(Message::Chat(Action::Stop)))
    } else {
        let can_send = open.is_complete() && readiness == Readiness::Ready;
        let send = can_send.then_some(Message::Chat(Action::Send));
        main_button(icons::SEND, "Send", send)
    };
    let prompt = problem.map(|problem| {
        row![
            text(problem).size(STYLE.text_size),
            (readiness == Readiness::NoEndpoint).then(|| {
                button(text("Open Settings").size(STYLE.text_size))
                    .on_press(Message::ShowWindow(WindowKind::Settings))
            }),
        ]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
    });
    let lacks_tools = !chat.tools(open.id).is_empty()
        && target.is_some_and(|target| ui_models::lacks_tools(models, target));
    let no_tools = target
        .filter(|_| lacks_tools)
        .and_then(|target| target.model)
        .map(|model| {
            muted(format!(
                "{model} does not support tools; tools are off for this chat."
            ))
        });
    let attach = enabled.then_some(Message::Chat(Action::PickFiles));
    let attach = icon_button(icons::ATTACH, "Attach files", attach);
    let add_context = (!settings.mcp_servers.is_empty()).then(|| add_context(chat, open, enabled));
    let on_pick = |choice| Message::Chat(Action::Pick(choice));
    let tools = row![
        attach,
        add_context,
        // Another chat's lists are not open.
        keyed(
            open.id,
            ui_models::compact_picker(models, settings, target, on_pick)
        ),
        press
    ]
    .spacing(STYLE.spacing / 2.0)
    .align_y(Alignment::Center);

    let bar = column![
        slot(
            attachments::chips(&open.chips, settings),
            STYLE.spacing / 2.0
        ),
        slot(Some(editor_without_shortcuts(field)), STYLE.spacing / 2.0),
        tools
    ];
    let bar = container(bar).padding(PADDING).style(|theme: &Theme| {
        let background = theme.palette().background;
        container::background(background.weakest.color)
            .border(border::rounded(20).width(1).color(background.weak.color))
    });
    column![
        slot(prompt, STYLE.spacing),
        slot(no_tools, STYLE.spacing),
        bar,
        container(ui_models::status(models, target, lacks_tools))
            .padding(iced::Padding::from([0.0, 2.0 * PADDING]).top(STYLE.spacing)),
    ]
    .boxed()
}

fn add_context<'a>(chat: &Chat, open: &OpenChat, is_enabled: bool) -> Element<'a, Message> {
    let servers = chat.servers(open);
    let can_add = is_enabled && servers.iter().any(|server| server.has_resources);
    let add = Message::Chat(Action::Sheet(SheetAction::Open));
    small_button("Add context")
        .style(quiet)
        .on_press_maybe(can_add.then_some(add))
        .boxed()
}

/// What keys do in a field; the field itself handles the others.
pub struct Keys {
    pub enter: Action,
    pub escape: Option<Action>,
    pub paste: Option<Action>,
    /// The up and down arrows are for the menu above it.
    pub has_menu: bool,
}

/// A field for a message.
pub fn field<'a>(
    content: &'a Content,
    id: &'static str,
    keys: Keys,
) -> TextEditor<'a, PlainText, Message> {
    iced::widget::text_editor(content)
        .id(id)
        .size(STYLE.chat_text_size)
        .font(fonts::CHAT)
        .line_height(LINE_HEIGHT)
        .padding(PADDING)
        .key_binding(move |press| binding(press, &keys))
}

/// Roughly, whether the text needs more than [`MAX_HEIGHT`].
pub fn is_long(content: &Content) -> bool {
    let rows = content.lines().map(|line| 1 + line.text.len() / LINE_CHARS);
    let max = usize::from(MAX_LINES);
    // No more lines than needed.
    rows.take(max + 1).sum::<usize>() > max
}

/// What a key does in the field.
fn binding(press: KeyPress, keys: &Keys) -> Option<Binding<Message>> {
    if !press.is_focused {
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
            Binding::Custom(Message::Chat(keys.enter.clone()))
        });
    }
    if keys.has_menu && modifiers.is_empty() {
        let direction = match key {
            Key::Named(Named::ArrowUp) => Some(Direction::Previous),
            Key::Named(Named::ArrowDown) => Some(Direction::Next),
            _ => None,
        };
        if let Some(direction) = direction {
            let step = Action::Sheet(SheetAction::StepMenu(direction));
            return Some(Binding::Custom(Message::Chat(step)));
        }
    }
    match Shortcut::for_key(Os::current(), key, *physical_key, *modifiers) {
        Some(Shortcut::Escape) if let Some(escape) = &keys.escape => {
            Some(Binding::Custom(Message::Chat(escape.clone())))
        }
        Some(Shortcut::Escape) | None => match (Binding::from_key_press(press)?, &keys.paste) {
            (Binding::Paste, Some(paste)) => Some(Binding::Custom(Message::Chat(paste.clone()))),
            (binding, _) => Some(binding),
        },
        // The app's, which gets only what the field leaves.
        Some(_) => None,
    }
}
