//! Tool calls of a reply, as cards below its text.

use std::borrow::Cow;
use std::time::Duration;

use iced::widget::{Column, button, column, container, row, space, text};
use iced::{Alignment, Element, Font, Length, Theme, Widget, border};
use parley_core::attachment::{Data, Item};
use parley_core::chat::Decision;
use parley_core::domain::{AttachmentId, MessageId, ResourceRef, ResultContent, ToolOutcome};
use parley_core::settings::Settings;
use parley_core::text::{visible, visible_line};

use super::attachments;
use crate::app::Message;
use crate::chat::{Action, Card, CardPart, CardState, MessageView, OpenChat, Source, source_text};
use crate::ui::format;
use crate::ui::icons::{self, icon_button_with};
use crate::ui::selectable;
use crate::ui::style::{STYLE, body, muted, secondary, small, small_button};

/// In bytes. More is shown on demand.
const PREVIEW: usize = 4 * 1024;

pub fn view<'a>(
    open: &'a OpenChat,
    view: &'a MessageView,
    card: Card<'a>,
    settings: &Settings,
) -> Element<'a, Message> {
    let id = view.message.id;
    let Card {
        id: call,
        name,
        state,
        resources,
    } = card;
    // Nobody allows what they did not see.
    let is_asking = state == CardState::Asking;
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
            CardState::Ended(_, content) => Some(result(open, view, call, content, settings)),
            _ => None,
        };
        column![arguments, result].spacing(STYLE.spacing)
    });
    let content = match state {
        CardState::Ended(_, content) => content,
        _ => &[],
    };
    let resources = resources.iter();
    let resources = resources.map(|of| resource(open, of, content, settings));
    // Also while the details are hidden: they are easy to miss otherwise.
    let resources = (resources.len() > 0)
        .then(|| Column::with_children(resources).spacing(STYLE.spacing / 2.0));
    let buttons = is_asking.then(|| approval(id, call, &name));
    container(column![header, resources, details, buttons].spacing(STYLE.spacing))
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
        muted(visible_line(&source_text(&resource.source(), settings)).into_owned()),
    ];
    row![
        container(names).width(Length::Fill),
        small_button("Attach")
            .style(secondary)
            .on_press_with(move || {
                Message::Chat(Action::Attach(source(open, resource, embedded)))
            }),
        small_button("Open")
            .style(secondary)
            .on_press_with(move || Message::Chat(opened(resource, embedded))),
    ]
    .spacing(STYLE.spacing)
    .align_y(Alignment::Center)
    .boxed()
}

/// From the result if it has the contents, else from the server.
fn source(open: &OpenChat, of: &ResourceRef, embedded: Option<&ResultContent>) -> Source {
    match embedded {
        Some(ResultContent::Text { text }) => Source::Item(Box::new(Item {
            file_name: parley_mcp::file_name(&of.uri, &of.name),
            media_type: of.mime_type.clone(),
            data: Data::Text(embedded_text(of, text).to_owned()),
            source: Some(of.source()),
        })),
        Some(ResultContent::Attachment { id }) if let Some(file) = open.files.get(id) => {
            let mut file = file.attachment.clone();
            file.file_name = parley_mcp::file_name(&of.uri, &of.name);
            Source::Stored(Box::new(file), of.source())
        }
        _ => Source::Resource {
            server: of.server_id.clone(),
            uri: of.uri.clone(),
            name: of.name.clone(),
        },
    }
}

fn opened(of: &ResourceRef, embedded: Option<&ResultContent>) -> Action {
    if is_web_link(&of.uri) {
        return Action::OpenLink(of.uri.clone());
    }
    match embedded {
        Some(ResultContent::Text { text }) => {
            Action::ShowText(of.name.clone(), embedded_text(of, text).to_owned())
        }
        Some(ResultContent::Attachment { id }) => Action::OpenPreview(*id),
        None => Action::OpenResource(Box::new(of.clone())),
    }
}

fn embedded_text<'a>(of: &ResourceRef, text: &'a str) -> &'a str {
    text.strip_prefix(&ResourceRef::heading(&of.uri))
        .unwrap_or(text)
}

fn is_web_link(uri: &str) -> bool {
    uri.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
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
    use super::*;

    /// Only web pages leave Parley.
    #[test]
    fn what_open_does() {
        let of = |uri: &str| ResourceRef {
            server_id: "s".into(),
            uri: uri.into(),
            name: "n".into(),
            mime_type: None,
            embedded: None,
        };
        let id = AttachmentId::generate();
        let text = ResultContent::Text {
            text: "Resource file:///a:\nin".into(),
        };
        let image = ResultContent::Attachment { id };
        for (uri, embedded, expected) in [
            ("https://a.b/", Some(&text), "OpenLink(\"https://a.b/\")"),
            ("HTTP://a.b/", None, "OpenLink(\"HTTP://a.b/\")"),
            ("file:///a", Some(&text), "ShowText(\"n\", \"in\")"),
            ("file:///a", None, "OpenResource("),
            ("mailto:a@b.c", None, "OpenResource("),
            ("javascript:x", None, "OpenResource("),
            ("file:///a", Some(&image), "OpenPreview("),
        ] {
            let action = format!("{:?}", opened(&of(uri), embedded));
            assert!(action.starts_with(expected), "{uri}: {action}");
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
