//! Settings → Providers: the endpoint list, the preset choice and the form.

use std::fmt;

use iced::Widget;
use iced::widget::{
    Column, Row, button, column, combo_box, container, pick_list, row, rule, text, text_input,
};
use iced::{Alignment, Element, Length, Theme};
use parley_core::Redacted;
use parley_core::endpoint::{Endpoint, PresetId};
use parley_core::settings::Settings;
use parley_providers::preset::{self, KeyRequirement, PRESETS, PresetInfo};

use super::{STYLE, section};
use crate::app;
use crate::providers::form::{Busy, Form, FormError};
use crate::providers::{FormMessage, Message, Providers, Status};
use crate::ui::map_events::{keyed, without_shortcuts, without_wheel};
use crate::ui::models::free_only_checkbox;
use crate::ui::style::{body, small};
use crate::ui::style::{link_color, slot};

/// Wide enough for a base URL.
const FORM_WIDTH: f32 = 480.0;

pub fn view<'a>(providers: &'a Providers, settings: &'a Settings) -> Element<'a, app::Message> {
    let content = if let Some(form) = &providers.form {
        form_view(form)
    } else if settings.endpoints.is_empty() {
        empty_view()
    } else {
        list(providers, settings)
    };
    let error = providers.error.as_deref().map(small);
    let content = column![slot(error, STYLE.spacing), content];
    section("Providers")
        .push(content.map(app::Message::Providers).boxed())
        .boxed()
}

fn action(
    label: &str,
    message: impl Into<Option<Message>>,
) -> button::Button<'_, Message, text::Text<'_>> {
    button(body(label)).on_press_maybe(message.into())
}

fn link<'a>(label: &'a str, url: &str) -> Element<'a, Message> {
    button(small(label))
        .style(|theme: &Theme, status| button::Style {
            text_color: link_color(theme),
            ..button::text(theme, status)
        })
        .padding(0)
        .on_press(Message::OpenUrl(url.to_owned()))
        .boxed()
}

fn line<'a>(items: impl IntoIterator<Item = Element<'a, Message>>) -> Row<Element<'a, Message>> {
    Row::with_children(items)
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
}

// Presets

/// An entry of the list of providers to add.
#[derive(Clone, Copy, PartialEq)]
struct Preset(PresetId);

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(preset::info(self.0).name)
    }
}

/// The list of providers to add.
const ADD_ID: &str = "add-provider";

fn add_list<'a>() -> Element<'a, Message> {
    let presets: Vec<_> = PRESETS.iter().map(|preset| Preset(preset.id)).collect();
    let list = pick_list(None::<Preset>, presets, Preset::to_string)
        .on_select(|preset| Message::Choose(preset.0))
        .placeholder("Add a provider…")
        // Grey would look disabled.
        .style(|theme, status| {
            let style = pick_list::default(theme, status);
            pick_list::Style {
                placeholder_color: style.text_color,
                ..style
            }
        })
        .text_size(STYLE.text_size);
    container(without_wheel(list)).id(ADD_ID).boxed()
}

fn empty_view<'a>() -> Element<'a, Message> {
    column![
        body("Add a provider to start chatting. All but Anthropic can be used at no cost."),
        add_list(),
    ]
    .spacing(STYLE.spacing)
    .boxed()
}

/// What using a preset costs, and its pages.
fn about_preset<'a>(preset: &'static PresetInfo) -> Element<'a, Message> {
    let links = preset.links.iter().map(|(label, url)| link(label, url));
    column![small(preset.free_hint), line(links)]
        .spacing(STYLE.spacing / 2.0)
        .boxed()
}

// List

fn list<'a>(providers: &'a Providers, settings: &'a Settings) -> Element<'a, Message> {
    let default = settings.default_endpoint().map(|e| &e.id);
    let endpoints = settings.endpoints.iter().map(|endpoint| {
        let is_default = default == Some(&endpoint.id);
        column![
            endpoint_view(providers, endpoint, is_default),
            rule::horizontal(1)
        ]
        .spacing(STYLE.spacing)
        .boxed()
    });
    column![
        Column::with_children(endpoints).spacing(STYLE.spacing),
        add_list(),
    ]
    .spacing(STYLE.spacing)
    .boxed()
}

fn endpoint_view<'a>(
    providers: &'a Providers,
    endpoint: &'a Endpoint,
    is_default: bool,
) -> Element<'a, Message> {
    let id = || endpoint.id.clone();
    let status = providers.status(&endpoint.id);
    let details = format!(
        "{} · {} · {}",
        preset::info(endpoint.preset).name,
        host(&endpoint.base_url),
        endpoint.default_model.as_deref().unwrap_or("no model"),
    );
    let actions = if providers.removing.as_ref() == Some(&endpoint.id) {
        let question = if endpoint.needs_key {
            "Remove this provider and its API key?"
        } else {
            "Remove this provider?"
        };
        line([
            body(question).boxed(),
            action("Remove", Message::ConfirmRemove)
                .style(button::danger)
                .boxed(),
            action("Keep", Message::CancelRemove).boxed(),
        ])
    } else {
        let verify = (!matches!(status, Some(Status::Checking(_)))).then(|| Message::Verify(id()));
        let make_default =
            (!is_default).then(|| action("Make default", Message::MakeDefault(id())).boxed());
        let actions = [
            action("Edit", Message::Edit(id())).boxed(),
            action("Verify", verify).boxed(),
            action("Remove…", Message::Remove(id())).boxed(),
        ];
        line(actions.into_iter().chain(make_default))
    };
    column![
        row![body(&endpoint.name), is_default.then(|| small("Default")),]
            .spacing(STYLE.spacing)
            .align_y(Alignment::Center),
        small(details),
        status.map(|status| small(status_text(status))),
        actions,
    ]
    .spacing(STYLE.spacing / 2.0)
    .boxed()
}

fn status_text(status: &Status) -> &str {
    match status {
        Status::Checking(_) => "Checking…",
        Status::KeyMissing => "Key missing",
        Status::KeyStored => KEY_STORED,
        Status::Verified => "Verified",
        Status::Failed(error) | Status::KeyUnreadable(error) => error,
    }
}

/// Host and port of a URL, else all of it.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split('/').next().unwrap_or(rest);
    // Without credentials.
    host.rsplit('@').next().unwrap_or(host)
}

// Form

const KEY_STORED: &str = "Key stored";

fn form_view(form: &Form) -> Element<'_, Message> {
    let idle = form.busy.is_none();
    let on = |message: FormMessage| idle.then_some(Message::Form(message));
    let title = if form.is_new { "Add" } else { "Edit" };

    let buttons = line([
        action("Verify", on(FormMessage::Verify)).boxed(),
        action("Save", on(FormMessage::Save)).boxed(),
        action(
            "Cancel",
            form.can_cancel()
                .then_some(Message::Form(FormMessage::Cancel)),
        )
        .boxed(),
    ]);
    let error = form.error.as_ref().map(|error| error_view(error, idle));

    container(
        column![
            body(format!("{title} {}", form.preset().name)),
            form.is_new.then(|| about_preset(form.preset())),
            input("Name", "", &form.endpoint.name, idle, FormMessage::Name),
            input(
                "Base URL",
                "http://localhost:1234/v1",
                &form.endpoint.base_url,
                idle,
                FormMessage::Url
            ),
            (form.preset().key != KeyRequirement::None).then(|| key_view(form, idle)),
            model_view(form, idle),
            error,
            progress(form).map(small),
            buttons,
        ]
        .spacing(STYLE.spacing),
    )
    .width(Length::Fit.max(FORM_WIDTH))
    .boxed()
}

fn labeled<'a>(label: &'a str, content: impl Widget<Message> + 'a) -> Element<'a, Message> {
    column![small(label), without_shortcuts(content)]
        .spacing(2)
        .boxed()
}

fn field<'a>(
    placeholder: &'a str,
    value: &'a str,
    enabled: bool,
    message: fn(String) -> FormMessage,
) -> text_input::TextInput<'a, Message> {
    text_input(placeholder, value)
        .size(STYLE.text_size)
        .on_input_maybe(enabled.then_some(move |text| Message::Form(message(text))))
}

fn input<'a>(
    label: &'a str,
    placeholder: &'a str,
    value: &'a str,
    enabled: bool,
    message: fn(String) -> FormMessage,
) -> Element<'a, Message> {
    labeled(label, field(placeholder, value, enabled, message))
}

fn key_view(form: &Form, idle: bool) -> Element<'_, Message> {
    let preset: &PresetInfo = form.preset();
    let on = |message: FormMessage| idle.then_some(Message::Form(message));
    let placeholder = if form.key_stored {
        "Enter a new key to replace the stored one"
    } else if preset.key == KeyRequirement::Optional {
        "Optional"
    } else {
        ""
    };
    let key = field(placeholder, form.key.expose(), idle, |key| {
        FormMessage::Key(Redacted::new(key))
    })
    .secure(true);
    let stored = form.key_stored.then(|| {
        line([
            small(KEY_STORED).boxed(),
            button(small("Remove key"))
                .style(button::text)
                .padding(0)
                .on_press_maybe(on(FormMessage::RemoveKey))
                .boxed(),
        ])
    });
    let sign_in = (preset.id == PresetId::OpenRouter)
        .then(|| action("Sign in with OpenRouter", on(FormMessage::SignIn)));
    column![
        labeled("API key", key),
        stored,
        preset.key_url.map(|url| link("Get a key", url)),
        sign_in,
        sign_in_view(form),
    ]
    .spacing(STYLE.spacing)
    .boxed()
}

/// While the browser is open.
fn sign_in_view(form: &Form) -> Option<Element<'_, Message>> {
    let Some(Busy::SigningIn { url }) = &form.busy else {
        return None;
    };
    let address = url.as_ref().map(|url| {
        column![
            small("If no browser opens, visit this address:"),
            small(url),
            action("Copy", Message::Copy(url.clone())),
        ]
        .spacing(STYLE.spacing)
    });
    let waiting = line([
        body("Waiting for browser…").boxed(),
        action("Cancel sign-in", Message::Form(FormMessage::CancelSignIn)).boxed(),
    ]);
    Some(column![waiting, address].spacing(STYLE.spacing).boxed())
}

fn model_view(form: &Form, idle: bool) -> Element<'_, Message> {
    let model = form.endpoint.default_model.as_deref().unwrap_or_default();
    let picker = (form.has_models() && idle).then(|| {
        let picker = combo_box(&form.choices, "Search models…", None, |choice| {
            Message::Form(FormMessage::Model(choice.id))
        });
        let picker = without_shortcuts(
            picker
                .size(STYLE.text_size)
                .menu_height(Length::Fit.max(240.0)),
        );
        // A used one remembers how far its list was scrolled.
        keyed(model, picker)
    });
    let free_only = form.has_free_models().then(|| {
        free_only_checkbox(form.free_only)
            .text_size(STYLE.text_size)
            .on_toggle(|on| Message::Form(FormMessage::FreeOnly(on)))
    });
    let hint = if form.has_models() {
        "Model id"
    } else {
        "Model id; Verify lists the models"
    };
    column![
        labeled(
            "Default model",
            field(hint, model, idle, FormMessage::Model)
        ),
        free_only,
        picker,
    ]
    .spacing(STYLE.spacing)
    .boxed()
}

fn progress(form: &Form) -> Option<&'static str> {
    match form.busy {
        Some(Busy::Verifying { .. }) => Some("Verifying…"),
        Some(Busy::StoringKey { .. }) => Some("Saving the key…"),
        Some(Busy::RemovingKey) => Some("Removing the key…"),
        Some(Busy::SigningIn { .. }) => None,
        None => form.verified.then_some("Verified"),
    }
}

fn error_view(error: &FormError, idle: bool) -> Element<'_, Message> {
    let save = Message::Form(FormMessage::SaveAnyway);
    column![
        body(&error.text).style(text::danger),
        error.detail.as_deref().map(small),
        error
            .can_save
            .then(|| action("Save anyway", idle.then_some(save))),
    ]
    .spacing(STYLE.spacing / 2.0)
    .boxed()
}

#[cfg(test)]
mod tests {
    use iced_test::simulator;

    use super::*;
    use crate::services::Services;

    fn providers() -> Providers {
        Providers::new(Services::in_memory())
    }

    fn form(preset: PresetId) -> (Providers, Settings) {
        let (mut providers, mut settings) = (providers(), Settings::default());
        assert_eq!(providers.update(Message::Choose(preset), &mut settings), []);
        (providers, settings)
    }

    fn finds(providers: &Providers, settings: &Settings, text: &str) -> bool {
        simulator(view(providers, settings)).find(text).is_ok()
    }

    #[test]
    fn provider_is_chosen_from_a_list() {
        let (providers, mut settings) = (providers(), Settings::default());
        // Also below the existing ones.
        for _ in 0..2 {
            for (index, preset) in (0_u8..).zip(&PRESETS) {
                let mut ui = simulator(view(&providers, &settings));
                let list = ui.click(iced_test::selector::id(ADD_ID)).unwrap();
                let list = list.visible_bounds().unwrap();
                // The entries are as high as the closed list.
                let below = list.height * (f32::from(index) + 1.0);
                let position = list.center() + iced::Vector::new(0.0, below);
                ui.point_at(position);
                let hover = iced::mouse::Event::CursorMoved { position };
                ui.simulate([iced::Event::Mouse(hover)]);
                ui.simulate(iced_test::simulator::click());
                let messages: Vec<_> = ui.into_messages().collect();
                assert!(
                    matches!(messages[..], [app::Message::Providers(Message::Choose(id))] if id == preset.id),
                    "{messages:?}"
                );
            }
            settings.save_endpoint(preset::info(PresetId::Ollama).endpoint());
        }
    }

    #[test]
    fn new_provider_is_described() {
        for preset in &PRESETS {
            let (mut providers, settings) = form(preset.id);
            assert!(finds(&providers, &settings, preset.free_hint));
            let has_website = finds(&providers, &settings, "Website");
            assert_eq!(has_website, preset.id != PresetId::Custom);
            providers.form.as_mut().unwrap().is_new = false;
            assert!(!finds(&providers, &settings, preset.free_hint));
        }

        let (providers, settings) = form(PresetId::Groq);
        let mut ui = simulator(view(&providers, &settings));
        ui.click("Limits").unwrap();
        let messages: Vec<_> = ui.into_messages().collect();
        assert!(matches!(
            &messages[..],
            [app::Message::Providers(Message::OpenUrl(url))] if url.ends_with("rate-limits")
        ));
    }

    #[test]
    fn form_per_preset() {
        for (preset, key, key_link, sign_in) in [
            (PresetId::Ollama, false, false, false),
            (PresetId::Gemini, true, true, false),
            (PresetId::OpenRouter, true, true, true),
            (PresetId::Groq, true, true, false),
            (PresetId::Anthropic, true, true, false),
            (PresetId::Custom, true, false, false),
        ] {
            let (providers, settings) = form(preset);
            for (text, expected) in [
                ("API key", key),
                ("Get a key", key_link),
                ("Sign in with OpenRouter", sign_in),
                ("Base URL", true),
                ("Save", true),
                ("Save anyway", false),
                (KEY_STORED, false),
            ] {
                let found = finds(&providers, &settings, text);
                assert_eq!(found, expected, "{preset:?}: {text}");
            }
        }
    }

    #[test]
    fn waiting_for_the_browser_shows_the_address() {
        let (mut providers, settings) = form(PresetId::OpenRouter);
        let url = "https://openrouter.ai/auth?x";
        let state = providers.form.as_mut().unwrap();
        state.busy = Some(Busy::SigningIn { url: None });
        assert!(finds(&providers, &settings, "Waiting for browser…"));
        assert!(!finds(&providers, &settings, "Copy"));
        let state = providers.form.as_mut().unwrap();
        state.busy = Some(Busy::SigningIn {
            url: Some(url.into()),
        });
        assert!(finds(&providers, &settings, url));
        assert!(finds(&providers, &settings, "Copy"));
    }

    #[test]
    fn list_shows_status_and_default() {
        let (mut providers, mut settings) = (providers(), Settings::default());
        let endpoint = preset::info(PresetId::Groq).endpoint();
        settings.save_endpoint(endpoint.clone());
        providers.refresh(&settings);
        let read = Message::StatusRead(endpoint.id.clone(), 1, Status::KeyMissing);
        providers.update(read, &mut settings);
        for text in ["Groq", "Default", "Key missing"] {
            assert!(finds(&providers, &settings, text), "{text}");
        }
        assert!(!finds(&providers, &settings, "Make default"));

        providers.update(Message::Remove(endpoint.id), &mut settings);
        let question = "Remove this provider and its API key?";
        assert!(finds(&providers, &settings, question));
    }

    #[test]
    fn host_of_a_url() {
        for (url, expected) in [
            ("https://api.groq.com/openai/v1/", "api.groq.com"),
            ("http://localhost:11434", "localhost:11434"),
            ("http://user:pw@host/v1", "host"),
            ("odd", "odd"),
        ] {
            assert_eq!(host(url), expected);
        }
    }
}
