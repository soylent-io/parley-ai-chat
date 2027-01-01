//! Tool calls of a reply, as cards below its text.

use std::borrow::Cow;
use std::time::Duration;

use iced::widget::{Column, button, column, container, row, space, text};
use iced::{Alignment, Element, Font, Length, Theme, Widget, border};
use parley_core::chat::Decision;
use parley_core::domain::{AttachmentId, MessageId, ResultContent, ToolOutcome};

use super::attachments;
use crate::app::Message;
use crate::chat::{Action, Arguments, Card, CardPart, CardState, MessageView, OpenChat};
use crate::ui::format;
use crate::ui::icons::{self, icon_button_with};
use crate::ui::selectable;
use crate::ui::style::{STYLE, body, muted, secondary, small, small_button};

/// In bytes. More is shown on demand.
const PREVIEW: usize = 4 * 1024;

pub fn view<'a>(open: &'a OpenChat, view: &'a MessageView, card: Card<'a>) -> Element<'a, Message> {
    let id = view.message.id;
    let Card {
        id: call,
        name,
        arguments,
        state,
    } = card;
    // Nobody allows what they did not see.
    let is_asking = state == CardState::Asking;
    let is_open = is_asking || view.is_card_open(call, CardPart::Details);
    let title = |label: String| {
        body(label)
            .wrapping(text::Wrapping::None)
            .ellipsis(text::Ellipsis::End)
    };
    let name = visible(&name);
    let title = if is_asking {
        title(name.into_owned()).boxed()
    } else {
        let arrow = if is_open { "▾" } else { "▸" };
        button(title(format!("{arrow} {name}")))
            .style(button::text)
            .padding(0)
            .on_press(toggle(id, call, CardPart::Details))
            .boxed()
    };
    let label = small(state_label(&state)).wrapping(text::Wrapping::None);
    let label = match state {
        CardState::Asking => label,
        CardState::Ended(ToolOutcome::Error, _) => label.style(text::danger),
        _ => label.style(text::secondary),
    };
    let header = row![container(title).width(Length::Fill), label]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center);
    let details = is_open.then(|| {
        let arguments = arguments.map(|arguments| {
            let text = arguments_text(arguments);
            let part = CardPart::AllArguments;
            section(
                "Arguments",
                text,
                view.is_card_open(call, part),
                move || toggle(id, call, part),
            )
        });
        let result = match state {
            CardState::Ended(_, content) => Some(result(open, view, call, content)),
            _ => None,
        };
        column![arguments, result].spacing(STYLE.spacing)
    });
    let buttons = is_asking.then(|| approval(id, call));
    container(column![header, details, buttons].spacing(STYLE.spacing))
        .padding([6.0, 10.0])
        .width(Length::Fill)
        .style(|theme: &Theme| {
            let background = theme.palette().background;
            container::background(background.weakest.color)
                .border(border::rounded(8).width(1).color(background.weak.color))
        })
        .boxed()
}

fn toggle(message: MessageId, call: &str, part: CardPart) -> Message {
    Message::Chat(Action::ToggleCard(message, call.to_owned(), part))
}

fn approval<'a>(message: MessageId, call: &str) -> Element<'a, Message> {
    let decide = |decision| Message::Chat(Action::DecideCall(message, call.to_owned(), decision));
    row![
        small_button("Allow once").on_press(decide(Decision::AllowOnce)),
        small_button("Always allow for this tool")
            .style(secondary)
            .on_press(decide(Decision::AlwaysAllow)),
        small_button("Deny")
            .style(secondary)
            .on_press(decide(Decision::Deny)),
    ]
    .spacing(STYLE.spacing)
    .wrap()
    .boxed()
}

fn state_label(state: &CardState<'_>) -> Cow<'static, str> {
    match state {
        CardState::Writing => "Preparing…",
        CardState::Waiting => "Waiting",
        CardState::Asking => "Waiting for approval",
        CardState::Running(time) if *time < Duration::from_secs(1) => "Running…",
        CardState::Running(time) => return format!("Running… {} s", time.as_secs()).into(),
        CardState::Ended(outcome, _) => match outcome {
            ToolOutcome::Ok => "Done",
            ToolOutcome::Error => "Error",
            ToolOutcome::Denied => "Denied",
            ToolOutcome::Stopped => "Stopped",
            ToolOutcome::NotRun => "Not run",
            ToolOutcome::LimitReached => "Not run: limit reached",
        },
        CardState::NotRun => "Not run",
    }
    .into()
}

fn arguments_text(arguments: Arguments<'_>) -> Cow<'_, str> {
    match arguments {
        Arguments::Valid(input) => format!("{input:#}").into(),
        Arguments::Invalid(raw) => raw.into(),
    }
}

fn result<'a>(
    open: &'a OpenChat,
    view: &'a MessageView,
    call: &'a str,
    content: &'a [ResultContent],
) -> Element<'a, Message> {
    let texts: Vec<_> = content
        .iter()
        .filter_map(|part| match part {
            ResultContent::Text { text } => Some(text.as_str()),
            ResultContent::Attachment { .. } => None,
        })
        .collect();
    let files: Vec<AttachmentId> = content
        .iter()
        .filter_map(|part| match part {
            ResultContent::Attachment { id } => Some(*id),
            ResultContent::Text { .. } => None,
        })
        .collect();
    let text: Cow<'a, str> = match texts[..] {
        [text] => text.into(),
        _ => texts.join("\n").into(),
    };
    let (id, part) = (view.message.id, CardPart::AllResult);
    let text = (!text.is_empty() || files.is_empty()).then(|| {
        section("Result", text, view.is_card_open(call, part), move || {
            toggle(id, call, part)
        })
    });
    column![text, attachments::sent(open, &files)]
        .spacing(STYLE.spacing)
        .boxed()
}

/// A text with its title, a copy button and, if it is long, one for the rest.
fn section<'a>(
    title: &'static str,
    content: Cow<'a, str>,
    shows_all: bool,
    toggle: impl Fn() -> Message + 'a,
) -> Column<Element<'a, Message>> {
    let end = content.floor_char_boundary(PREVIEW);
    let is_long = end < content.len();
    let shown = if shows_all {
        &content[..]
    } else {
        &content[..end]
    };
    let shown = selectable::Text::plain(visible(shown).into_owned(), STYLE.small_text_size)
        .font(Font::MONOSPACE);
    let more = is_long.then(|| {
        let label = if shows_all {
            "Show less".to_owned()
        } else {
            let rest = (content.len() - end) as u64;
            format!("Show all ({} more)", format::size(rest))
        };
        small_button(label).style(secondary).on_press_with(toggle)
    });
    let hint = match title {
        "Result" => "Copy result",
        _ => "Copy arguments",
    };
    let copy = icon_button_with(icons::COPY, hint, move || {
        Message::Chat(Action::Copy(content.clone().into_owned()))
    });
    let header = row![muted(title), space::horizontal(), copy].align_y(Alignment::Center);
    column![header, shown, more].spacing(2.0)
}

/// Shows characters that hide or reorder others, so that the text is what it
/// looks like.
fn visible(text: &str) -> Cow<'_, str> {
    if !text.contains(is_hidden) {
        return text.into();
    }
    let mut shown = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if is_hidden(c) {
            shown.extend(c.escape_unicode());
        } else {
            shown.push(c);
        }
    }
    shown.into()
}

fn is_hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180b}'..='\u{180e}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_characters_are_shown() {
        for (text, expected) in [
            ("a\n\tß 日本 😀", "a\n\tß 日本 😀"),
            ("a\u{202e}b", "a\\u{202e}b"),
            ("\u{200b}\u{1b}[2m\r", "\\u{200b}\\u{1b}[2m\\u{d}"),
            ("x\u{e0041}", "x\\u{e0041}"),
        ] {
            assert_eq!(visible(text), expected);
        }
    }

    #[test]
    fn labels() {
        for (state, expected) in [
            (CardState::Writing, "Preparing…"),
            (CardState::Waiting, "Waiting"),
            (CardState::Asking, "Waiting for approval"),
            (CardState::Running(Duration::from_millis(900)), "Running…"),
            (
                CardState::Running(Duration::from_millis(12_900)),
                "Running… 12 s",
            ),
            (CardState::Ended(ToolOutcome::Ok, &[]), "Done"),
            (CardState::Ended(ToolOutcome::Error, &[]), "Error"),
            (CardState::Ended(ToolOutcome::Denied, &[]), "Denied"),
            (CardState::Ended(ToolOutcome::Stopped, &[]), "Stopped"),
            (CardState::Ended(ToolOutcome::NotRun, &[]), "Not run"),
            (
                CardState::Ended(ToolOutcome::LimitReached, &[]),
                "Not run: limit reached",
            ),
            (CardState::NotRun, "Not run"),
        ] {
            assert_eq!(state_label(&state), expected);
        }
    }
}
