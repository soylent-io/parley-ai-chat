//! Tool calls of a reply, as cards below its text.

use std::borrow::Cow;
use std::time::Duration;

use iced::widget::{Column, button, column, container, row, space, text};
use iced::{Alignment, Element, Font, Length, Theme, Widget, border};
use parley_core::chat::Decision;
use parley_core::domain::{
    AttachmentId, MessageId, ResourceRef, ResultContent, ToolInput, ToolOutcome,
};
use parley_core::mcp::ServerId;
use parley_core::settings::Settings;
use parley_core::text::{visible, visible_line};
use parley_mcp::CANCELLED_BY_SERVER;

use super::attachments;
use super::messages::usage_line;
use crate::app::Message;
use crate::chat::{
    Action, Card, CardPart, CardState, MessageView, OpenChat, Source, opened, with_server,
};
use crate::requests::UNSUPPORTED_FORM;
use crate::servers;
use crate::ui::format;
use crate::ui::icons::{self, icon_button_with};
use crate::ui::requests::RequestsView;
use crate::ui::selectable;
use crate::ui::style::{STYLE, body, muted, secondary, small, small_button};

/// In bytes. More is shown on demand.
const PREVIEW: usize = 4 * 1024;
/// So many resources are shown without the details.
const MAX_HIDDEN: usize = 5;

/// `requests`: what the servers ask for, with the call that runs.
pub fn view<'a>(
    open: &'a OpenChat,
    view: &'a MessageView,
    card: Card<'a>,
    requests: &RequestsView<'a>,
) -> Element<'a, Message> {
    let id = view.message.id;
    let Card {
        id: call,
        name,
        state,
        inputs,
        resources,
    } = card;
    // Nobody allows what they did not see.
    let is_asking = state == CardState::Asking;
    let is_running = matches!(state, CardState::Running(_));
    let is_open = is_asking || view.is_card_open(call, CardPart::Details);
    let name = visible_line(&name).into_owned();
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
        CardState::Asking | CardState::SignIn { .. } => label,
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
            CardState::Ended(_, content) => {
                Some(result(open, view, call, content, requests.settings))
            }
            _ => None,
        };
        column![arguments, result].spacing(STYLE.spacing)
    });
    let content = match state {
        CardState::Ended(_, content) => content,
        _ => &[],
    };
    // Also while the details are hidden: they are easy to miss otherwise.
    let count = if is_open { resources.len() } else { MAX_HIDDEN };
    let (first, more) = resources.split_at(count.min(resources.len()));
    let first = first.iter();
    let first = first.map(|of| resource(open, of, content, requests.settings));
    let more = (!more.is_empty()).then(|| muted(format!("{} more in the details", more.len())));
    let resources = (!resources.is_empty()).then(|| {
        let first = Column::with_children(first).spacing(STYLE.spacing / 2.0);
        column![first, more].spacing(STYLE.spacing / 2.0)
    });
    let buttons = match state {
        CardState::Asking => Some(approval(id, call, &name)),
        CardState::SignIn {
            server,
            name,
            is_started,
        } => Some(sign_in_view(id, call, server, name, is_started)),
        _ => None,
    };
    let inputs = inputs.iter().map(|input| muted(input_line(input)).boxed());
    let asked = is_running.then(|| requests.of_chat(open.id)).flatten();
    let content = column![header, resources, details, buttons]
        .extend(inputs)
        .extend(asked);
    container(content.spacing(STYLE.spacing))
        .padding([6.0, 10.0])
        .width(Length::Fill)
        .style(|theme: &Theme| {
            let background = theme.palette().background;
            container::background(background.weakest.color)
                .border(border::rounded(8).width(1).color(background.weak.color))
        })
        .boxed()
}

fn input_line(input: &ToolInput) -> String {
    match input {
        ToolInput::Sampling { model, usage } => {
            let usage = usage_line(Some(model), *usage);
            format!("Sampling · {}", usage.unwrap_or_else(|| model.clone()))
        }
        ToolInput::UnsupportedForm => UNSUPPORTED_FORM.into(),
        ToolInput::CancelledByServer => CANCELLED_BY_SERVER.into(),
    }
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

/// The call waits until the user has signed in to this server.
fn sign_in_view<'a>(
    message: MessageId,
    call: &str,
    server: &ServerId,
    name: &str,
    is_started: bool,
) -> Element<'a, Message> {
    let answer = |sign_in| Message::Chat(Action::AnswerSignIn(message, call.to_owned(), sign_in));
    let name = visible_line(name);
    let (text, button, skip) = if is_started {
        let copy = servers::Message::CopySignInPage(server.clone());
        (
            format!("Signing in to “{name}”. If no browser opens, copy the address."),
            small_button("Copy address").on_press(Message::Servers(copy)),
            "Cancel",
        )
    } else {
        let sign_in = small_button("Sign in").on_press(answer(true));
        (format!("Sign in to “{name}”"), sign_in, "Skip")
    };
    let skip = small_button(skip).style(secondary).on_press(answer(false));
    let buttons = row![button, skip].spacing(STYLE.spacing).wrap();
    column![body(text), buttons].spacing(STYLE.spacing).boxed()
}

fn state_label(state: &CardState<'_>) -> Cow<'static, str> {
    match state {
        CardState::Writing => "Preparing…",
        CardState::Waiting => "Waiting",
        CardState::Asking => "Waiting for approval",
        CardState::SignIn {
            is_started: false, ..
        } => "Sign-in required",
        CardState::SignIn {
            is_started: true, ..
        } => "Waiting for the browser…",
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
    settings: &Settings,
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
    column![text, attachments::sent(open, &files, settings)]
        .spacing(STYLE.spacing)
        .boxed()
}

/// What the result has or refers to, for the user.
fn resource<'a>(
    open: &'a OpenChat,
    resource: &'a ResourceRef,
    content: &'a [ResultContent],
    settings: &Settings,
) -> Element<'a, Message> {
    let embedded = resource.embedded.and_then(|place| content.get(place));
    let names = column![
        body(visible_line(&resource.name)),
        muted(
            visible_line(&with_server(&resource.server_id, &resource.uri, settings)).into_owned()
        ),
    ];
    row![
        container(names).width(Length::Fill),
        small_button("Attach")
            .style(secondary)
            .on_press_with(move || {
                Message::Chat(Action::Attach(Source::of_result(open, resource, embedded)))
            }),
        small_button("Open")
            .style(secondary)
            .on_press_with(move || Message::Chat(opened(resource, embedded))),
    ]
    .spacing(STYLE.spacing)
    .align_y(Alignment::Center)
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

#[cfg(test)]
mod tests {
    use parley_core::domain::Usage;

    use super::*;

    #[test]
    fn inputs_are_told() {
        let sampling = |input_tokens, output_tokens| {
            input_line(&ToolInput::Sampling {
                model: "m".into(),
                usage: Usage {
                    input_tokens,
                    output_tokens,
                },
            })
        };
        let line = "Sampling · m · 1.2k in · 300 out";
        assert_eq!(sampling(Some(1200), Some(300)), line);
        assert_eq!(sampling(None, None), "Sampling · m");
    }

    #[test]
    fn labels() {
        let server = ServerId::from("x");
        let sign_in = |is_started| CardState::SignIn {
            server: &server,
            name: "X",
            is_started,
        };
        for (state, expected) in [
            (CardState::Writing, "Preparing…"),
            (CardState::Waiting, "Waiting"),
            (CardState::Asking, "Waiting for approval"),
            (CardState::Running(Duration::from_millis(900)), "Running…"),
            (
                CardState::Running(Duration::from_millis(12_900)),
                "Running… 12 s",
            ),
            (sign_in(false), "Sign-in required"),
            (sign_in(true), "Waiting for the browser…"),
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
