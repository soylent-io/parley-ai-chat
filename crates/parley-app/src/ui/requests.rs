//! What MCP servers ask for, as cards: on the running tool call, or in a sheet over the
//! window.

use iced::font::Weight;
use iced::widget::{
    Column, button, checkbox, column, container, pick_list, row, text, text_editor, text_input,
};
use iced::{Alignment, Element, Font, Length, Theme, Widget, border};
use parley_core::Redacted;
use parley_core::domain::{Role, SessionId};
use parley_core::settings::Settings;
use parley_core::text::{visible, visible_line};
use parley_mcp::InputId;
use parley_mcp::form::{Field as FormField, FieldKind, FieldValue, Format};

use super::chat::is_long;
use super::confirm::over_window;
use super::map_events::{
    editor_without_shortcuts, keyed, with_keys, without_shortcuts, without_wheel,
};
use super::models::short_picker;
use super::style::{STYLE, body, muted, scrolled, secondary, small, small_button};
use crate::app::Message;
use crate::models::Models;
use crate::requests::sampling::{Field, Part, Sampling, Step, Text};
use crate::requests::{self, Action, Address, Form, Item, Requests, State, Visit, VisitStep};

const WIDTH: f32 = 640.0;
/// Longer texts scroll.
const TEXT_HEIGHT: f32 = 160.0;
const TOKENS_WIDTH: f32 = 80.0;
const ROLES: [Role; 2] = [Role::User, Role::Assistant];
const SECRETS: &str = "Never enter passwords, API keys or payment details here.";

/// What the cards show.
#[derive(Clone, Copy)]
pub struct RequestsView<'a> {
    pub requests: &'a Requests,
    pub settings: &'a Settings,
    pub models: &'a Models,
}

impl<'a> RequestsView<'a> {
    /// For the card of the chat's running call.
    pub fn of_chat(&self, session: SessionId) -> Option<Element<'a, Message>> {
        self.cards(self.requests.of_chat(session))
    }

    /// Covers the window.
    pub fn sheet(&self) -> Option<Element<'a, Message>> {
        let cards = self.cards(self.requests.in_sheet())?;
        let sheet = column![
            text("Server requests").size(STYLE.heading_size),
            // Beside the bar.
            scrolled(container(cards).padding(iced::Padding::ZERO.right(STYLE.padding / 2.0))),
        ];
        Some(over_window(sheet.spacing(STYLE.spacing * 1.5), WIDTH))
    }

    fn cards(&self, items: impl Iterator<Item = &'a Item>) -> Option<Element<'a, Message>> {
        let cards: Vec<_> = items.map(|item| self.card(item)).collect();
        let cards = (!cards.is_empty()).then(|| Column::with_children(cards))?;
        Some(cards.spacing(STYLE.spacing).boxed())
    }

    fn card(&self, item: &'a Item) -> Element<'a, Message> {
        let server = visible_line(&item.server_name);
        let (step, content) = match &item.state {
            State::Sampling(sampling) => match &sampling.step {
                Step::Review => (0, self.review(item.id, &server, sampling)),
                Step::Running { .. } => (1, self.running(item.id, &server, sampling)),
                Step::Replied { text, model, .. } => (2, reply(item.id, &server, text, model)),
            },
            State::Form(form) => (3, form_view(item.id, &server, form)),
            State::Url(visit) => (4, visit_view(item.id, &server, visit)),
            State::Notice(notice) => (
                5,
                column![
                    title(format!("“{server}”")),
                    body(notice.as_str()),
                    buttons([("Dismiss", Some(Action::Dismiss))], item.id),
                ],
            ),
        };
        let card = container(content.spacing(STYLE.spacing))
            .padding(STYLE.spacing * 1.5)
            .width(Length::Fill)
            .style(|theme: &Theme| {
                let palette = theme.palette();
                container::background(palette.background.base.color).border(
                    border::rounded(8)
                        .width(1)
                        .color(palette.primary.base.color),
                )
            });
        // Fields must not keep what belongs to another request.
        keyed((item.id, step), card)
    }

    // Sampling

    fn model_name(&self, sampling: &Sampling) -> String {
        let endpoint = sampling.endpoint.as_ref();
        let endpoint = endpoint.and_then(|id| self.settings.endpoint(id));
        let endpoint = endpoint.map_or("no provider", |endpoint| &endpoint.name);
        let model = match sampling.model.trim() {
            "" => "no model",
            model => model,
        };
        format!("{endpoint} · {model}")
    }

    fn review(
        &self,
        id: InputId,
        server: &str,
        sampling: &'a Sampling,
    ) -> Column<Element<'a, Message>> {
        let picker = short_picker(
            self.models,
            self.settings,
            (sampling.endpoint.as_ref(), &sampling.model),
            None,
            move |endpoint| act(id, Action::Endpoint(endpoint)),
            move |model| act(id, Action::Model(model)),
        );
        let system = sampling.system.as_ref().map(|text| {
            column![small("System prompt"), editor(id, Field::System, text)].spacing(2)
        });
        let messages = sampling.messages.iter().enumerate();
        let messages = messages.map(|(index, message)| {
            let role = pick_list(Some(message.role), ROLES, |role| {
                role_name(*role).to_owned()
            })
            .on_select(move |role| act(id, Action::Role(index, role)))
            .text_size(STYLE.small_text_size)
            .padding([2.0, 6.0]);
            let parts = message.parts.iter().enumerate();
            let parts = parts.map(|(part, content)| match content {
                Part::Text(text) => editor(id, Field::Part(index, part), text),
                Part::Image { thumbnail, .. } => super::chat::thumbnail(thumbnail.as_ref()),
            });
            column![without_wheel(role)]
                .extend(parts)
                .spacing(2)
                .boxed()
        });
        let hidden = sampling.has_hidden_characters().then(|| {
            warning("The text has hidden characters that you cannot see here but the model can.")
        });
        let tokens = text_input("", &sampling.max_tokens)
            .size(STYLE.text_size)
            .width(TOKENS_WIDTH)
            .on_input(move |tokens| act(id, Action::MaxTokens(tokens)));
        let limits = row![
            small("Max tokens"),
            without_shortcuts(tokens),
            muted(format!("up to {}", sampling.token_limit)),
            muted(wishes(sampling)),
        ]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center);
        let error = sampling.error.as_deref();
        let error = error.map(|error| body(visible(error)).style(text::danger).boxed());
        let can_run = sampling.can_run();
        let on = |action| can_run.then_some(action);
        column![
            title(format!(
                "“{server}” wants to use {}",
                visible_line(&self.model_name(sampling))
            )),
            body("It gets the reply of the model, which you pay for."),
            picker,
            system,
        ]
        .extend(messages)
        .extend(hidden)
        .push(limits.boxed())
        .extend(error)
        .push(buttons(
            [
                ("Approve once", on(Action::Approve)),
                ("Always allow for this server", on(Action::AlwaysAllow)),
                ("Deny", Some(Action::Deny)),
            ],
            id,
        ))
    }

    fn running(
        &self,
        id: InputId,
        server: &str,
        sampling: &Sampling,
    ) -> Column<Element<'a, Message>> {
        let model = self.model_name(sampling);
        column![
            title(format!("{} replies to “{server}”…", visible_line(&model))),
            buttons([("Cancel", Some(Action::Cancel))], id),
        ]
    }
}

fn act(id: InputId, action: Action) -> Message {
    Message::Requests(requests::Message::Act(id, action))
}

fn title<'a>(title: String) -> Element<'a, Message> {
    body(title).font(bold(Font::DEFAULT)).boxed()
}

fn bold(font: Font) -> Font {
    Font {
        weight: Weight::Bold,
        ..font
    }
}

fn warning<'a>(warning: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    body(warning).style(text::warning).boxed()
}

/// The first is the main one.
fn buttons<const N: usize>(
    buttons: [(&str, Option<Action>); N],
    id: InputId,
) -> Element<'_, Message> {
    let buttons = buttons.into_iter().enumerate();
    let buttons = buttons.map(|(index, (label, action))| {
        small_button(label)
            .style(if index == 0 {
                button::primary
            } else {
                secondary
            })
            .on_press_maybe(action.map(|action| act(id, action)))
            .boxed()
    });
    row(buttons).spacing(STYLE.spacing).wrap().boxed()
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Assistant => "Assistant",
        Role::User | Role::Tool => "User",
    }
}

/// What the server would like, besides the model.
fn wishes(sampling: &Sampling) -> String {
    let priorities = sampling.priorities;
    let wishes = [
        ("temperature", sampling.temperature),
        ("low cost", priorities.cost),
        ("speed", priorities.speed),
        ("intelligence", priorities.intelligence),
    ];
    let wishes = wishes.into_iter().filter_map(|(name, value)| {
        let value = value?;
        Some(format!("{name} {value:.1}"))
    });
    wishes.collect::<Vec<_>>().join(" · ")
}

fn editor(id: InputId, field: Field, text: &Text) -> Element<'_, Message> {
    let editor = text_editor(&text.content)
        .size(STYLE.text_size)
        .on_action(move |action| act(id, Action::Edit(field, Redacted::new(action))));
    // A field with a limit keeps the wheel from scrolling what is around it.
    let editor = if is_long(&text.content) {
        editor.height(Length::Fit.max(TEXT_HEIGHT))
    } else {
        editor
    };
    editor_without_shortcuts(editor)
}

fn reply<'a>(
    id: InputId,
    server: &str,
    text: &'a Text,
    model: &str,
) -> Column<Element<'a, Message>> {
    column![
        title(format!(
            "Send the reply of {} to “{server}”?",
            visible_line(model)
        )),
        editor(id, Field::Reply, text),
        buttons(
            [
                ("Send", Some(Action::Send)),
                ("Discard", Some(Action::Discard)),
            ],
            id
        ),
    ]
}

// Forms

fn form_view<'a>(id: InputId, server: &str, form: &'a Form) -> Column<Element<'a, Message>> {
    let fields = form.spec.fields.iter().zip(&form.values).enumerate();
    let fields = fields.map(|(index, (field, value))| {
        let name = visible_line(&field.title);
        let name = if field.is_required {
            format!("{name} (required)")
        } else {
            name.into_owned()
        };
        let is_switch = matches!(field.kind, FieldKind::Switch);
        let label = (!is_switch).then(|| small(name.clone()));
        let description = field.description.as_deref();
        let description = description.map(|description| muted(visible(description)));
        let sensitive = field
            .is_sensitive
            .then(|| warning("This looks like a secret. Servers must not ask for one in a form."));
        let error = form.error(index);
        let error = error.map(|error| small(visible(error)).style(text::danger));
        column![
            label,
            description,
            sensitive,
            form_field(id, index, field, value, name),
            error
        ]
        .spacing(2)
        .boxed()
    });
    let message = (!form.message.is_empty()).then(|| body(visible(&form.message)));
    column![title(format!("“{server}” asks for input")), message]
        .extend(fields)
        .push(muted(SECRETS).boxed())
        .push(buttons(
            [
                ("Accept", form.is_valid().then_some(Action::Accept)),
                ("Decline", Some(Action::Decline)),
                ("Cancel", Some(Action::Cancel)),
            ],
            id,
        ))
}

fn form_field<'a>(
    id: InputId,
    index: usize,
    field: &'a FormField,
    value: &'a FieldValue,
    name: String,
) -> Element<'a, Message> {
    let enter = move |value| act(id, Action::Enter(index, Redacted::new(value)));
    match (&field.kind, value) {
        (FieldKind::Text { .. } | FieldKind::Number { .. }, FieldValue::Text(entered)) => {
            let input = text_input(hint(&field.kind), entered)
                .size(STYLE.text_size)
                .on_input(move |text| enter(FieldValue::Text(text)));
            with_keys(input, move |key| {
                let is_escape = key == iced::keyboard::key::Named::Escape;
                is_escape.then(|| act(id, Action::Escape))
            })
        }
        (FieldKind::Switch, FieldValue::Switch(is_on)) => checkbox(*is_on)
            .label(name)
            .text_size(STYLE.text_size)
            .on_toggle(move |is_on| enter(FieldValue::Switch(is_on)))
            .boxed(),
        (FieldKind::One(options), FieldValue::One(chosen)) => {
            let none = (!field.is_required).then(|| (None, "None".to_owned()));
            let options = options.iter().enumerate();
            let options =
                options.map(|(index, o)| (Some(index), visible_line(&o.title).into_owned()));
            let options: Vec<_> = none.into_iter().chain(options).collect();
            let chosen = options.iter().find(|(index, _)| index == chosen).cloned();
            let list = pick_list(chosen, options, |(_, title)| title.clone())
                .placeholder("Choose…")
                .on_select(move |(option, _)| enter(FieldValue::One(option)))
                .text_size(STYLE.text_size);
            without_wheel(list)
        }
        (FieldKind::Many { options, .. }, FieldValue::Many(chosen)) => {
            let options = options.iter().enumerate().map(|(option, o)| {
                checkbox(chosen.contains(&option))
                    .label(visible_line(&o.title))
                    .text_size(STYLE.text_size)
                    .on_toggle(move |_| act(id, Action::Toggle(index, option)))
                    .boxed()
            });
            Column::with_children(options).spacing(2).boxed()
        }
        // The values belong to the fields.
        _ => iced::widget::space().boxed(),
    }
}

fn hint(kind: &FieldKind) -> &'static str {
    match kind {
        FieldKind::Text {
            format: Some(format),
            ..
        } => match format {
            Format::Email => "name@example.com",
            Format::Uri => "https://example.com",
            Format::Date => "2027-01-31",
            Format::DateTime => "2027-01-31T15:30:00Z",
        },
        FieldKind::Number { .. } => "0",
        _ => "",
    }
}

// Web pages

fn visit_view<'a>(id: InputId, server: &str, visit: &'a Visit) -> Column<Element<'a, Message>> {
    let Address {
        url,
        host,
        unicode_host,
        is_encrypted,
    } = &visit.address;
    let message = (!visit.message.is_empty()).then(|| body(visible(&visit.message)));
    let unencrypted = (!is_encrypted).then(|| {
        warning("The connection is not encrypted: others can read and change what you send.")
    });
    let international = unicode_host.as_deref().map(|unicode| {
        warning(format!(
            "The name of this site is also written “{}”. It may imitate another site.",
            visible_line(unicode)
        ))
    });
    let failed = visit
        .has_failed
        .then(|| body("The browser could not be opened.").style(text::danger));
    let (question, answers) = match visit.step {
        VisitStep::Asking => (
            None,
            buttons(
                [
                    ("Open in browser", Some(Action::Open)),
                    ("Decline", Some(Action::Decline)),
                    ("Cancel", Some(Action::Cancel)),
                ],
                id,
            ),
        ),
        VisitStep::Opening => (None, buttons([("Cancel", Some(Action::Cancel))], id)),
        VisitStep::Opened => (
            Some(body("Finished in the browser?")),
            buttons(
                [
                    ("Continue", Some(Action::Continue)),
                    ("Cancel", Some(Action::Cancel)),
                ],
                id,
            ),
        ),
    };
    column![
        title(format!("“{server}” wants to open a web page")),
        message,
        text(host.as_str())
            .size(STYLE.heading_size)
            .font(bold(Font::MONOSPACE))
            .wrapping(text::Wrapping::WordOrGlyph),
        // Not a link: only the button opens it.
        small(url.as_str()).font(Font::MONOSPACE),
        unencrypted,
        international,
        failed,
        question,
        answers,
    ]
}
