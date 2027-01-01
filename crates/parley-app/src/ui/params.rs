//! Controls for the generation parameters a model supports.

use iced::Widget;
use iced::widget::{Row, column, container, row, slider, text_input};
use iced::{Alignment, Element};
use parley_core::chat::Target;
use parley_core::llm::{Capabilities, Params, ReasoningEffort, effective_params};
use parley_providers::preset::prefers_default_temperature;

use super::map_events::without_shortcuts;
use super::style::{STYLE, small, small_button, toggle_style};
use crate::app::Message;
use crate::models::{Models, Pick};

const SLIDER_WIDTH: f32 = 120.0;
const NUMBER_WIDTH: f32 = 80.0;
const UNSET: &str = "Default";

pub fn view<'a>(
    models: &Models,
    target: Target<'_>,
    params: Params,
    on_pick: fn(Pick) -> Message,
) -> Element<'a, Message> {
    let model = target.model;
    let capabilities = models.capabilities(target.endpoint, model.unwrap_or_default());
    let effective = effective_params(&params, &capabilities);
    let temperature = capabilities
        .temperature
        .then(|| temperature(params, capabilities.temperature_limit(), on_pick));
    let max_tokens = max_tokens(params, capabilities.max_output_tokens, on_pick);
    let reasoning = (!capabilities.reasoning.is_empty()).then(|| {
        let efforts = capabilities.reasoning.iter().copied();
        reasoning(params, efforts, effective.reasoning, on_pick)
    });
    let beside = iced::Padding::ZERO.right(2.0 * STYLE.spacing);
    let temperature = temperature.map(|temperature| container(temperature).padding(beside));
    let controls = row![
        // Always there, so the field keeps its focus.
        container(temperature),
        container(max_tokens).padding(beside),
        reasoning
    ]
    .align_y(Alignment::Center)
    .wrap()
    .vertical_spacing(2.0 * STYLE.spacing);
    let discouraged =
        effective.temperature.is_some() && model.is_some_and(prefers_default_temperature);
    column![
        controls,
        unsupported(params, effective, &capabilities, model).map(small),
        discouraged.then(|| small("Gemini 3 recommends the default temperature")),
    ]
    .spacing(STYLE.spacing / 2.0)
    .boxed()
}

fn labeled<'a>(label: &'a str, controls: Row<Element<'a, Message>>) -> Element<'a, Message> {
    row![
        small(label),
        controls
            .spacing(STYLE.spacing / 2.0)
            .align_y(Alignment::Center)
    ]
    .spacing(STYLE.spacing)
    .align_y(Alignment::Center)
    .boxed()
}

fn choice(label: &str, is_chosen: bool, message: Message) -> Element<'_, Message> {
    small_button(label)
        .style(toggle_style(is_chosen))
        .on_press(message)
        .boxed()
}

fn temperature<'a>(
    params: Params,
    limit: f32,
    on_pick: fn(Pick) -> Message,
) -> Element<'a, Message> {
    let value = params.temperature.unwrap_or(1.0).clamp(0.0, limit);
    // In tenths: multiples of 0.1 are not exact, and iced would report the value
    // as changed again and again.
    let tenths = (value * 10.0).round();
    let slider = slider(0.0..=(limit * 10.0).round(), tenths, move |tenths| {
        let temperature = Some(tenths / 10.0);
        on_pick(Pick::Params(Params {
            temperature,
            ..params
        }))
    })
    .width(SLIDER_WIDTH);
    let unset = Params {
        temperature: None,
        ..params
    };
    let number = params.temperature.map(|_| small(format!("{value:.1}")));
    let reset = choice(
        UNSET,
        params.temperature.is_none(),
        on_pick(Pick::Params(unset)),
    );
    labeled("Temperature", row![slider, number, reset])
}

fn max_tokens<'a>(
    params: Params,
    limit: Option<u32>,
    on_pick: fn(Pick) -> Message,
) -> Element<'a, Message> {
    let value = params.max_tokens.map_or_default(|n| n.to_string());
    let field = text_input(UNSET, value)
        .size(STYLE.small_text_size)
        .width(NUMBER_WIDTH)
        .on_input(move |text| {
            on_pick(Pick::Params(Params {
                max_tokens: typed_tokens(&text, params.max_tokens),
                ..params
            }))
        });
    let limit = limit.map(|limit| small(format!("up to {limit}")));
    labeled("Max tokens", row![without_shortcuts(field), limit])
}

/// What is not a number above 0 changes nothing.
fn typed_tokens(text: &str, current: Option<u32>) -> Option<u32> {
    match text.trim() {
        "" => None,
        text => text.parse().ok().filter(|n| *n > 0).or(current),
    }
}

fn reasoning<'a>(
    params: Params,
    efforts: impl Iterator<Item = ReasoningEffort>,
    chosen: Option<ReasoningEffort>,
    on_pick: fn(Pick) -> Message,
) -> Element<'a, Message> {
    let choices = std::iter::once(None).chain(efforts.map(Some));
    let choices = choices.map(|reasoning| {
        let label = reasoning.map_or(UNSET, effort_name);
        let message = on_pick(Pick::Params(Params {
            reasoning,
            ..params
        }));
        choice(label, chosen == reasoning, message)
    });
    labeled("Reasoning", Row::with_children(choices))
}

fn effort_name(effort: ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::Off => "Off",
        ReasoningEffort::Low => "Low",
        ReasoningEffort::Medium => "Medium",
        ReasoningEffort::High => "High",
        ReasoningEffort::XHigh => "Extra high",
        ReasoningEffort::Max => "Max",
    }
}

/// Which stored values the model ignores.
fn unsupported(
    params: Params,
    effective: Params,
    capabilities: &Capabilities,
    model: Option<&str>,
) -> Option<String> {
    let temperature = params
        .temperature
        .filter(|_| effective.temperature.is_none())
        .map(|value| {
            let when = if capabilities.temperature {
                " with reasoning"
            } else {
                ""
            };
            format!("temperature {value:.1}{when}")
        });
    let reasoning = params
        .reasoning
        .filter(|_| effective.reasoning.is_none())
        .map(|effort| format!("reasoning {}", effort_name(effort).to_lowercase()));
    let ignored: Vec<_> = [temperature, reasoning].into_iter().flatten().collect();
    let model = model.unwrap_or("this model");
    (!ignored.is_empty()).then(|| format!("Not supported by {model}: {}", ignored.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignored_values_are_named() {
        let params = Params {
            temperature: Some(0.3),
            reasoning: Some(ReasoningEffort::High),
            ..Params::default()
        };
        let thinking = Capabilities {
            temperature_with_thinking: false,
            reasoning: [ReasoningEffort::High].into(),
            ..Capabilities::default()
        };
        let neither = Capabilities {
            temperature: false,
            ..Capabilities::default()
        };
        for (capabilities, expected) in [
            (thinking, "temperature 0.3 with reasoning"),
            (neither, "temperature 0.3, reasoning high"),
        ] {
            let effective = effective_params(&params, &capabilities);
            let text = unsupported(params, effective, &capabilities, Some("m"));
            assert_eq!(text, Some(format!("Not supported by m: {expected}")));
        }
    }

    #[test]
    fn typed_numbers() {
        for (text, expected) in [
            ("", None),
            (" ", None),
            ("12", Some(12)),
            ("0", Some(7)),
            ("-1", Some(7)),
            ("1x", Some(7)),
            ("99999999999", Some(7)),
        ] {
            assert_eq!(typed_tokens(text, Some(7)), expected, "{text:?}");
        }
    }
}
