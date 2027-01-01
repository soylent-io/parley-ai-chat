//! Choosing an endpoint and one of its models.

use std::fmt;

use iced::Widget;
use iced::widget::{
    Checkbox, ComboBox, PickList, Row, button, checkbox, combo_box, container, pick_list, row,
    space, stack, text, text_input,
};
use iced::{Alignment, Background, Color, Element, Length, Theme, border};
use parley_core::chat::Target;
use parley_core::endpoint::{Endpoint, EndpointId};
use parley_core::settings::Settings;
use parley_providers::find_model;

use super::icons;
use super::map_events::{keyed, without_shortcuts, without_wheel};
use super::style::{STYLE, body, muted, quiet, secondary};
use crate::app::Message;
use crate::models::{self, ModelChoice, Models, Pick, Place};

const MENU_HEIGHT: f32 = 320.0;
/// At most, in the message bar.
pub const ENDPOINT_WIDTH: f32 = 12.0 * STYLE.text_size;
/// Tests find the message bar's endpoint list by it.
pub const ENDPOINT_ID: &str = "endpoint";
const FIELD_PADDING: iced::Padding = iced::Padding::new(5.0);

/// An entry of the endpoint list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EndpointChoice {
    id: EndpointId,
    name: String,
}

impl From<&Endpoint> for EndpointChoice {
    fn from(endpoint: &Endpoint) -> Self {
        Self {
            id: endpoint.id.clone(),
            name: endpoint.name.clone(),
        }
    }
}

impl fmt::Display for EndpointChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

/// Endpoint, model and Refresh, for new chats.
pub fn picker<'a>(
    models: &'a Models,
    settings: &Settings,
    target: Target<'_>,
    on_pick: fn(Pick) -> Message,
) -> Row<Element<'a, Message>> {
    let endpoint = target.endpoint;
    let refresh = (!models.is_fetching(&endpoint.id))
        .then(|| Message::Models(models::Message::Refresh(endpoint.id.clone())));
    row![
        without_wheel(endpoint_list(settings, endpoint, on_pick)),
        fresh(
            models,
            Place::NewChats,
            model_field(models, Place::NewChats, target, on_pick)
        ),
        button(body("Refresh"))
            .style(secondary)
            .on_press_maybe(refresh),
    ]
    .spacing(STYLE.spacing)
    .align_y(Alignment::Center)
}

/// Endpoint and model for the message bar; space without a target.
pub fn compact_picker<'a>(
    models: &'a Models,
    settings: &Settings,
    target: Option<Target<'_>>,
    on_pick: fn(Pick) -> Message,
) -> Element<'a, Message> {
    let Some(target) = target else {
        return space::horizontal().boxed();
    };
    let endpoints = endpoint_list(settings, target.endpoint, on_pick)
        .width(Length::Fit.max(ENDPOINT_WIDTH))
        .handle(pick_list::Handle::Static(pick_list::Icon {
            font: icons::FONT,
            code_point: icons::EXPAND,
            size: Some(STYLE.text_size.into()),
            line_height: None,
            shaping: text::Shaping::Basic,
        }))
        .style(|theme: &Theme, status| {
            let text = theme.seed().text;
            let is_active = matches!(status, pick_list::Status::Active);
            pick_list::Style {
                text_color: text,
                placeholder_color: text,
                handle_color: quiet(theme, button::Status::Active).text_color,
                background: field_background(theme, is_active),
                border: border::rounded(6),
            }
        });
    let model = model_field(models, Place::Chat, target, on_pick)
        .padding(FIELD_PADDING.right(2.0 * STYLE.text_size))
        .input_style(|theme: &Theme, status| text_input::Style {
            background: field_background(theme, matches!(status, text_input::Status::Active)),
            border: border::rounded(6),
            ..text_input::default(theme, status)
        });
    // iced's combo box has no icon.
    let icon = text(icons::EXPAND)
        .font(icons::FONT)
        .size(STYLE.text_size)
        .style(|theme: &Theme| text::Style {
            color: Some(quiet(theme, button::Status::Active).text_color),
            ..text::default(theme)
        });
    let icon = container(icon)
        .align_right(Length::Fill)
        .center_y(Length::Fill)
        .padding(iced::Padding::ZERO.right(FIELD_PADDING.right));
    let model = stack![fresh(models, Place::Chat, model), icon];
    let endpoints = container(without_wheel(endpoints)).id(ENDPOINT_ID);
    row![endpoints, model]
        .spacing(STYLE.spacing / 2.0)
        .align_y(Alignment::Center)
        .boxed()
}

fn fresh<'a>(
    models: &Models,
    place: Place,
    field: ComboBox<'a, ModelChoice, Message>,
) -> Element<'a, Message> {
    keyed(models.field_key(place), without_shortcuts(field))
}

fn field_background(theme: &Theme, is_active: bool) -> Background {
    let status = if is_active {
        button::Status::Active
    } else {
        button::Status::Hovered
    };
    let background = quiet(theme, status).background;
    background.unwrap_or(Color::TRANSPARENT.into())
}

fn endpoint_list<'a>(
    settings: &Settings,
    endpoint: &Endpoint,
    on_pick: fn(Pick) -> Message,
) -> PickList<'a, EndpointChoice, Vec<EndpointChoice>, EndpointChoice, Message> {
    let choices: Vec<_> = settings
        .endpoints
        .iter()
        .map(EndpointChoice::from)
        .collect();
    pick_list(
        Some(EndpointChoice::from(endpoint)),
        choices,
        EndpointChoice::to_string,
    )
    .on_select(move |choice| on_pick(Pick::Endpoint(choice.id)))
    .text_size(STYLE.text_size)
}

fn model_field<'a>(
    models: &'a Models,
    place: Place,
    target: Target<'_>,
    on_pick: fn(Pick) -> Message,
) -> ComboBox<'a, ModelChoice, Message> {
    let id = &target.endpoint.id;
    let model = || {
        let model = target.model?;
        let listed = find_model(models.list(id), model);
        Some(listed.map_or_else(|| ModelChoice::text(model), ModelChoice::from))
    };
    let choices = models.choices(place);
    // Else the field would keep the text when an operation takes its focus.
    let shown = models.typed(place).map(ModelChoice::text).or_else(model);
    combo_box(choices, "Choose a model…", shown.as_ref(), move |choice| {
        on_pick(Pick::Model(choice.id))
    })
    .on_input(move |text| Message::Models(models::Message::Typed(place, text)))
    .on_open(Message::Models(models::Message::Shown(place, id.clone())))
    .on_close(Message::Models(models::Message::Closed(place)))
    .size(STYLE.text_size)
    .menu_height(Length::Fit.max(MENU_HEIGHT))
    .width(Length::Fill)
}

pub fn free_only_checkbox<'a, M: 'a>(is_on: bool) -> Checkbox<'a, M> {
    checkbox(is_on).label("Free models only")
}

/// Whether the model of a chat with tools cannot use them.
pub fn lacks_tools(models: &Models, target: Target<'_>) -> bool {
    let model = target.model;
    model.is_some_and(|model| !models.capabilities(target.endpoint, model).tools)
}

/// "Free models only", if there are any, and how current the list is.
/// `has_tools`: the chat has some, and a model without support is marked.
pub fn status<'a>(
    models: &Models,
    target: Option<Target<'_>>,
    has_tools: bool,
) -> Element<'a, Message> {
    let has_free = target.is_some_and(|target| models.has_free(&target.endpoint.id));
    let free_only = has_free.then(|| {
        free_only_checkbox(models.free_only)
            .size(STYLE.small_text_size)
            .text_size(STYLE.small_text_size)
            .on_toggle(|on| Message::Models(models::Message::FreeOnly(on)))
    });
    let status = target.map(|target| models.status(target.endpoint, target.model));
    let no_tools = has_tools && target.is_some_and(|target| lacks_tools(models, target));
    let no_tools = no_tools.then(|| muted("No tools"));
    row![free_only, no_tools, muted(status.unwrap_or_default())]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
        .boxed()
}
