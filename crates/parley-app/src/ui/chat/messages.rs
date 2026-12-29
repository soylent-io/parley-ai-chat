//! The messages of the open session.

use std::fmt;
use std::time::Duration;

use iced::widget::{Column, button, column, container, keyed_column, row};
use iced::{Alignment, Element, Length, Theme, border};
use parley_core::chat::split_error;
use parley_core::domain::{Message as ChatMessage, MessageStatus, Role, Usage};
use parley_core::settings::Settings;

use super::MAX_WIDTH;
use super::attachments;
use super::composer::{self, Keys};
use super::markdown::{self, ReplyStyle};
use crate::app::Message;
use crate::chat::{
    Action, Chat, EDITOR_ID, Editor, MATCH_ID, MessageView, OpenChat, REPLY_MENU_ID,
};
use crate::downloads::{Subject, save_message};
use crate::ui::format;
use crate::ui::map_events::without_shortcuts;
use crate::ui::menu::menu;
use crate::ui::selectable;
use crate::ui::style::{STYLE, muted, small_button};

/// Leaves room beside the user's messages, so the sides differ.
const USER_INDENT: f32 = 60.0;
/// Around each message, for the highlight.
pub const FRAME: f32 = 6.0;

pub fn view<'a>(
    chat: &'a Chat,
    open: &'a OpenChat,
    settings: &Settings,
    theme: &Theme,
) -> Element<'a, Message> {
    let can_retry = chat.can_retry(open, settings);
    let can_edit = !chat.is_replying(open.id);
    let editor = chat.editor(open);
    let last = open.messages.len().saturating_sub(1);
    let messages = open.messages.iter().enumerate();
    let style = ReplyStyle::new(theme);
    // Keyed: widgets with state do not pass it on to another message.
    let messages = keyed_column(messages.map(|(index, view)| {
        let element = match view.message.role {
            Role::Assistant => reply(view, can_retry && index == last, &style),
            Role::User => match editor.filter(|editor| editor.message == view.message.id) {
                Some(editor) => edited(open, editor, chat.can_save(open, editor, settings)),
                None => user(open, view, can_edit),
            },
            Role::Tool => user(open, view, false),
        };
        let is_match = open.is_highlighted(view.message.id);
        (view.message.id, framed(element, is_match))
    }))
    .spacing(STYLE.padding - 2.0 * FRAME)
    .width(Length::Fill)
    .max_width(MAX_WIDTH + 2.0 * FRAME);
    selectable::area(open.id, chat.focused, messages, |text| {
        Message::Chat(Action::Copy(text))
    })
}

/// The frame is always there, so nothing moves when the highlight ends.
fn framed(message: Element<'_, Message>, is_match: bool) -> Element<'_, Message> {
    let mut frame = container(message).padding(FRAME);
    if is_match {
        frame = frame.id(MATCH_ID).style(|theme: &Theme| {
            let accent = theme.extended_palette().primary.base.color;
            container::Style::default().border(border::rounded(8).color(accent).width(2))
        });
    }
    frame.into()
}

fn user<'a>(open: &'a OpenChat, view: &'a MessageView, can_edit: bool) -> Element<'a, Message> {
    let text = view.message.text();
    // There may be only attachments.
    let has_text = !text.trim().is_empty();
    let bubble = has_text.then(|| {
        container(selectable::Text::plain(text, STYLE.text_size))
            .padding([8.0, 12.0])
            .style(|theme: &Theme| {
                let weak = theme.extended_palette().background.weak;
                container::background(weak.color)
                    .color(weak.text)
                    .border(border::rounded(10))
            })
    });
    let files = attachments::sent(open, &view.message.attachments);
    let edit = can_edit.then(|| {
        small_button("Edit")
            .style(button::text)
            .on_press(Message::Chat(Action::EditMessage(view.message.id)))
    });
    container(
        column![
            files,
            bubble,
            row![
                edit,
                has_text.then(|| copy_button(view)),
                small_button(ReplyAction::SaveMarkdown.to_string())
                    .style(button::text)
                    .on_press(save(ReplyAction::SaveMarkdown, &view.message)),
            ]
        ]
        .align_x(Alignment::End)
        .spacing(2.0),
    )
    .align_right(Length::Fill)
    .padding(iced::Padding::ZERO.left(USER_INDENT))
    .into()
}

/// The user's message while it is edited.
fn edited<'a>(open: &'a OpenChat, editor: &'a Editor, can_save: bool) -> Element<'a, Message> {
    let keys = Keys {
        enter: Action::SaveEdit,
        escape: Some(Action::CancelEdit),
        // Only text: attachments cannot be added.
        paste: None,
    };
    let field = composer::field(&editor.text, EDITOR_ID, keys)
        .on_action(|action| Message::Chat(Action::EditorInput(action)));
    // A field with a limit keeps the wheel from scrolling the chat.
    let field = if composer::is_long(&editor.text) {
        field.max_height(composer::MAX_HEIGHT)
    } else {
        field
    };
    let attachments = attachments::edited(open, &editor.attachments);
    let buttons = row![
        small_button("Cancel")
            .style(button::secondary)
            .on_press(Message::Chat(Action::CancelEdit)),
        small_button("Save & send")
            .on_press_maybe(can_save.then_some(Message::Chat(Action::SaveEdit))),
    ]
    .spacing(STYLE.spacing);
    container(
        column![without_shortcuts(field), attachments, buttons]
            .align_x(Alignment::End)
            .spacing(STYLE.spacing),
    )
    .padding(iced::Padding::ZERO.left(USER_INDENT))
    .into()
}

fn reply<'a>(view: &'a MessageView, can_retry: bool, style: &ReplyStyle) -> Element<'a, Message> {
    let text = view.message.text();
    let has_text = !text.trim().is_empty();
    let content = has_text.then(|| {
        if view.content.items().is_empty() {
            // For example only HTML, which iced's Markdown leaves out.
            selectable::Text::plain(text, STYLE.text_size).into()
        } else {
            markdown::view(view, style)
        }
    });
    let retry = can_retry.then(|| {
        let label = if view.has_failed() {
            "Retry"
        } else {
            "Regenerate"
        };
        small_button(label)
            .style(button::secondary)
            .on_press(Message::Chat(Action::Retry))
    });
    let usage = usage_line(view.message.model.as_deref(), view.message.usage).map(muted);
    // While it streams, the store is behind.
    let more = (has_text && !view.is_streaming()).then(|| {
        menu(REPLY_MENU_ID, "⋯", ReplyAction::ALL, |action| {
            save(action, &view.message)
        })
    });
    let footer = row![usage, has_text.then(|| copy_button(view)), retry, more]
        .align_y(Alignment::Center)
        .spacing(STYLE.spacing)
        .wrap();
    column![thinking(view), content, status(view, has_text), footer]
        .spacing(STYLE.spacing)
        .width(Length::Fill)
        .into()
}

/// The collapsed or expanded section above the answer.
fn thinking(view: &MessageView) -> Option<Column<'_, Message>> {
    let thinking = view.message.thinking();
    if thinking.trim().is_empty() {
        return None;
    }
    let label = thinking_label(view.is_streaming(), view.thought_for);
    let arrow = if view.thinking_open { "▾" } else { "▸" };
    let toggle = small_button(format!("{arrow} {label}"))
        .style(button::text)
        .padding([2.0, 0.0])
        .on_press(Message::Chat(Action::ToggleThinking(view.message.id)));
    let content = view.thinking_open.then(|| {
        let thinking = selectable::Text::plain(thinking, STYLE.text_size)
            .color(|theme| theme.extended_palette().secondary.base.color);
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
fn status(view: &MessageView, has_text: bool) -> Option<Element<'_, Message>> {
    let line = match &view.message.status {
        MessageStatus::Failed { error } => {
            let (sentence, details) = split_error(error);
            let details = details.map(|details| {
                selectable::Text::plain(details, STYLE.small_text_size)
                    .color(|theme| theme.extended_palette().secondary.base.color)
            });
            return Some(
                column![
                    selectable::Text::plain(sentence, STYLE.text_size)
                        .color(|theme| theme.palette().danger),
                    details,
                ]
                .spacing(2.0)
                .into(),
            );
        }
        MessageStatus::Stopped => "Stopped",
        MessageStatus::Streaming if view.message.parts.is_empty() => "…",
        MessageStatus::Complete if !has_text => "The model sent no text.",
        MessageStatus::Streaming | MessageStatus::Complete => return None,
    };
    Some(muted(line).into())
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

impl fmt::Display for ReplyAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SaveMarkdown => "Save as Markdown",
            Self::ExportPdf => "Export PDF",
        })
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
    small_button("Copy")
        .style(button::text)
        .on_press_with(|| Message::Chat(Action::Copy(view.message.text().into_owned())))
        .into()
}

/// "model · 1.2k in · 340 out"; `None` if the provider reported nothing.
fn usage_line(model: Option<&str>, usage: Usage) -> Option<String> {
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
