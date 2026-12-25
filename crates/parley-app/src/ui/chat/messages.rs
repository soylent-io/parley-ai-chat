//! The messages of the open session.

use std::time::Duration;

use iced::widget::{Column, button, column, container, keyed_column, row, text};
use iced::{Alignment, Element, Length, Theme, border};
use parley_core::chat::split_error;
use parley_core::domain::{MessageId, MessageStatus, Role, Usage};
use parley_core::settings::Settings;

use super::composer;
use super::markdown::{self, ReplyStyle};
use crate::app::Message;
use crate::chat::{Action, Chat, EDITOR_ID, Editor, MessageView, OpenChat};
use crate::ui::map_events::without_shortcuts;
use crate::ui::style::{STYLE, body, small};

/// Leaves room beside the user's messages, so the sides differ.
const USER_INDENT: f32 = 60.0;

pub fn view<'a>(
    chat: &'a Chat,
    open: &'a OpenChat,
    settings: &Settings,
    theme: &Theme,
) -> iced::widget::keyed::Column<'a, MessageId, Message> {
    let can_retry = chat.can_retry(open, settings);
    let can_edit = !chat.is_replying(open.id);
    let editor = chat.editor(open);
    let last = open.messages.len().saturating_sub(1);
    let messages = open.messages.iter().enumerate();
    let style = ReplyStyle::new(theme);
    // Keyed: widgets with state do not pass it on to another message.
    keyed_column(messages.map(|(index, view)| {
        let element = match view.message.role {
            Role::Assistant => reply(view, can_retry && index == last, &style),
            Role::User => match editor.filter(|editor| editor.message == view.message.id) {
                Some(editor) => edited(editor, chat.can_save(open, editor, settings)),
                None => user(view, can_edit),
            },
            Role::Tool => user(view, false),
        };
        (view.message.id, element)
    }))
    .spacing(STYLE.padding)
    .width(Length::Fill)
}

fn user(view: &MessageView, can_edit: bool) -> Element<'_, Message> {
    let bubble = container(body(view.message.text()))
        .padding([8.0, 12.0])
        .style(|theme: &Theme| {
            let weak = theme.extended_palette().background.weak;
            container::background(weak.color)
                .color(weak.text)
                .border(border::rounded(10))
        });
    let edit = can_edit.then(|| {
        small_button("Edit")
            .style(button::text)
            .on_press(Message::Chat(Action::EditMessage(view.message.id)))
    });
    container(
        column![bubble, row![edit, copy_button(view)]]
            .align_x(Alignment::End)
            .spacing(2.0),
    )
    .align_right(Length::Fill)
    .padding(iced::Padding::ZERO.left(USER_INDENT))
    .into()
}

/// The user's message while it is edited.
fn edited(editor: &Editor, can_save: bool) -> Element<'_, Message> {
    let field = composer::field(
        &editor.text,
        EDITOR_ID,
        Action::SaveEdit,
        Some(Action::CancelEdit),
    )
    .on_action(|action| Message::Chat(Action::EditorInput(action)));
    // A field with a limit keeps the wheel from scrolling the chat.
    let field = if composer::is_long(&editor.text) {
        field.max_height(composer::MAX_HEIGHT)
    } else {
        field
    };
    let attachments = editor.attachments.iter().enumerate().map(|(index, &id)| {
        small_button(format!("Attachment {} ✕", index + 1))
            .style(button::secondary)
            .on_press(Message::Chat(Action::RemoveAttachment(id)))
            .into()
    });
    let attachments =
        (!editor.attachments.is_empty()).then(|| row(attachments).spacing(STYLE.spacing).wrap());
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
            body(text).into()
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
    let footer = row![usage, has_text.then(|| copy_button(view)), retry]
        .align_y(Alignment::Center)
        .spacing(STYLE.spacing);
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
        container(body(thinking).style(text::secondary))
            .padding(iced::Padding::ZERO.left(STYLE.padding))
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
            let details = details.map(muted);
            return Some(
                column![body(sentence).style(text::danger), details,]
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

fn copy_button(view: &MessageView) -> Element<'_, Message> {
    small_button("Copy")
        .style(button::text)
        .on_press_with(|| Message::Chat(Action::Copy(view.message.text().into_owned())))
        .into()
}

fn small_button<'a>(label: impl text::IntoFragment<'a>) -> button::Button<'a, Message> {
    button(text(label).size(STYLE.small_text_size)).padding([2.0, 6.0])
}

fn muted<'a>(line: impl text::IntoFragment<'a>) -> text::Text<'a> {
    small(line).style(text::secondary)
}

/// "model · 1.2k in · 340 out"; `None` if the provider reported nothing.
fn usage_line(model: Option<&str>, usage: Usage) -> Option<String> {
    let tokens = |count: Option<u64>, what| Some(format!("{} {what}", short_count(count?)));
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

fn short_count(count: u64) -> String {
    let (unit, name) = match count {
        // From here on it would be rounded to 1000k.
        999_950.. => (1_000_000, "M"),
        1000.. => (1000, "k"),
        _ => return count.to_string(),
    };
    let tenths = (count * 10 + unit / 2) / unit;
    match tenths % 10 {
        0 => format!("{}{name}", tenths / 10),
        tenth => format!("{}.{tenth}{name}", tenths / 10),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_short() {
        for (count, expected) in [
            (0, "0"),
            (340, "340"),
            (999, "999"),
            (1000, "1k"),
            (1234, "1.2k"),
            (1250, "1.3k"),
            (128_000, "128k"),
            (999_949, "999.9k"),
            (999_950, "1M"),
            (2_340_000, "2.3M"),
        ] {
            assert_eq!(short_count(count), expected);
        }
    }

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
