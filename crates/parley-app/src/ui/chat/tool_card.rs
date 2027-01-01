//! Tool calls of a reply, as cards below its text.

use std::borrow::Cow;
use std::time::Duration;

use iced::widget::{Column, button, column, container, row, space, text};
use iced::{Alignment, Element, Font, Length, Theme, Widget, border};
use parley_core::chat::Decision;
use parley_core::domain::{AttachmentId, MessageId, ResultContent, ToolOutcome};

use super::attachments;
use crate::app::Message;
use crate::chat::{Action, Card, CardPart, CardState, MessageView, OpenChat};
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
        state,
    } = card;
    // Nobody allows what they did not see.
    let is_asking = state == CardState::Asking;
    let is_open = is_asking || view.is_card_open(call, CardPart::Details);
    let name = visible(&name).replace('\n', "\\n").replace('\t', "\\t");
    let title = if is_asking {
        // In full.
        body(name.clone()).boxed()
    } else {
        let arrow = if is_open { "▾" } else { "▸" };
        let title = body(format!("{arrow} {name}"))
            .wrapping(text::Wrapping::None)
            .ellipsis(text::Ellipsis::End);
        button(title)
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
        let arguments = view.arguments(call);
        let arguments = arguments.map(|text| {
            let part = CardPart::AllArguments;
            let end = if is_asking { text.len() } else { PREVIEW };
            section(view, call, part, text.into(), end)
        });
        let result = match state {
            CardState::Ended(_, content) => Some(result(open, view, call, content)),
            _ => None,
        };
        column![arguments, result].spacing(STYLE.spacing)
    });
    let buttons = is_asking.then(|| approval(id, call, &name));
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

/// Long arguments may have moved the title out of view, so the name is repeated.
fn approval<'a>(message: MessageId, call: &str, name: &str) -> Element<'a, Message> {
    let decide = |decision| Message::Chat(Action::DecideCall(message, call.to_owned(), decision));
    let buttons = row![
        small_button("Allow once").on_press(decide(Decision::AllowOnce)),
        small_button("Always allow for this tool")
            .style(secondary)
            .on_press(decide(Decision::AlwaysAllow)),
        small_button("Deny")
            .style(secondary)
            .on_press(decide(Decision::Deny)),
    ]
    .spacing(STYLE.spacing)
    .wrap();
    column![body(format!("Run “{name}”?")), buttons]
        .spacing(STYLE.spacing)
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
        CardState::Unknown => "Outcome unknown",
    }
    .into()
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
    let has_text = !text.is_empty() || files.is_empty();
    let text = has_text.then(|| section(view, call, CardPart::AllResult, text, PREVIEW));
    column![text, attachments::sent(open, &files)]
        .spacing(STYLE.spacing)
        .boxed()
}

/// A text with its title, a copy button and, if it is long, one for the rest,
/// which `part` stands for. `preview`: how much is always shown.
fn section<'a>(
    view: &'a MessageView,
    call: &'a str,
    part: CardPart,
    content: Cow<'a, str>,
    preview: usize,
) -> Column<Element<'a, Message>> {
    let (title, hint) = match part {
        CardPart::AllResult => ("Result", "Copy result"),
        CardPart::AllArguments | CardPart::Details => ("Arguments", "Copy arguments"),
    };
    let shows_all = view.is_card_open(call, part);
    let end = content.floor_char_boundary(preview);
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
        small_button(label)
            .style(secondary)
            .on_press(toggle(view.message.id, call, part))
    });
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
    let mut before = ' ';
    for c in text.chars() {
        if is_hidden(c) && !(c == EMOJI_STYLE && is_symbol(before)) {
            shown.extend(c.escape_unicode());
        } else {
            shown.push(c);
        }
        before = c;
    }
    shown.into()
}

/// Shows the symbol before it in color, as most emoji in texts need.
const EMOJI_STYLE: char = '\u{fe0f}';

fn is_symbol(c: char) -> bool {
    matches!(c, '\u{2190}'..='\u{27ff}' | '\u{2900}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}')
        && !is_hidden(c)
}

fn is_hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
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
            ("x\u{fe01}\u{2800}", "x\\u{fe01}\\u{2800}"),
            (
                "⚠\u{fe0f}\u{fe0f} x\u{fe0f}",
                "⚠\u{fe0f}\\u{fe0f} x\\u{fe0f}",
            ),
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
            (CardState::Unknown, "Outcome unknown"),
        ] {
            assert_eq!(state_label(&state), expected);
        }
    }
}
