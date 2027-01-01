//! Covers the chat to choose resources and prompts of MCP servers.

use iced::widget::{Column, button, column, container, opaque, row, space, text, text_input};
use iced::{Alignment, Element, Length, Theme, Widget};
use parley_core::domain::Role;
use parley_core::settings::Settings;
use parley_core::text::{visible, visible_line};
use parley_mcp::{ChatServer, Resource, Resources, ServerStatus, Template};

use super::attachments;
use crate::app::Message;
use crate::chat::{
    Action, Chat, Context, Form, OpenChat, PromptForm, Review, Reviewed, SHEET_ID, Sheet,
    SheetAction,
};
use crate::ui::format;
use crate::ui::map_events::{keyed, without_shortcuts};
use crate::ui::style::{
    STYLE, body, muted, quiet, scrolled, secondary, small, small_button, toggle_style, weak_box,
};

/// Longer lists are hard to read, and slow to draw.
const MAX_ROWS: usize = 200;
const MAX_WIDTH: f32 = 720.0;
/// The rest is in the server's own documentation.
const MAX_DESCRIPTION: usize = 300;

fn send(action: SheetAction) -> Message {
    Message::Chat(Action::Sheet(action))
}

pub fn view<'a>(
    chat: &Chat,
    open: &'a OpenChat,
    sheet: &'a Sheet,
    settings: &'a Settings,
) -> Element<'a, Message> {
    let (title, content, buttons) = match sheet {
        Sheet::Context(chosen) => {
            let servers = chat.servers(open);
            let (content, buttons) = match &chosen.template {
                Some((template, form)) => template_form(template, form),
                None => (lists(chosen, servers), None),
            };
            ("Add context".into(), content, buttons)
        }
        Sheet::Prompt(prompt) => {
            let title = prompt.prompt.title.as_ref().unwrap_or(&prompt.prompt.name);
            let (content, button) = prompt_form(prompt);
            (visible_line(title).into_owned(), content, Some(button))
        }
        Sheet::Review(review) => {
            let can_insert = chat.can_insert(open, review, settings);
            let (content, button) = reviewed(review, settings, can_insert);
            (
                visible_line(&review.name).into_owned(),
                content,
                Some(button),
            )
        }
    };
    let close = small_button("Close")
        .style(secondary)
        .on_press(send(SheetAction::Close));
    let header = row![
        container(text(title).size(STYLE.heading_size)).width(Length::Fill),
        close
    ]
    .spacing(STYLE.spacing)
    .align_y(Alignment::Center);
    let content = column![header, content, buttons]
        .spacing(STYLE.spacing * 1.5)
        .width(Length::Fill.max(MAX_WIDTH))
        .height(Length::Fill);
    // Each has its own widgets.
    let part = match sheet {
        Sheet::Context(chosen) => u8::from(chosen.template.is_some()),
        Sheet::Prompt(_) => 2,
        Sheet::Review(_) => 3,
    };
    let view = container(content)
        .center_x(Length::Fill)
        .height(Length::Fill)
        .padding(STYLE.padding)
        .style(|theme: &Theme| container::background(theme.seed().background));
    opaque(keyed(part, view)).boxed()
}

fn lists(context: &Context, servers: Vec<ChatServer>) -> Element<'_, Message> {
    let servers = servers.into_iter().filter(|server| server.has_resources);
    let servers = servers.map(|server| {
        let is_chosen = context.server.as_ref() == Some(&server.id);
        let name = visible_line(&server.name).into_owned();
        let label = match server.status {
            ServerStatus::Running => name,
            ServerStatus::Starting => format!("{name} (starting…)"),
            ServerStatus::Stopped => format!("{name} (stopped)"),
            ServerStatus::Failed(_) => format!("{name} (failed)"),
        };
        small_button(label)
            .style(toggle_style(is_chosen))
            .on_press(send(SheetAction::ChooseServer(server.id)))
            .boxed()
    });
    let servers = iced::widget::Row::with_children(servers)
        .spacing(STYLE.spacing)
        .wrap();
    let list = match (&context.server, &context.listed) {
        (None, _) => muted("Choose a server. One that is stopped is started.").boxed(),
        (Some(_), None) => muted("Loading…").boxed(),
        (Some(_), Some(Err(error))) => body(visible(error)).style(text::danger).boxed(),
        (Some(_), Some(Ok(listed))) => listed_view(context, listed),
    };
    column![servers, list]
        .spacing(STYLE.spacing * 1.5)
        .height(Length::Fill)
        .boxed()
}

fn listed_view<'a>(context: &'a Context, listed: &'a Resources) -> Element<'a, Message> {
    let filter = field("Filter", &context.filter)
        .id(SHEET_ID)
        .on_input(|text| send(SheetAction::Filter(text)));
    let mut rows = vec![];
    let mut resources = context.resources(listed);
    rows.extend(resources.by_ref().take(MAX_ROWS).map(resource));
    let more = resources.count();
    rows.extend(
        (more > 0).then(|| muted(format!("{more} more: use the filter to find them.")).boxed()),
    );
    if listed.resources.is_cut {
        let count = listed.resources.items.len();
        rows.push(
            muted(format!(
                "The server has more; these are of the first {count}."
            ))
            .boxed(),
        );
    }
    if rows.is_empty() {
        rows.push(muted("No resources").boxed());
    }
    let mut templates = context.templates(listed).peekable();
    if templates.peek().is_some() {
        rows.push(body("Templates").boxed());
        rows.extend(
            templates
                .by_ref()
                .take(MAX_ROWS)
                .map(|(i, t)| template(i, t)),
        );
    }
    if listed.templates.is_cut {
        let count = listed.templates.items.len();
        rows.push(muted(format!("Showing the first {count} templates.")).boxed());
    }
    let rows = Column::with_children(rows).spacing(STYLE.spacing / 2.0);
    column![
        without_shortcuts(filter),
        scrolled(rows).width(Length::Fill).height(Length::Fill)
    ]
    .spacing(STYLE.spacing)
    .height(Length::Fill)
    .boxed()
}

fn field<'a>(hint: &'a str, value: &'a str) -> text_input::TextInput<'a, Message> {
    text_input(hint, value)
        .size(STYLE.text_size)
        .padding([5.0, 8.0])
}

fn resource(resource: &Resource) -> Element<'_, Message> {
    let title = resource.title.as_ref().unwrap_or(&resource.name);
    let size = resource.size.map(format::size);
    let details = [
        Some(visible_line(&resource.uri).into_owned()),
        resource
            .mime_type
            .as_deref()
            .map(|m| visible_line(m).into_owned()),
        size,
    ];
    let details: Vec<_> = details.into_iter().flatten().collect();
    button(column![
        body(visible_line(title)),
        muted(details.join(" · "))
    ])
    .style(quiet)
    .width(Length::Fill)
    .padding([4.0, 8.0])
    .on_press_with(|| {
        let (uri, name) = (resource.uri.clone(), resource.name.clone());
        send(SheetAction::Attach(uri, name))
    })
    .boxed()
}

fn template(index: usize, template: &Template) -> Element<'_, Message> {
    let title = template.title.as_ref().unwrap_or(&template.name);
    let error = template.variables().err();
    let choose = error
        .is_none()
        .then(|| send(SheetAction::ChooseTemplate(index)));
    button(column![
        body(visible_line(title)),
        muted(visible_line(&template.uri)),
        error.map(|error| small(visible(&error).into_owned()).style(text::danger)),
    ])
    .style(quiet)
    .width(Length::Fill)
    .padding([4.0, 8.0])
    .on_press_maybe(choose)
    .boxed()
}

fn description(text: &str) -> Element<'_, Message> {
    let end = text.floor_char_boundary(MAX_DESCRIPTION);
    let more = if end < text.len() { "…" } else { "" };
    muted(format!("{}{more}", visible(&text[..end]))).boxed()
}

type Parts<'a> = (Element<'a, Message>, Option<Element<'a, Message>>);

fn template_form<'a>(template: &'a Template, form: &'a Form) -> Parts<'a> {
    let title = template.title.as_ref().unwrap_or(&template.name);
    let content = column![
        body(visible_line(title)),
        muted(visible_line(&template.uri)),
        template.description.as_deref().map(description),
        fields(form, true),
    ]
    .spacing(STYLE.spacing);
    let attach = form.is_complete().then(|| send(SheetAction::Submit));
    let buttons = row![
        space::horizontal(),
        small_button("Back")
            .style(secondary)
            .on_press(send(SheetAction::Back)),
        small_button("Attach").on_press_maybe(attach),
    ]
    .spacing(STYLE.spacing);
    (filling(content), Some(buttons.boxed()))
}

fn prompt_form(prompt: &PromptForm) -> (Element<'_, Message>, Element<'_, Message>) {
    let PromptForm {
        prompt: of, form, ..
    } = prompt;
    let is_running = prompt.is_running();
    let content = column![
        of.description.as_deref().map(description),
        fields(form, !is_running),
    ]
    .spacing(STYLE.spacing);
    let can_run = form.is_complete() && !is_running;
    let label = if is_running { "Running…" } else { "Run" };
    let run = small_button(label).on_press_maybe(can_run.then(|| send(SheetAction::Submit)));
    (filling(content), at_end(run))
}

/// The content scrolls; what follows it stays in view.
fn filling<'a>(content: impl Widget<Message> + 'a) -> Element<'a, Message> {
    scrolled(container(content).padding(iced::Padding::ZERO.right(STYLE.padding)))
        .width(Length::Fill)
        .height(Length::Fill)
        .boxed()
}

fn at_end<'a>(button: impl Widget<Message> + 'a) -> Element<'a, Message> {
    container(button).align_right(Length::Fill).boxed()
}

fn fields(form: &Form, is_enabled: bool) -> Element<'_, Message> {
    let fields = form.fields.iter().enumerate().map(|(index, of)| {
        let label = visible_line(&of.label);
        let label = if of.is_required {
            format!("{label} (required)")
        } else {
            label.into_owned()
        };
        let mut input = field("", &of.value);
        if index == 0 {
            input = input.id(SHEET_ID);
        }
        if is_enabled {
            input = input
                .on_input(move |text| send(SheetAction::Input(index, text)))
                .on_submit(send(SheetAction::Submit));
        }
        let suggested = form.suggested.as_ref().filter(|(of, _)| *of == index);
        let suggested = suggested.map(|(_, values)| {
            let values = values.iter().map(|value| {
                small_button(visible_line(value))
                    .style(quiet)
                    .width(Length::Fill)
                    .on_press_with(|| send(SheetAction::Complete(value.clone())))
                    .boxed()
            });
            container(Column::with_children(values))
                .padding(2.0)
                .style(container::bordered_box)
        });
        column![
            small(label),
            without_shortcuts(input),
            suggested,
            of.description.as_deref().map(description),
        ]
        .spacing(2.0)
        .boxed()
    });
    let error = form.error.as_ref();
    let error = error.map(|error| body(visible(error)).style(text::danger));
    column![Column::with_children(fields).spacing(STYLE.spacing), error]
        .spacing(STYLE.spacing)
        .boxed()
}

fn reviewed<'a>(
    review: &'a Review,
    settings: &Settings,
    can_insert: bool,
) -> (Element<'a, Message>, Element<'a, Message>) {
    let (hint, label) = if review.is_for_composer() {
        (
            "The server wrote this text. You can change it before you send it.",
            "Insert",
        )
    } else {
        (
            "The server wrote these messages. They are added to the chat as they are.",
            "Insert messages",
        )
    };
    let errors = review.errors.iter();
    let errors = errors.map(|error| small(visible(error)).style(text::danger).boxed());
    let messages = review.messages.iter().map(|message| one(message, settings));
    let content = column![
        muted(hint),
        Column::with_children(errors),
        Column::with_children(messages).spacing(STYLE.spacing),
    ]
    .spacing(STYLE.spacing);
    let insert = can_insert.then(|| send(SheetAction::Insert));
    let insert = small_button(label).on_press_maybe(insert);
    (filling(content), at_end(insert))
}

fn one<'a>(message: &'a Reviewed, settings: &Settings) -> Element<'a, Message> {
    let role = match message.role {
        Role::Assistant => "Assistant",
        Role::User | Role::Tool => "You",
    };
    let text = (!message.text.is_empty()).then(|| body(visible(&message.text)));
    let files = attachments::unsent(&message.files, settings);
    container(column![muted(role), text, files].spacing(STYLE.spacing / 2.0))
        .padding([8.0, 12.0])
        .width(Length::Fill)
        .style(|theme| weak_box(theme, 8))
        .boxed()
}
