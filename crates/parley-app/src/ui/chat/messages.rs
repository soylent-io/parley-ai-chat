//! The messages of the open session.

use std::fmt;
use std::time::Duration;

use iced::Widget;
use iced::widget::text::IntoFragment;
use iced::widget::{Column, column, container, hover, keyed_column, row, space, text};
use iced::{Alignment, Element, Length, Theme, border};
use parley_core::chat::split_error;
use parley_core::domain::{Message as ChatMessage, MessageStatus, Role, Usage};
use parley_core::settings::Settings;

use super::attachments;
use super::composer::{self, Keys};
use super::markdown::{self, ReplyStyle};
use super::tool_card;
use super::{LINE_HEIGHT, MAX_WIDTH};
use crate::app::Message;
use crate::chat::{
    Action, Chat, EDITOR_ID, Editor, Event, Formulas, MATCH_ID, MessageView, OpenChat,
    REPLY_MENU_ID,
};
use crate::downloads::{Subject, save_message};
use crate::ui::format;
use crate::ui::icons::{self, icon_button, icon_button_with};
use crate::ui::map_events::editor_without_shortcuts;
use crate::ui::menu::menu;
use crate::ui::requests::RequestsView;
use crate::ui::selectable;
use crate::ui::style::{STYLE, disclosure, muted, secondary, small_button, weak_box};

/// Leaves room beside the user's messages, so the sides differ.
const USER_INDENT: f32 = 60.0;
/// Around each message, for the highlight.
pub const FRAME: f32 = 6.0;
/// Shown until servers are running.
const PREPARING: &str = "Starting tool servers…";
/// Around all messages.
pub const PADDING: f32 = STYLE.padding - FRAME;

pub fn view<'a>(
    chat: &'a Chat,
    open: &'a OpenChat,
    theme: &Theme,
    requests: &RequestsView<'a>,
) -> Element<'a, Message> {
    let settings = requests.settings;
    let can_retry = chat.can_retry(open, settings);
    let can_edit = !chat.is_replying(open.id);
    let editor = chat.editor(open);
    let can_continue = chat.can_continue(open, settings);
    let is_reply = |view: &MessageView| view.message.role == Role::Assistant;
    let last_reply = open.messages.iter().rposition(is_reply);
    let tools = chat.tools(open.id);
    let messages = open.messages.iter().enumerate();
    let style = ReplyStyle::new(theme);
    // Keyed: widgets with state do not pass it on to another message.
    let messages = keyed_column(messages.filter_map(move |(index, view)| {
        let element = match view.message.role {
            Role::Assistant => {
                let is_last = last_reply == Some(index);
                let can = Can {
                    retry: can_retry && is_last,
                    go_on: can_continue && is_last,
                };
                let cards = chat.cards(open, index, &tools).into_iter();
                let cards = cards.map(|card| tool_card::view(open, view, card, requests));
                let is_preparing = is_last && chat.is_preparing(open);
                let waiting = if is_preparing { PREPARING } else { "…" };
                let cards = cards.collect();
                reply(view, cards, is_last, can, waiting, &style, &chat.formulas)
            }
            Role::User => match editor.filter(|editor| editor.message == view.message.id) {
                Some(editor) => edited(
                    open,
                    editor,
                    chat.can_save(open, editor, settings),
                    settings,
                ),
                None => user(open, view, can_edit, settings),
            },
            // On the cards.
            Role::Tool => return None,
        };
        let is_match = open.is_highlighted(view.message.id);
        Some((view.message.id, framed(element, is_match)))
    }))
    .spacing(STYLE.padding - 2.0 * FRAME)
    .width(Length::Fill.max(MAX_WIDTH + 2.0 * FRAME));
    selectable::area(
        open.id,
        chat.focused,
        messages,
        |text| Message::Chat(Action::Copy(text)),
        PADDING,
        |by| Message::ChatEvent(Event::SelectedBeyond(by)),
    )
}

fn body<'a>(text: impl IntoFragment<'a>) -> selectable::Text<'a, Message> {
    selectable::Text::plain(text, STYLE.chat_text_size).line_height(LINE_HEIGHT)
}

/// The frame is always there, so nothing moves when the highlight ends.
fn framed(message: Element<'_, Message>, is_match: bool) -> Element<'_, Message> {
    let mut frame = container(message).padding(FRAME);
    if is_match {
        frame = frame.id(MATCH_ID).style(|theme: &Theme| {
            let accent = theme.palette().primary.base.color;
            container::Style::default().border(border::rounded(8).color(accent).width(2))
        });
    }
    frame.boxed()
}

fn user<'a>(
    open: &'a OpenChat,
    view: &'a MessageView,
    can_edit: bool,
    settings: &Settings,
) -> Element<'a, Message> {
    let text = view.message.text();
    // There may be only attachments.
    let has_text = !text.trim().is_empty();
    let bubble = has_text.then(|| {
        container(body(text))
            .padding([10.0, 16.0])
            .style(|theme| weak_box(theme, 18))
    });
    let files = attachments::sent(open, &view.message.attachments, settings);
    let edit = can_edit.then(|| {
        let edit = Message::Chat(Action::EditMessage(view.message.id));
        icon_button(icons::EDIT, "Edit", Some(edit))
    });
    let save = save(ReplyAction::SaveMarkdown, &view.message);
    let actions = row![
        edit,
        has_text.then(|| copy_button(view)),
        icon_button(icons::SAVE, ReplyAction::SaveMarkdown.label(), Some(save)),
    ];
    let message = container(
        column![files, bubble, space().height(icons::BUTTON)]
            .align_x(Alignment::End)
            .spacing(2.0),
    )
    .align_right(Length::Fill)
    .padding(iced::Padding::ZERO.left(USER_INDENT));
    let actions = container(actions)
        .align_right(Length::Fill)
        .align_bottom(Length::Fill);
    hover(message, actions).boxed()
}

/// The user's message while it is edited.
fn edited<'a>(
    open: &'a OpenChat,
    editor: &'a Editor,
    can_save: bool,
    settings: &Settings,
) -> Element<'a, Message> {
    let keys = Keys {
        enter: Action::SaveEdit,
        escape: Some(Action::CancelEditByKey),
        // Only text: attachments cannot be added.
        paste: None,
        has_menu: false,
    };
    let field = composer::field(&editor.text, EDITOR_ID, keys)
        .on_action(|action| Message::Chat(Action::EditorInput(action)));
    // A field with a limit keeps the wheel from scrolling the chat.
    let field = if composer::is_long(&editor.text) {
        field.height(Length::Fit.max(composer::MAX_HEIGHT))
    } else {
        field
    };
    let attachments = attachments::edited(open, &editor.attachments, settings);
    let buttons = row![
        small_button("Cancel")
            .style(secondary)
            .on_press(Message::Chat(Action::CancelEdit)),
        small_button("Save & send")
            .on_press_maybe(can_save.then_some(Message::Chat(Action::SaveEdit))),
    ]
    .spacing(STYLE.spacing);
    container(
        column![editor_without_shortcuts(field), attachments, buttons]
            .align_x(Alignment::End)
            .spacing(STYLE.spacing),
    )
    .padding(iced::Padding::ZERO.left(USER_INDENT))
    .boxed()
}

/// What a reply offers besides its text.
#[derive(Clone, Copy)]
struct Can {
    retry: bool,
    go_on: bool,
}

/// Its actions show while the mouse is over it, those of the last one always.
fn reply<'a>(
    view: &'a MessageView,
    cards: Vec<Element<'a, Message>>,
    is_last: bool,
    can: Can,
    waiting: &'static str,
    style: &ReplyStyle,
    formulas: &'a Formulas,
) -> Element<'a, Message> {
    let text = view.message.text();
    let has_text = !text.trim().is_empty();
    let content = has_text.then(|| {
        if view.content.items().is_empty() && view.open_formula.is_none() {
            // For example only HTML, which iced's Markdown leaves out.
            body(text).boxed()
        } else {
            markdown::view(view, style, formulas)
        }
    });
    let has_cards = !cards.is_empty();
    let cards = has_cards.then(|| Column::with_children(cards).spacing(STYLE.spacing / 2.0));
    let go_on = can.go_on.then(|| {
        let button = small_button("Continue").style(secondary);
        button.on_press(Message::Chat(Action::Continue))
    });
    let retry = can.retry.then(|| {
        let retry = Message::Chat(Action::Retry);
        if view.has_failed() {
            let button = small_button("Retry").style(secondary);
            button.on_press(retry).boxed()
        } else {
            icon_button(icons::REGENERATE, "Regenerate", Some(retry))
        }
    });
    let usage = usage_line(view.message.model.as_deref(), view.message.usage);
    let usage = usage.map(|usage| {
        let usage = muted(usage).wrapping(text::Wrapping::None);
        usage.ellipsis(text::Ellipsis::Middle)
    });
    // While it streams, the store is behind.
    let more = (has_text && !view.is_streaming()).then(|| {
        menu(
            REPLY_MENU_ID,
            icons::MORE,
            "More",
            ReplyAction::ALL,
            |action| save(action, &view.message),
        )
    });
    let actions = row![go_on, has_text.then(|| copy_button(view)), retry, more]
        .height(icons::BUTTON)
        .align_y(Alignment::Center);
    let (shown, on_hover) = if is_last {
        (Some(actions), None)
    } else {
        (None, Some(actions))
    };
    let footer = row![
        // The two buttons that may be there.
        shown.unwrap_or_else(|| row![space().width(2.0 * icons::BUTTON)]),
        container(usage).align_right(Length::Fill),
    ]
    .height(icons::BUTTON)
    .spacing(STYLE.spacing)
    .align_y(Alignment::Center);
    let status = status(view, has_text || has_cards, waiting);
    let message = column![thinking(view), content, cards, status, footer]
        .spacing(STYLE.spacing)
        .width(Length::Fill);
    // Also for the last one, so that it keeps its state when another follows.
    hover(message, container(on_hover).align_bottom(Length::Fill)).boxed()
}

/// The collapsed or expanded section above the answer.
fn thinking(view: &MessageView) -> Option<Column<Element<'_, Message>>> {
    let thinking = view.message.thinking();
    if thinking.trim().is_empty() {
        return None;
    }
    let label = thinking_label(view.is_streaming(), view.thought_for);
    let toggle = disclosure(&label, view.thinking_open)
        .padding([2.0, 0.0])
        .on_press(Message::Chat(Action::ToggleThinking(view.message.id)));
    let content = view.thinking_open.then(|| {
        let thinking = body(thinking).color(|theme| theme.palette().secondary.base.color);
        container(thinking).padding(iced::Padding::ZERO.left(STYLE.padding))
    });
    Some(column![toggle, content].spacing(STYLE.spacing))
}

fn thinking_label(is_streaming: bool, thought_for: Option<Duration>) -> String {
    match thought_for {
        Some(time) => format!("Thought for {:.0} s", time.as_secs_f32().max(1.0)),
        None if is_streaming => "Thinking…".into(),
        // Not stored with the message.
        None => "Thought".into(),
    }
}

/// What there is to say besides the text.
///
/// `waiting`: until something arrives.
fn status<'a>(
    view: &'a MessageView,
    has_content: bool,
    waiting: &'static str,
) -> Option<Element<'a, Message>> {
    let line = match &view.message.status {
        MessageStatus::Failed { error } => {
            let (sentence, details) = split_error(error);
            let details = details.map(|details| {
                selectable::Text::plain(details, STYLE.small_text_size)
                    .color(|theme| theme.palette().secondary.base.color)
            });
            return Some(
                column![body(sentence).color(|theme| theme.seed().danger), details,]
                    .spacing(2.0)
                    .boxed(),
            );
        }
        MessageStatus::Stopped => "Stopped",
        MessageStatus::Streaming if view.message.parts.is_empty() && !has_content => waiting,
        MessageStatus::Complete if !has_content => "The model sent no text.",
        MessageStatus::Streaming | MessageStatus::Complete => return None,
    };
    Some(muted(line).boxed())
}

/// In the menu of a reply; the first also below the own messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplyAction {
    SaveMarkdown,
    ExportPdf,
}

impl ReplyAction {
    const ALL: [Self; 2] = [Self::SaveMarkdown, Self::ExportPdf];
}

impl ReplyAction {
    fn label(self) -> &'static str {
        match self {
            Self::SaveMarkdown => "Save as Markdown",
            Self::ExportPdf => "Export PDF",
        }
    }
}

impl fmt::Display for ReplyAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

fn save(action: ReplyAction, message: &ChatMessage) -> Message {
    let (session, id) = (message.session_id, message.id);
    let subject = match action {
        ReplyAction::SaveMarkdown => Subject::Message(session, id),
        ReplyAction::ExportPdf => Subject::Reply(session, id),
    };
    save_message(subject)
}

fn copy_button(view: &MessageView) -> Element<'_, Message> {
    icon_button_with(icons::COPY, "Copy", || {
        Message::Chat(Action::Copy(view.message.text().into_owned()))
    })
}

/// "model · 1.2k in · 340 out"; `None` if the provider reported nothing.
pub fn usage_line(model: Option<&str>, usage: Usage) -> Option<String> {
    let tokens = |count: Option<u64>, what| Some(format!("{} {what}", format::count(count?)));
    let counts = [
        tokens(usage.input_tokens, "in"),
        tokens(usage.output_tokens, "out"),
    ];
    if counts.iter().all(Option::is_none) {
        return None;
    }
    let model = model.map(str::to_owned);
    let line: Vec<_> = [model].into_iter().chain(counts).flatten().collect();
    Some(line.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_shows_what_is_known() {
        let line = |input_tokens, output_tokens| {
            usage_line(
                Some("m"),
                Usage {
                    input_tokens,
                    output_tokens,
                },
            )
        };
        assert_eq!(
            line(Some(1234), Some(340)).as_deref(),
            Some("m · 1.2k in · 340 out")
        );
        assert_eq!(line(None, Some(340)).as_deref(), Some("m · 340 out"));
        assert_eq!(line(None, None), None);
    }

    #[test]
    fn thinking_labels() {
        for (is_running, thought_for, expected) in [
            (true, None, "Thinking…"),
            (false, Some(Duration::ZERO), "Thought for 1 s"),
            (
                true,
                Some(Duration::from_millis(12_400)),
                "Thought for 12 s",
            ),
            (false, None, "Thought"),
        ] {
            assert_eq!(thinking_label(is_running, thought_for), expected);
        }
    }
}
