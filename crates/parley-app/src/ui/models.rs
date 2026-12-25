//! Choosing an endpoint and one of its models.

use std::fmt;

use iced::widget::{Checkbox, Row, button, checkbox, combo_box, pick_list, row, text_input};
use iced::{Alignment, Element, Length};
use parley_core::chat::Target;
use parley_core::endpoint::{Endpoint, EndpointId};
use parley_core::settings::Settings;
use parley_providers::find_model;

use super::map_events::without_shortcuts;
use super::style::{STYLE, body, small};
use crate::app::Message;
use crate::models::{self, ModelChoice, Models, Pick, Place};

const MENU_HEIGHT: f32 = 320.0;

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

/// Endpoint, model and Refresh; disabled without a target.
pub fn picker<'a>(
    models: &'a Models,
    place: Place,
    settings: &Settings,
    target: Option<Target<'_>>,
    on_pick: fn(Pick) -> Message,
) -> Row<'a, Message> {
    let shown = |id: &EndpointId| Message::Models(models::Message::Shown(id.clone()));
    let endpoint = target.map(|target| target.endpoint);
    let choices: Vec<_> = match endpoint {
        Some(_) => settings
            .endpoints
            .iter()
            .map(EndpointChoice::from)
            .collect(),
        None => vec![],
    };
    let endpoints = pick_list(choices, endpoint.map(EndpointChoice::from), move |choice| {
        on_pick(Pick::Endpoint(choice.id))
    })
    .text_size(STYLE.text_size);
    let model: Element<_> = match target {
        None => text_input("", "").size(STYLE.text_size).into(),
        Some(target) => {
            let id = &target.endpoint.id;
            let model = target.model.map(|model| {
                let listed = find_model(models.list(id), model);
                listed.map_or_else(|| ModelChoice::text(model), ModelChoice::from)
            });
            let choices = models.choices(place);
            combo_box(choices, "Choose a model…", model.as_ref(), move |choice| {
                on_pick(Pick::Model(choice.id))
            })
            .on_input(move |text| Message::Models(models::Message::Typed(place, text)))
            .on_open(shown(id))
            .on_close(Message::Models(models::Message::Closed(place)))
            .size(STYLE.text_size)
            .menu_height(MENU_HEIGHT)
            .width(Length::Fill)
            .into()
        }
    };
    let refresh = endpoint
        .filter(|endpoint| !models.is_fetching(&endpoint.id))
        .map(|endpoint| Message::Models(models::Message::Refresh(endpoint.id.clone())));
    row![
        endpoints,
        without_shortcuts(model),
        button(body("Refresh"))
            .style(button::secondary)
            .on_press_maybe(refresh),
    ]
    .spacing(STYLE.spacing)
    .align_y(Alignment::Center)
}

pub fn free_only_checkbox<'a, M: 'a>(is_on: bool) -> Checkbox<'a, M> {
    checkbox(is_on).label("Free models only")
}

/// "Free models only", if there are any, and how current the list is.
pub fn status<'a>(models: &Models, target: Option<Target<'_>>) -> Element<'a, Message> {
    let has_free = target.is_some_and(|target| models.has_free(&target.endpoint.id));
    let free_only = has_free.then(|| {
        free_only_checkbox(models.free_only)
            .size(STYLE.small_text_size)
            .text_size(STYLE.small_text_size)
            .on_toggle(|on| Message::Models(models::Message::FreeOnly(on)))
    });
    let status = target.map(|target| models.status(target.endpoint, target.model));
    row![free_only, small(status.unwrap_or_default())]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
        .into()
}
