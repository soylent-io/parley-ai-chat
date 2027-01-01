//! The model picker in the message bar, the parameters above the messages, and
//! Settings → New chats.

use iced::keyboard::key::Named;
use iced::mouse;
use iced_test::selector::id;
use iced_test::simulator::{self, Simulator};
use parley_core::llm::{NetworkError, ReasoningEffort};
use parley_core::model_list::ModelList;

use super::*;
use crate::models::{Message as Models, Pick, Place};
use crate::providers;
use crate::shortcut::Shortcut;
use crate::testing::Screen;
use crate::ui::{ENDPOINT_ID, ENDPOINT_WIDTH};
use ReasoningEffort::{High, Low, Medium};
use parley_core::llm::Part;
use parley_core::samples::png;

const DAY: UnixMillis = 24 * 60 * 60 * 1000;

pub fn model(id: &str, capabilities: Capabilities) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        display_name: id.into(),
        free: id.ends_with(":free"),
        capabilities: Some(capabilities),
    }
}

/// Without a temperature.
fn reasoning_model(id: &str) -> ModelInfo {
    model(
        id,
        Capabilities {
            temperature: false,
            reasoning: [Low, Medium, High].into(),
            ..Capabilities::default()
        },
    )
}

fn plain_model(id: &str) -> ModelInfo {
    model(id, Capabilities::default())
}

pub fn now() -> UnixMillis {
    parley_core::clock::SystemClock.now()
}

/// An empty chat with endpoints "a" and "b"; the list of "a" was fetched at this
/// time.
pub async fn chat_with(fetched_at: UnixMillis, models: Vec<ModelInfo>) -> Fixture {
    let mut f = Fixture::new(with_endpoints(&["a", "b"]), async |store| {
        let list = ModelList { fetched_at, models };
        store.save_model_list("a".into(), list).await.unwrap();
    })
    .await;
    f.new_chat().await;
    f.until(|f| !f.app.models().list(&"a".into()).is_empty())
        .await;
    f
}

/// The model field is right of the endpoint list, which has no text to find.
fn model_field(ui: &mut Simulator<'_, Message>) -> iced::Point {
    let attach = ui.find(icons::ATTACH).unwrap().bounds();
    attach.center() + iced::Vector::new(150.0, 0.0)
}

fn click_model(ui: &mut Simulator<'_, Message>) {
    let field = model_field(ui);
    ui.point_at(field);
    ui.simulate(simulator::click());
}

impl Fixture {
    fn model(&self) -> Option<&str> {
        self.open().target(self.app.settings())?.model
    }

    fn params(&mut self, change: impl FnOnce(&mut Params)) {
        let mut params = self.open().params();
        change(&mut params);
        self.act(Action::Pick(Pick::Params(params)));
    }

    async fn stored_settings(&self) -> SessionSettings {
        self.store.session(self.open().id).await.unwrap().settings
    }

    pub fn send_all(&mut self, messages: Vec<Message>) {
        for message in messages {
            self.send(message);
        }
    }

    fn listings(&self) -> usize {
        *self.provider.listings.lock().unwrap()
    }

    fn lists(&self, lists: impl IntoIterator<Item = Listed>) {
        *self.provider.lists.lock().unwrap() = lists.into_iter().collect();
    }

    fn models(&mut self, message: Models) {
        self.send(Message::Models(message));
    }

    async fn fetched(&mut self, endpoint: &str) {
        let id = endpoint.into();
        self.until(|f| !f.app.models().is_fetching(&id)).await;
    }
}

#[tokio::test]
async fn switching_the_model_applies_from_the_next_message() {
    let mut f = Fixture::new(with_endpoints(&["a", "b"]), async |_| {}).await;
    f.new_chat().await;
    f.ask("one").await;
    // Not the reply on its way.
    f.act(Action::Pick(Pick::Model("a-2".into())));
    f.finish_reply("Hi").await;
    assert_eq!(f.last().message.model.as_deref(), Some("a-1"));
    assert_eq!(f.stored_settings().await.model.as_deref(), Some("a-2"));

    f.ask("two").await;
    assert_eq!(f.request(1).model, "a-2");
    f.finish_reply("Hi").await;
    let models = f.open().messages.iter();
    let models: Vec<_> = models.filter_map(|v| v.message.model.as_deref()).collect();
    assert_eq!(models, ["a-1", "a-2"]);
}

#[tokio::test]
async fn another_endpoint_brings_its_default_model() {
    let mut f = chat_with(now(), vec![plain_model("a-1")]).await;
    f.params(|p| p.max_tokens = Some(5));
    f.take_effects();
    f.act(Action::Pick(Pick::Endpoint("a".into())));
    assert_eq!(f.take_effects(), [Effect::FocusComposer], "already used");
    f.act(Action::Pick(Pick::Endpoint("b".into())));
    assert_eq!(f.model(), Some("b-1"));
    let expected = SessionSettings {
        endpoint_id: Some("b".into()),
        model: Some("b-1".into()),
        params: Params {
            max_tokens: Some(5),
            ..Params::default()
        },
        ..SessionSettings::default()
    };
    assert_eq!(f.stored_settings().await, expected);
    // Its models are not known yet.
    f.fetched("b").await;
    assert_eq!(f.listings(), 1);

    f.act(Action::Pick(Pick::Endpoint("gone".into())));
    assert_eq!(f.model(), Some("b-1"));
    f.ask("Hello").await;
    assert_eq!(f.provider.sent.lock().unwrap()[0].endpoint, "b".into());
}

#[tokio::test]
async fn typed_model_id_is_used_and_marked() {
    let mut f = chat_with(now(), vec![plain_model("a-1"), plain_model("other")]).await;
    assert!(!f.finds("Not listed"));
    let mut ui = f.ui();
    click_model(&mut ui);
    ui.typewrite("my/model-9");
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(&messages[0], Message::Models(Models::Shown(Place::Chat, id)) if *id == "a".into())
    );
    f.send_all(messages);
    // The list offers it.
    let offered = |f: &Fixture| {
        let choices = f.app.models().choices(Place::Chat).options().iter();
        choices.map(ToString::to_string).collect::<Vec<_>>()
    };
    assert_eq!(
        offered(&f),
        ["a-1 · Tools", "other · Tools", "Use “my/model-9”"]
    );
    f.models(Models::Typed(Place::Chat, " other ".into()));
    assert_eq!(
        offered(&f),
        ["other · Tools", "a-1 · Tools"],
        "it is listed"
    );

    f.act(Action::Pick(Pick::Model("my/model-9".into())));
    assert_eq!(f.model(), Some("my/model-9"));
    assert_eq!(offered(&f), ["a-1 · Tools", "other · Tools"]);
    let status = f.app.models().status(&endpoint("a"), f.model());
    assert!(status.starts_with("Not listed by A · Updated "), "{status}");
    assert!(f.finds(status.as_str()));
    f.ask("Hello").await;
    assert_eq!(f.request(0).model, "my/model-9");
}

#[tokio::test]
async fn typed_model_stays_while_the_field_has_the_focus() {
    let mut f = Fixture::chat().await;
    let typed = Message::Models(Models::Typed(Place::Chat, "ge".into()));
    f.app.update(typed);
    // There is none.
    let next = Message::Shortcut(f.window, Shortcut::NextChat);
    f.app.update(next);
    assert_eq!(f.app.models().typed(Place::Chat), Some("ge"));
    f.app.update(Message::Shortcut(f.window, Shortcut::Search));
    assert_eq!(f.app.models().typed(Place::Chat), None);
}

#[tokio::test]
async fn endpoint_list_is_as_wide_as_its_name() {
    let mut widths = vec![];
    for name in ["a", "google gemini", &"long name ".repeat(8)] {
        let mut f = Fixture::new(with_endpoints(&[name]), async |_| {}).await;
        f.new_chat().await;
        let list = f.ui().find(id(ENDPOINT_ID)).unwrap();
        widths.push(list.bounds().width);
    }
    assert!(widths[1] > widths[0] + 50.0, "{widths:?}");
    assert!(widths[1] < widths[2], "{widths:?}");
    assert!(widths[2] <= ENDPOINT_WIDTH + 0.1, "{widths:?}");
}

/// iced's field remembers the highlighted entry.
#[tokio::test]
async fn used_model_field_starts_at_the_first_entry() {
    let models = ["a-1", "other-lite", "other"].map(plain_model);
    let mut f = chat_with(now(), models.into()).await;
    let field = mouse::Cursor::Available(model_field(&mut f.ui()));
    let mut screen = Screen::new().await;
    for (keys, expected) in [(2, "other"), (0, "a-1")] {
        let messages = screen.show(&f.app, f.window, None, field, simulator::click());
        f.send_all(messages);
        let down = (0..keys).flat_map(|_| simulator::tap_key(Named::ArrowDown, None));
        let keys: Vec<_> = down.chain(simulator::tap_key(Named::Enter, None)).collect();
        let messages = screen.show(&f.app, f.window, None, field, keys);
        f.send_all(messages);
        assert_eq!(f.model(), Some(expected));
    }
}

/// Enter in the model field, with a real list and without a match.
#[tokio::test]
async fn enter_chooses_the_offered_model() {
    let models = ["a-1", "other-lite", "other"].map(plain_model);
    let mut f = chat_with(now(), models.into()).await;
    for (typed, expected) in [("oth", "other-lite"), ("other", "other"), ("new", "new")] {
        let field = mouse::Cursor::Available(model_field(&mut f.ui()));
        let mut screen = Screen::new().await;
        let messages = screen.show(&f.app, f.window, None, field, simulator::click());
        f.send_all(messages);
        for char in typed.chars() {
            let typed = char.to_string();
            let typed = simulator::typewrite(&typed);
            let messages = screen.show(&f.app, f.window, None, field, typed);
            f.send_all(messages);
        }
        let enter = simulator::press_key(iced::keyboard::key::Named::Enter, None);
        let messages = screen.show(&f.app, f.window, None, field, [enter]);
        let [
            ..,
            Message::Chat(Action::Pick(Pick::Model(id))),
            Message::Models(Models::Closed(Place::Chat)),
        ] = &messages[..]
        else {
            panic!("{messages:?}");
        };
        assert_eq!(id, expected);
        f.send_all(messages);
        assert_eq!(f.model(), Some(expected));
        assert_eq!(f.app.models().typed(Place::Chat), None);
    }
}

#[tokio::test]
async fn free_models_are_offered_first() {
    let models = vec![plain_model("x:free"), plain_model("paid")];
    let mut f = chat_with(now(), models).await;
    let count = |f: &Fixture| f.app.models().choices(Place::Chat).options().len();
    assert_eq!(count(&f), 1);
    let messages = f.click("Free models only");
    // A paid one can still be typed.
    f.models(Models::Typed(Place::Chat, "paid".into()));
    assert_eq!(count(&f), 2);
    f.models(Models::Closed(Place::Chat));
    assert_eq!(count(&f), 1);
    f.send_all(messages);
    assert_eq!(count(&f), 2);
}

#[tokio::test]
async fn unsupported_parameters_are_kept_but_not_sent() {
    let models = vec![plain_model("a-1"), reasoning_model("think")];
    let mut f = chat_with(now(), models).await;
    f.act(Action::TogglePanel(Panel::Params));
    f.params(|p| p.temperature = Some(0.3));
    assert!(f.finds("Temperature") && f.finds("0.3"));
    assert!(!f.finds("Reasoning"));

    f.act(Action::Pick(Pick::Model("think".into())));
    assert!(!f.finds("Temperature"));
    assert!(f.finds("Not supported by think: temperature 0.3"));
    for label in ["Reasoning", "Low", "Medium", "High"] {
        assert!(f.finds(label), "{label}");
    }
    assert!(!f.finds("Off") && !f.finds("Max"));
    f.press_button("High");
    f.ask("one").await;
    let expected = Params {
        reasoning: Some(High),
        ..Params::default()
    };
    assert_eq!(f.request(0).params, expected);
    f.finish_reply("Hi").await;

    f.act(Action::Pick(Pick::Model("a-1".into())));
    assert!(f.finds("Not supported by a-1: reasoning high"));
    f.ask("two").await;
    let expected = Params {
        temperature: Some(0.3),
        ..Params::default()
    };
    assert_eq!(f.request(1).params, expected);
}

#[tokio::test]
async fn parameters_are_saved_with_the_chat() {
    let mut f = chat_with(now(), vec![plain_model("a-1")]).await;
    assert!(!f.finds("Max tokens"));
    f.pick_entry(CHAT_MENU_ID, 1);
    assert!(f.finds("Max tokens"));
    f.params(|p| p.max_tokens = Some(100));
    f.take_effects();
    f.params(|_| {});
    assert_eq!(f.take_effects(), [], "nothing changed");
    assert_eq!(f.stored_settings().await.params.max_tokens, Some(100));
    let id = f.open().id;
    f.send(Message::SessionOpened(Some(id)));
    // Not before the chat is loaded.
    f.params(|p| p.max_tokens = Some(1));
    f.loaded().await;
    assert_eq!(f.open().params().max_tokens, Some(100));
}

#[tokio::test]
async fn gemini_3_recommends_its_temperature() {
    let mut f = Fixture::chat().await;
    f.act(Action::TogglePanel(Panel::Params));
    f.act(Action::Pick(Pick::Model("gemini-3.8-flash".into())));
    let hint = "Gemini 3 recommends the default temperature";
    assert!(!f.finds(hint));
    f.params(|p| p.temperature = Some(0.5));
    assert!(f.finds(hint));
}

#[tokio::test]
async fn old_list_is_refreshed_when_the_picker_opens() {
    let shown = || Models::Shown(Place::Chat, "a".into());
    let mut f = chat_with(now(), vec![plain_model("a-1")]).await;
    f.models(shown());
    assert_eq!(f.listings(), 0, "it is new");

    let mut f = chat_with(now() - 2 * DAY, vec![plain_model("a-1")]).await;
    assert_eq!(f.listings(), 0);
    f.lists([Ok(vec![plain_model("a-1"), plain_model("a-2")])]);
    f.models(shown());
    f.models(shown());
    f.fetched("a").await;
    assert_eq!(f.listings(), 1);
    assert_eq!(f.app.models().list(&"a".into()).len(), 2);
    let stored = f.store.model_lists().await.unwrap();
    assert_eq!(stored[0].1.models.len(), 2);
    assert!(stored[0].1.fetched_at > now() - DAY);
}

#[tokio::test]
async fn failed_refresh_keeps_the_list() {
    let mut f = chat_with(now(), vec![reasoning_model("a-1")]).await;
    let updated = f.app.models().status(&endpoint("a"), None);
    f.lists([
        Err(ErrorKind::Network(NetworkError::Connect).into()),
        Ok(vec![plain_model("a-1"), plain_model("a-2")]),
    ]);
    f.pick_entry(CHAT_MENU_ID, 0);
    f.pick_entry(CHAT_MENU_ID, 0);
    f.fetched("a").await;
    assert_eq!(f.listings(), 1, "it was running");
    let status = f.app.models().status(&endpoint("a"), None);
    let expected = format!("{updated} · refresh failed: ");
    assert!(status.starts_with(&expected), "{status}");
    assert!(f.finds(status.as_str()));
    let capabilities = f.app.models().capabilities(&endpoint("a"), "a-1");
    assert!(!capabilities.temperature);

    // By hand, although it is not old.
    f.models(Models::Refresh("a".into()));
    f.fetched("a").await;
    assert_eq!(f.app.models().list(&"a".into()).len(), 2);
    assert!(
        !f.app
            .models()
            .status(&endpoint("a"), None)
            .contains("failed")
    );
}

#[tokio::test]
async fn removed_endpoint_loses_its_list() {
    let mut f = chat_with(now(), vec![plain_model("a-1")]).await;
    for message in [
        providers::Message::Remove("a".into()),
        providers::Message::ConfirmRemove,
    ] {
        f.send(Message::Providers(message));
    }
    assert_eq!(f.app.models().list(&"a".into()), []);
    assert_eq!(f.store.model_lists().await.unwrap(), []);
    assert_eq!(f.model(), Some("b-1"));
}

#[tokio::test]
async fn header_is_disabled_without_an_endpoint() {
    let mut f = Fixture::new(Settings::default(), async |_| {}).await;
    f.new_chat().await;
    assert!(f.ui().find(id(CHAT_MENU_ID)).is_err());
    assert!(f.click(icons::ATTACH).is_empty());
}

#[tokio::test]
async fn missing_model_is_asked_for() {
    let mut settings = with_endpoints(&["a"]);
    settings.endpoints[0].default_model = None;
    let mut f = Fixture::new(settings, async |_| {}).await;
    f.new_chat().await;
    assert!(f.finds("Choose a model below"));
    assert!(!f.finds("Open Settings"));
    f.act(Action::Pick(Pick::Model("m".into())));
    assert!(!f.finds("Choose a model below"));
    f.ask("Hello").await;
    assert_eq!(f.request(0).model, "m");
}

#[tokio::test]
async fn defaults_apply_to_new_chats_only() {
    let mut f = chat_with(now(), vec![reasoning_model("a-1")]).await;
    f.ask("Hello").await;
    f.finish_reply("Hi").await;
    let first = f.open().id;
    let main = f.open_settings();
    assert!(f.finds("New chats") && f.finds("Reasoning"));
    f.press_button("High");
    f.send(Message::NewChats(Pick::Model("a-2".into())));
    assert_eq!(
        f.app.settings().endpoints[0].default_model.as_deref(),
        Some("a-2")
    );
    f.window = main;
    assert_eq!(f.model(), Some("a-1"));
    assert_eq!(f.open().params(), Params::default());

    f.take_effects();
    f.new_chat().await;
    assert_ne!(f.open().id, first);
    assert_eq!(f.model(), Some("a-2"));
    assert_eq!(f.open().params().reasoning, Some(High));

    f.send(Message::NewChats(Pick::Endpoint("b".into())));
    assert_eq!(f.app.settings().default_endpoint, Some("b".into()));
    assert_eq!(f.model(), Some("a-2"));
    f.show(first).await;
    assert_eq!(f.model(), Some("a-1"));
}

#[tokio::test]
async fn an_open_provider_form_gets_the_new_default_model() {
    let mut f = chat_with(now(), vec![plain_model("a-1"), plain_model("a-2")]).await;
    let form = |message| Message::Providers(providers::Message::Form(message));
    f.open_settings();
    f.send(Message::Providers(providers::Message::Edit("a".into())));
    f.send(Message::NewChats(Pick::Model("a-2".into())));
    f.send(form(providers::FormMessage::Name("Renamed".into())));
    f.send(form(providers::FormMessage::SaveAnyway));
    let saved = &f.app.settings().endpoints[0];
    assert_eq!(saved.name, "Renamed");
    assert_eq!(saved.default_model.as_deref(), Some("a-2"));
}

/// Accepts images.
fn vision_model(id: &str) -> ModelInfo {
    model(
        id,
        Capabilities {
            images: true,
            ..Capabilities::default()
        },
    )
}

impl Fixture {
    fn pick(&mut self, model: &str) {
        self.act(Action::Pick(Pick::Model(model.into())));
    }

    async fn refused(&mut self) -> String {
        self.until(|f| f.open().error.is_some()).await;
        self.loaded().await;
        self.open().error.clone().unwrap()
    }

    /// The model of the last request, and whether it got the image.
    fn last_request(&self) -> (String, bool) {
        let count = self.provider.sent.lock().unwrap().len();
        let request = self.request(count - 1);
        let first = &request.messages[0].parts[0];
        (request.model, matches!(first, Part::Attachment(_)))
    }
}

#[tokio::test]
async fn pending_attachments_are_checked_for_the_chosen_model() {
    let models = vec![vision_model("vision"), plain_model("text")];
    let mut f = chat_with(now(), models).await;
    f.pick("vision");
    f.attach("a.png", png(4, 4)).await;
    f.type_text("Look");
    f.act(Action::TogglePanel(Panel::Params));
    f.pick("text");
    for text in ["Max tokens", "a.png", "IMG"] {
        assert!(f.finds(text), "{text}");
    }
    f.act(Action::Send);
    let error = f.refused().await;
    assert_eq!(error, "text does not accept images: a.png.");
    assert_eq!(f.chips(), ["a.png"]);
    assert_eq!(f.open().composer.text(), "Look");
    assert_eq!(f.model(), Some("text"));

    f.pick("vision");
    f.act(Action::Send);
    f.requested().await;
    assert_eq!(f.last_request(), ("vision".into(), true));
    // The cached list was enough.
    assert_eq!(f.listings(), 0);
}

#[tokio::test]
async fn new_replies_after_a_switch_follow_the_chosen_model() {
    let models = vec![vision_model("vision"), plain_model("text")];
    let mut f = chat_with(now(), models).await;
    f.pick("vision");
    f.attach("a.png", png(4, 4)).await;
    f.ask("Look").await;
    f.finish_reply("Nice").await;

    f.pick("text");
    f.act(Action::Retry);
    f.requested().await;
    assert_eq!(f.last_request(), ("text".into(), false));
    f.finish_reply("What?").await;
    let notice = f.open().notice.clone().unwrap();
    assert!(notice.contains("text does not accept images: a.png."));

    let question = f.open().messages[0].message.id;
    f.act(Action::EditMessage(question));
    f.act(Action::SaveEdit);
    assert_eq!(f.refused().await, "text does not accept images: a.png.");
    assert!(f.app.chat().editor(f.open()).is_some());
    assert_eq!(f.texts(), ["Look", "What?"]);

    f.pick("vision");
    f.act(Action::SaveEdit);
    f.requested().await;
    assert_eq!(f.last_request(), ("vision".into(), true));
    f.finish_reply("Nice").await;
    assert_eq!(f.texts(), ["Look", "Nice"]);
}

/// Otherwise a model could be refused images forever.
#[tokio::test]
async fn sending_refreshes_an_old_list() {
    let mut f = chat_with(now() - 2 * DAY, vec![plain_model("a-1")]).await;
    f.lists([Ok(vec![vision_model("a-1")])]);
    f.attach("a.png", png(4, 4)).await;
    f.act(Action::Send);
    f.refused().await;
    f.fetched("a").await;
    f.act(Action::Send);
    f.requested().await;
    assert_eq!(f.last_request(), ("a-1".into(), true));
    assert_eq!(f.listings(), 1);
}

/// The turn is stored only after the check.
#[tokio::test]
async fn choice_during_the_check_is_kept() {
    let mut f = Fixture::new(with_endpoints(&["a", "b"]), async |store| {
        let gone = SessionSettings {
            endpoint_id: Some("gone".into()),
            ..SessionSettings::default()
        };
        let id = add_session(store, vec![user("one"), reply("1")]).await;
        store.update_session_settings(id, gone).await.unwrap();
    })
    .await;
    f.provider.unlisted.lock().unwrap().images = true;
    f.attach("a.png", png(4, 4)).await;
    f.act(Action::Send);
    f.pick("a-2");
    f.requested().await;
    assert_eq!(f.last_request().0, "a-1");
    f.finish_reply("Nice").await;
    assert_eq!(f.stored_settings().await.model.as_deref(), Some("a-2"));
}

#[tokio::test]
async fn sending_loads_a_missing_list() {
    let mut f = Fixture::chat().await;
    f.lists([Ok(vec![plain_model("a-1")])]);
    f.ask("one").await;
    f.fetched("a").await;
    f.finish_reply("1").await;
    f.ask("two").await;
    assert_eq!(f.listings(), 1);
    assert_eq!(f.app.models().list(&"a".into()).len(), 1);
}

#[tokio::test]
async fn list_of_another_server_is_not_used() {
    let mut f = chat_with(now(), vec![vision_model("a-1")]).await;
    let a = EndpointId::from("a");
    assert!(f.app.models().known(&a, "a-1").is_some());
    let form = |message| Message::Providers(providers::Message::Form(message));
    f.send(Message::Providers(providers::Message::Edit(a.clone())));
    f.send(form(providers::FormMessage::Url(
        "http://localhost:9".into(),
    )));
    f.send(form(providers::FormMessage::SaveAnyway));
    assert_eq!(f.app.models().known(&a, "a-1"), None);
    f.fetched("a").await;
    assert_eq!(f.app.models().known(&a, "a-1"), Some(vec![]));
}

/// The new address is saved before the key is.
#[tokio::test]
async fn list_is_dropped_while_a_key_is_being_stored() {
    let mut settings = with_endpoints(&["a"]);
    settings.endpoints[0].preset = PresetId::Custom;
    let mut f = Fixture::new(settings, async |store| {
        let list = ModelList {
            fetched_at: now(),
            models: vec![vision_model("a-1")],
        };
        store.save_model_list("a".into(), list).await.unwrap();
    })
    .await;
    let a = EndpointId::from("a");
    f.until(|f| f.app.models().known(&a, "a-1").is_some()).await;
    let form = |message| Message::Providers(providers::Message::Form(message));
    f.send(Message::Providers(providers::Message::Edit(a.clone())));
    f.send(form(providers::FormMessage::Url(
        "http://localhost:9".into(),
    )));
    let key = parley_core::Redacted::new("sk-1".to_owned());
    f.send(form(providers::FormMessage::Key(key)));
    // Not performed: the key is not stored yet.
    f.app.update(form(providers::FormMessage::SaveAnyway));
    assert_eq!(f.app.settings().endpoints[0].base_url, "http://localhost:9");
    assert_eq!(f.app.models().known(&a, "a-1"), None);
}
