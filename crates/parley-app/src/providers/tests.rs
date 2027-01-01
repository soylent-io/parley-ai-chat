use std::sync::{Arc, Mutex};

use parley_core::endpoint::Protocol;
use parley_core::llm::{Capabilities, ChatEvent, ChatProtocol, ChatRequest, NetworkError, Quota};
use parley_core::settings::SettingsStore;
use parley_platform::opener::RecordingOpener;
use parley_platform::secrets::{MemorySecretStore, SecretError, SecretStore};

use super::*;
use crate::services::Backend;

/// Answers for the fake provider and sign-in.
struct Fake {
    verify: Result<(), ProviderError>,
    models: Result<Vec<ModelInfo>, ProviderError>,
    sign_in: Vec<SignInEvent>,
    /// Endpoint and key of each created protocol.
    connected: Mutex<Vec<(Endpoint, Option<String>)>>,
}

struct FakeProtocol {
    verify: Result<(), ProviderError>,
    models: Result<Vec<ModelInfo>, ProviderError>,
}

#[async_trait::async_trait]
impl ChatProtocol for FakeProtocol {
    fn capabilities(&self, _model: &str) -> Capabilities {
        Capabilities::default()
    }

    async fn verify(&self) -> Result<(), ProviderError> {
        self.verify.clone()
    }

    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.models.clone()
    }

    fn stream(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
        stream::empty().boxed()
    }
}

impl Backend for Fake {
    fn protocol(
        &self,
        endpoint: &Endpoint,
        key: Option<ApiKey>,
        _listed: Option<Vec<ModelInfo>>,
    ) -> Arc<dyn ChatProtocol> {
        let key = key.map(|k| k.expose().clone());
        let no_key = endpoint.needs_key && key.is_none();
        self.connected.lock().unwrap().push((endpoint.clone(), key));
        Arc::new(FakeProtocol {
            verify: if no_key {
                Err(ErrorKind::Auth.into())
            } else {
                self.verify.clone()
            },
            models: self.models.clone(),
        })
    }

    fn sign_in(&self) -> BoxStream<'static, SignInEvent> {
        stream::iter(self.sign_in.clone()).boxed()
    }
}

fn model(id: &str) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        display_name: id.into(),
        free: id.ends_with(":free"),
        capabilities: None,
    }
}

fn fake() -> Fake {
    Fake {
        verify: Ok(()),
        models: Ok(vec![model("m-1"), model("m-2")]),
        sign_in: vec![],
        connected: Mutex::default(),
    }
}

/// The section with its settings; effects run at once.
struct Harness {
    providers: Providers,
    settings: Settings,
    fake: Arc<Fake>,
    secrets: Arc<MemorySecretStore>,
    runtime: tokio::runtime::Runtime,
    /// `ModelsListed` and `ConnectionChanged`, which the app performs.
    lists: Vec<Effect>,
}

impl Harness {
    fn new(fake: Fake) -> Self {
        Self::with_secrets(fake, MemorySecretStore::default())
    }

    fn with_secrets(fake: Fake, secrets: MemorySecretStore) -> Self {
        let fake = Arc::new(fake);
        let secrets = Arc::new(secrets);
        Self {
            providers: Providers::new(Services::new(
                secrets.clone(),
                fake.clone(),
                Arc::new(RecordingOpener::default()),
                parley_mcp::SearchPath::Process,
            )),
            settings: Settings::default(),
            fake,
            secrets,
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
            lists: vec![],
        }
    }

    fn update(&mut self, message: Message) -> Vec<Effect> {
        self.providers.update(message, &mut self.settings)
    }

    fn send(&mut self, message: Message) {
        let effects = self.update(message);
        self.run(effects);
    }

    fn run(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            if matches!(
                effect,
                Effect::ModelsListed(..) | Effect::ConnectionChanged(_)
            ) {
                self.lists.push(effect);
                continue;
            }
            let results = run(effect, self.providers.services.clone()).collect::<Vec<_>>();
            for message in self.runtime.block_on(results) {
                self.send(message);
            }
        }
    }

    fn form(&mut self, message: FormMessage) {
        self.send(Message::Form(message));
    }

    /// Opens the form for a new endpoint and types a key.
    fn add(&mut self, preset: PresetId, key: &str) {
        self.send(Message::Choose(preset));
        if !key.is_empty() {
            self.form(FormMessage::Key(Redacted::new(key.to_owned())));
        }
    }

    /// Adds an endpoint and returns its id.
    fn save(&mut self, preset: PresetId, key: &str) -> EndpointId {
        self.add(preset, key);
        self.form(FormMessage::Save);
        assert!(self.providers.form.is_none(), "{:?}", self.error());
        self.settings.endpoints.last().unwrap().id.clone()
    }

    fn error(&self) -> &FormError {
        let form = self.providers.form.as_ref().expect("no form");
        form.error.as_ref().expect("no error")
    }

    fn opened_form(&self) -> &Form {
        self.providers.form.as_ref().expect("no form")
    }

    fn stored(&self, id: &EndpointId) -> Option<String> {
        let key = self.secrets.get(id.as_str()).unwrap();
        key.map(|k| k.expose().clone())
    }
}

fn choices(form: &Form) -> Vec<String> {
    let options = form.choices.options();
    options.iter().map(ToString::to_string).collect()
}

#[test]
fn preset_fills_in_the_form() {
    let mut h = Harness::new(fake());
    for (preset, protocol, base_url) in [
        (
            PresetId::Gemini,
            Protocol::Gemini,
            "https://generativelanguage.googleapis.com/v1beta/",
        ),
        (PresetId::Ollama, Protocol::Ollama, "http://localhost:11434"),
    ] {
        h.add(preset, "");
        let endpoint = &h.opened_form().endpoint;
        assert_eq!(endpoint.protocol, protocol);
        assert_eq!(endpoint.base_url, base_url);
        assert_ne!(endpoint.name, "");
    }
}

#[test]
fn saved_key_is_only_in_the_keychain() {
    let mut h = Harness::new(fake());
    let id = h.save(PresetId::Groq, " sk-1\n");
    assert_eq!(h.stored(&id).as_deref(), Some("sk-1"));
    assert_eq!(h.providers.status(&id), Some(&Status::Verified));
    let endpoint = h.settings.endpoint(&id).unwrap();
    assert!(endpoint.needs_key);
    assert_eq!(endpoint.default_model.as_deref(), Some("m-1"));

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.toml");
    SettingsStore::new(file.clone()).save(&h.settings).unwrap();
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains("api.groq.com") && !text.contains("sk-1"));

    h.send(Message::Edit(id));
    let form = h.opened_form();
    assert!(form.key_stored);
    assert_eq!(form.key.expose(), "");
}

#[test]
fn messages_do_not_show_a_typed_key() {
    let key = Redacted::new("sk-1".to_owned());
    let message = Message::Form(FormMessage::Key(key.clone()));
    assert!(!format!("{message:?}").contains("sk-1"));
    let effect = Effect::StoreKey(1, "a".into(), key);
    assert!(!format!("{effect:?}").contains("sk-1"));
}

#[test]
fn custom_server_without_a_key() {
    let mut h = Harness::new(fake());
    h.add(PresetId::Custom, "");
    h.form(FormMessage::Save);
    assert!(h.error().text.contains("base URL"));
    h.form(FormMessage::Url("http://me:pw@localhost:1234/v1".into()));
    h.form(FormMessage::Save);
    assert!(h.error().text.contains("user name or password"));
    h.form(FormMessage::Url("http://localhost:1234/v1?key=pw".into()));
    h.form(FormMessage::Save);
    assert!(h.error().text.contains("? or #"));
    h.form(FormMessage::Url("http://localhost:1234/v1".into()));
    h.form(FormMessage::Save);
    let endpoint = &h.settings.endpoints[0];
    assert!(!endpoint.needs_key);
    assert_eq!(h.stored(&endpoint.id), None);
    let connected = h.fake.connected.lock().unwrap();
    assert_eq!(connected.last().unwrap().1, None);
}

#[test]
fn incomplete_form_is_not_sent() {
    let mut h = Harness::new(fake());
    h.add(PresetId::Gemini, "");
    h.form(FormMessage::Save);
    assert_eq!(h.error().text, "Enter an API key.");
    h.form(FormMessage::Name(" ".into()));
    h.form(FormMessage::Verify);
    assert_eq!(h.error().text, "Enter a name.");
    assert!(h.fake.connected.lock().unwrap().is_empty());
}

#[test]
fn no_keyring_blocks_saving() {
    let error = SecretError::Unavailable("no keyring".into());
    let mut h = Harness::with_secrets(fake(), MemorySecretStore::failing(error.clone()));
    h.add(PresetId::Groq, "sk-1");
    h.form(FormMessage::Save);
    assert_eq!(h.error().text, error.to_string());
    assert!(!h.error().can_save);
    assert_eq!(h.settings.endpoints, []);
    // The typed key stays for another try.
    assert_eq!(h.opened_form().key.expose(), "sk-1");
}

#[test]
fn endpoint_refers_to_its_key_before_it_is_stored() {
    let error = SecretError::Unavailable("no keyring".into());
    let mut h = Harness::with_secrets(fake(), MemorySecretStore::failing(error));
    let endpoint = Endpoint {
        base_url: "http://localhost:1234/v1".into(),
        needs_key: false,
        ..preset::info(PresetId::Custom).endpoint()
    };
    h.settings.save_endpoint(endpoint.clone());
    h.send(Message::Edit(endpoint.id.clone()));
    h.form(FormMessage::Key(Redacted::new("sk-1".to_owned())));
    h.form(FormMessage::Url("http://localhost:5678/v1".into()));
    h.form(FormMessage::Model(" m-1 ".into()));
    h.form(FormMessage::Verify);
    let store = h.update(Message::Form(FormMessage::Save));
    assert!(matches!(store[..], [Effect::StoreKey(..)]));
    let saved = &h.settings.endpoints[0];
    assert!(saved.needs_key && saved.base_url.contains("5678"));
    h.run(store);
    assert_eq!(h.settings.endpoints, [endpoint]);
}

#[test]
fn key_deleted_outside_parley() {
    let mut h = Harness::new(fake());
    let id = h.save(PresetId::Groq, "sk-1");
    h.secrets.delete(id.as_str()).unwrap();
    // The next run.
    h.providers = Providers::new(h.providers.services.clone());
    let effects = h.providers.refresh(&h.settings);
    assert_eq!(h.providers.status(&id), Some(&Status::Checking(1)));
    assert_eq!(h.providers.refresh(&h.settings), []);
    h.run(effects);
    assert_eq!(h.providers.status(&id), Some(&Status::KeyMissing));

    // A failed verification stays when Settings is opened again.
    let failed = Status::Failed("m".into());
    h.providers.statuses.insert(id.clone(), failed.clone());
    assert_eq!(h.providers.refresh(&h.settings), []);
    assert_eq!(h.providers.status(&id), Some(&failed));

    // Requests go without a key, which the protocol refuses.
    h.send(Message::Verify(id.clone()));
    assert_eq!(h.fake.connected.lock().unwrap().last().unwrap().1, None);
    assert_eq!(h.providers.status(&id), Some(&Status::KeyMissing));

    h.providers = Providers::new(h.providers.services.clone());
    h.secrets
        .set(id.as_str(), &Redacted::new("sk-2".to_owned()))
        .unwrap();
    let effects = h.providers.refresh(&h.settings);
    h.run(effects);
    assert_eq!(h.providers.status(&id), Some(&Status::KeyStored));
}

#[test]
fn verify_a_saved_endpoint() {
    let mut h = Harness::new(fake());
    let id = h.save(PresetId::Groq, "sk-1");
    let effects = h.update(Message::Verify(id.clone()));
    assert_eq!(h.providers.status(&id), Some(&Status::Checking(1)));
    // An older answer does not count.
    h.send(Message::StatusRead(id.clone(), 0, Status::KeyMissing));
    assert_eq!(h.providers.status(&id), Some(&Status::Checking(1)));
    h.run(effects);
    assert_eq!(h.providers.status(&id), Some(&Status::Verified));
    let connected = h.fake.connected.lock().unwrap();
    assert_eq!(connected.last().unwrap().1.as_deref(), Some("sk-1"));
}

#[test]
fn refused_credentials_block_saving() {
    for kind in [
        ErrorKind::Auth,
        ErrorKind::Permission,
        ErrorKind::Quota(Quota::Balance),
    ] {
        let mut h = Harness::new(Fake {
            verify: Err(ProviderError {
                status: Some(400),
                ..ProviderError::from(kind.clone()).with_message("API key not valid.")
            }),
            ..fake()
        });
        h.add(PresetId::Gemini, "sk-1");
        h.form(FormMessage::Save);
        assert!(!h.error().can_save, "{kind:?}");
        assert_eq!(h.error().detail.as_deref(), Some("API key not valid."));
        if kind == ErrorKind::Auth {
            assert!(h.error().text.starts_with("Gemini rejected the API key"));
        }
        assert_eq!(h.settings.endpoints, []);
        let id = h.opened_form().endpoint.id.clone();
        assert_eq!(h.stored(&id), None);
    }
}

#[test]
fn unreachable_server_can_be_saved_anyway() {
    let mut h = Harness::new(Fake {
        verify: Err(ErrorKind::Network(NetworkError::Connect).into()),
        ..fake()
    });
    h.add(PresetId::Ollama, "");
    h.form(FormMessage::Save);
    assert_eq!(
        h.error().text,
        "Cannot reach Ollama at http://localhost:11434. Is Ollama running?"
    );
    assert!(h.error().can_save);
    assert_eq!(h.settings.endpoints, []);
    h.form(FormMessage::SaveAnyway);
    let id = &h.settings.endpoints[0].id;
    assert_eq!(h.providers.status(id), None);
    assert!(h.providers.form.is_none());
}

#[test]
fn saving_passes_on_the_model_list() {
    let mut h = Harness::new(fake());
    let id = h.save(PresetId::Groq, "sk-1");
    let listed = || Effect::ModelsListed(id.clone(), vec![model("m-1"), model("m-2")]);
    let changed = || Effect::ConnectionChanged(id.clone());
    assert_eq!(std::mem::take(&mut h.lists), [listed()]);

    // Another name does not change the models.
    h.send(Message::Edit(id.clone()));
    h.form(FormMessage::Name("Other".into()));
    h.form(FormMessage::SaveAnyway);
    assert_eq!(h.settings.endpoints[0].name, "Other");
    assert_eq!(h.lists, []);

    h.send(Message::Edit(id.clone()));
    h.form(FormMessage::Url("http://localhost:1".into()));
    h.form(FormMessage::SaveAnyway);
    assert_eq!(std::mem::take(&mut h.lists), [changed()]);

    h.send(Message::Edit(id.clone()));
    h.form(FormMessage::Key(Redacted::new("sk-2".to_owned())));
    h.form(FormMessage::Save);
    assert_eq!(std::mem::take(&mut h.lists), [listed()]);

    // At once: the form may be cancelled.
    h.send(Message::Edit(id.clone()));
    h.form(FormMessage::RemoveKey);
    assert_eq!(h.lists, [changed()]);
}

#[test]
fn openrouter_needs_a_chosen_model_and_filters_free_ones() {
    let free = "meta-llama/llama-3.3-70b-instruct:free";
    let mut h = Harness::new(Fake {
        models: Ok(vec![model(free), model("x/paid")]),
        ..fake()
    });
    h.add(PresetId::OpenRouter, "sk-1");
    h.form(FormMessage::Save);
    assert_eq!(h.error().text, "Choose a default model.");
    assert_eq!(h.settings.endpoints, []);
    let badge = format!("{free} · Free");
    assert_eq!(choices(h.opened_form()), std::slice::from_ref(&badge));

    h.form(FormMessage::FreeOnly(false));
    assert_eq!(choices(h.opened_form()), [&badge, "x/paid"]);

    let id = h.opened_form().choices.options()[0].id.clone();
    h.form(FormMessage::Model(id));
    assert_eq!(h.opened_form().error, None);
    // Verified already.
    h.form(FormMessage::Save);
    assert_eq!(h.fake.connected.lock().unwrap().len(), 1);
    let model = h.settings.endpoints[0].default_model.as_deref();
    assert_eq!(model, Some(free));
}

#[test]
fn anthropic_endpoint_is_added_with_a_chosen_model() {
    let mut h = Harness::new(Fake {
        models: Ok(vec![model("claude-opus-5-6"), model("claude-haiku-5-5")]),
        ..fake()
    });
    h.add(PresetId::Anthropic, "sk-1");
    // Every model costs something.
    h.form(FormMessage::Save);
    assert_eq!(h.error().text, "Choose a default model.");
    assert_eq!(
        choices(h.opened_form()),
        ["claude-opus-5-6", "claude-haiku-5-5"]
    );
    h.form(FormMessage::Model("claude-haiku-5-5".into()));
    h.form(FormMessage::Save);
    assert!(h.providers.form.is_none(), "{:?}", h.error());
    let endpoint = &h.settings.endpoints[0];
    assert_eq!(endpoint.protocol, Protocol::Anthropic);
    assert_eq!(endpoint.base_url, "https://api.anthropic.com");
    assert_eq!(endpoint.default_model.as_deref(), Some("claude-haiku-5-5"));
    assert!(endpoint.needs_key);
    assert_eq!(h.stored(&endpoint.id).as_deref(), Some("sk-1"));
}

#[test]
fn gemini_default_model_is_preselected() {
    let mut h = Harness::new(Fake {
        models: Ok(vec![
            model("gemini-3.8-flash"),
            model("gemini-3.5-flash-lite"),
        ]),
        ..fake()
    });
    h.add(PresetId::Gemini, "sk-1");
    h.form(FormMessage::Verify);
    let form = h.opened_form();
    assert!(form.verified && form.error.is_none());
    let model = form.endpoint.default_model.as_deref();
    assert_eq!(model, Some("gemini-3.5-flash-lite"));
    assert_eq!(h.settings.endpoints, []);
}

#[test]
fn model_that_is_gone_is_replaced() {
    let mut h = Harness::new(fake());
    h.add(PresetId::Groq, "sk-1");
    h.form(FormMessage::Model("x".into()));
    h.form(FormMessage::Model(String::new()));
    h.form(FormMessage::Verify);
    h.providers
        .form
        .as_mut()
        .unwrap()
        .set_models(vec![model("m-3")]);
    let form = h.opened_form();
    assert_eq!(form.endpoint.default_model.as_deref(), Some("m-3"));
    // One picked by the user is not replaced silently.
    h.form(FormMessage::Model("m-3".into()));
    h.form(FormMessage::Url("http://other".into()));
    h.form(FormMessage::Save);
    assert_eq!(h.error().text, "Groq does not list the model m-3.");
    // A typed one stays.
    h.form(FormMessage::Model("unlisted".into()));
    h.form(FormMessage::Verify);
    h.form(FormMessage::Save);
    let saved = &h.settings.endpoints[0];
    assert_eq!(saved.default_model.as_deref(), Some("unlisted"));

    // Not without the user for a saved endpoint.
    h.settings.endpoints[0].default_model = Some("m-0".into());
    h.send(Message::Edit(h.settings.endpoints[0].id.clone()));
    h.form(FormMessage::Save);
    assert_eq!(h.error().text, "Groq does not list the model m-0.");
    h.form(FormMessage::SaveAnyway);
    assert!(h.providers.form.is_none());
}

#[test]
fn another_server_has_other_models() {
    let mut h = Harness::new(fake());
    h.add(PresetId::Ollama, "");
    h.form(FormMessage::Verify);
    assert_eq!(h.opened_form().choices.options().len(), 2);
    h.form(FormMessage::Url("http://other:11434".into()));
    let form = h.opened_form();
    assert_eq!(form.endpoint.default_model, None);
    assert_eq!(form.choices.options().len(), 0);
}

#[test]
fn ollama_model_without_its_tag_is_listed() {
    let mut h = Harness::new(Fake {
        models: Ok(vec![model("qwen3:8b"), model("llama3.2:latest")]),
        ..fake()
    });
    h.save(PresetId::Ollama, "");
    h.settings.endpoints[0].default_model = Some("llama3.2".into());
    h.send(Message::Edit(h.settings.endpoints[0].id.clone()));
    h.form(FormMessage::Save);
    assert!(h.providers.form.is_none());
}

#[test]
fn model_id_can_be_typed_without_a_list() {
    let mut h = Harness::new(Fake {
        models: Ok(vec![]),
        ..fake()
    });
    h.add(PresetId::Custom, "");
    h.form(FormMessage::Url("http://localhost:1234/v1".into()));
    h.form(FormMessage::Save);
    assert!(h.error().can_save);
    h.form(FormMessage::Model("local ".into()));
    h.form(FormMessage::Save);
    // Verified again, now with the model.
    let connected = h.fake.connected.lock().unwrap();
    assert_eq!(connected.len(), 2);
    let model = connected[1].0.default_model.as_deref();
    assert_eq!(model, Some("local"));
    let saved = h.settings.endpoints[0].default_model.as_deref();
    assert_eq!(saved, Some("local"));
}

#[test]
fn unreadable_model_list_is_reported() {
    let mut h = Harness::new(Fake {
        models: Err(ErrorKind::Protocol.into()),
        ..fake()
    });
    h.add(PresetId::Custom, "");
    h.form(FormMessage::Url("http://localhost:1234".into()));
    h.form(FormMessage::Verify);
    assert!(!h.opened_form().verified);
    assert!(h.error().text.contains("does not understand"));
    assert!(h.error().can_save);
}

#[test]
fn key_changes_make_running_checks_outdated() {
    let mut h = Harness::new(Fake {
        sign_in: vec![SignInEvent::Finished(Ok(Redacted::new("sk-2".to_owned())))],
        ..fake()
    });
    h.add(PresetId::OpenRouter, "sk-1");
    h.form(FormMessage::Model("m-1".into()));
    h.form(FormMessage::Save);
    let id = h.settings.endpoints[0].id.clone();
    let verify = h.update(Message::Verify(id.clone()));
    h.send(Message::Edit(id.clone()));
    let remove = h.update(Message::Form(FormMessage::RemoveKey));
    // The answer about the key is awaited.
    assert_eq!(h.update(Message::Form(FormMessage::Cancel)), []);
    assert!(h.providers.form.is_some());
    h.run(remove);
    h.run(verify);
    assert_eq!(h.providers.status(&id), Some(&Status::KeyMissing));

    // A sign-in counts even if the form is cancelled.
    h.form(FormMessage::SignIn);
    h.form(FormMessage::Cancel);
    assert_eq!(h.providers.status(&id), Some(&Status::KeyStored));
    assert_eq!(h.stored(&id).as_deref(), Some("sk-2"));
}

#[test]
fn changes_need_a_new_verification() {
    let mut h = Harness::new(fake());
    h.add(PresetId::Groq, "sk-1");
    for change in [
        FormMessage::Url("https://proxy.example/v1".into()),
        FormMessage::Key(Redacted::new("sk-2".to_owned())),
    ] {
        h.form(FormMessage::Verify);
        assert!(h.opened_form().verified);
        h.form(change);
        assert!(!h.opened_form().verified);
    }
}

#[test]
fn sign_in_stores_the_key_and_verifies() {
    let mut h = Harness::new(Fake {
        sign_in: vec![SignInEvent::Finished(Ok(Redacted::new("sk-1".to_owned())))],
        ..fake()
    });
    h.add(PresetId::OpenRouter, "");
    h.form(FormMessage::Name(" ".into()));
    h.form(FormMessage::SignIn);
    assert_eq!(h.error().text, "Enter a name.");
    assert_eq!(h.settings.endpoints, []);
    h.form(FormMessage::Name("Router ".into()));
    h.form(FormMessage::SignIn);
    assert_eq!(h.settings.endpoints[0].name, "Router");
    let form = h.opened_form();
    let id = form.endpoint.id.clone();
    assert!(form.key_stored && form.verified && form.busy.is_none());
    assert_eq!(h.stored(&id).as_deref(), Some("sk-1"));
    let connected = h.fake.connected.lock().unwrap().clone();
    assert_eq!(connected.last().unwrap().1.as_deref(), Some("sk-1"));
    let changed = Effect::ConnectionChanged(id.clone());
    assert_eq!(h.lists, [changed]);
    // A quit now keeps the endpoint of the key.
    assert!(h.settings.endpoint(&id).unwrap().needs_key);

    // Giving up the new endpoint leaves nothing behind.
    h.form(FormMessage::Cancel);
    assert_eq!(h.stored(&id), None);
    assert_eq!(h.settings, Settings::default());
    assert_eq!(h.providers.status(&id), None);
}

#[test]
fn sign_in_failures() {
    let url = "https://openrouter.ai/auth?x";
    let mut h = Harness::new(Fake {
        sign_in: vec![SignInEvent::Waiting(url.into())],
        ..fake()
    });
    h.add(PresetId::OpenRouter, "");
    h.form(FormMessage::SignIn);
    let waiting = Busy::SigningIn {
        url: Some(url.into()),
    };
    assert_eq!(h.opened_form().busy, Some(waiting));
    assert_eq!(
        h.update(Message::Copy(url.into())),
        [Effect::Copy(url.into())]
    );
    h.form(FormMessage::CancelSignIn);
    assert_eq!(h.opened_form().busy, None);

    let mut h = Harness::new(Fake {
        sign_in: vec![SignInEvent::Finished(Err("Sign-in timed out.".into()))],
        ..fake()
    });
    h.add(PresetId::OpenRouter, "");
    h.form(FormMessage::SignIn);
    assert_eq!(h.error().text, "Sign-in timed out.");
}

#[test]
fn late_results_are_ignored() {
    let mut h = Harness::new(fake());
    h.add(PresetId::OpenRouter, "");
    let [Effect::SignIn(operation)] = h.update(Message::Form(FormMessage::SignIn))[..] else {
        panic!("no sign-in");
    };
    h.form(FormMessage::CancelSignIn);
    let key = Redacted::new("sk-1".to_owned());
    let finished = FormResult::SignIn(SignInEvent::Finished(Ok(key)));
    assert_eq!(h.update(Message::FormResult(operation, finished)), []);

    // Too late to cancel: the key is being stored.
    let [Effect::SignIn(operation)] = h.update(Message::Form(FormMessage::SignIn))[..] else {
        panic!("no sign-in");
    };
    let key = Redacted::new("sk-0".to_owned());
    let finished = FormResult::SignIn(SignInEvent::Finished(Ok(key)));
    let store = h.update(Message::FormResult(operation, finished));
    h.form(FormMessage::CancelSignIn);
    h.run(store);
    assert!(h.opened_form().key_stored);

    h.form(FormMessage::Key(Redacted::new("sk-1".to_owned())));
    let check = h.update(Message::Form(FormMessage::Verify));
    h.form(FormMessage::Cancel);
    h.add(PresetId::Groq, "sk-2");
    h.run(check);
    assert!(!h.opened_form().verified);
}

#[test]
fn no_key_is_stored_after_quit() {
    let mut h = Harness::new(fake());
    h.add(PresetId::Groq, "sk-1");
    let id = h.opened_form().endpoint.id.clone();
    let check = h.update(Message::Form(FormMessage::Save));
    h.providers.stop();
    h.run(check);
    assert_eq!(h.stored(&id), None);
}

#[test]
fn storing_a_key_cannot_be_cancelled() {
    let mut h = Harness::new(fake());
    h.add(PresetId::Groq, "sk-1");
    h.form(FormMessage::Verify);
    let store = h.update(Message::Form(FormMessage::Save));
    assert_eq!(h.update(Message::Form(FormMessage::Cancel)), []);
    h.run(store);
    assert_eq!(h.settings.endpoints.len(), 1);
}

#[test]
fn replace_and_remove_a_key() {
    let mut h = Harness::new(fake());
    let id = h.save(PresetId::Groq, "sk-1");
    h.send(Message::Edit(id.clone()));
    h.form(FormMessage::Key(Redacted::new("sk-2".to_owned())));
    h.form(FormMessage::Save);
    assert_eq!(h.stored(&id).as_deref(), Some("sk-2"));

    h.send(Message::Edit(id.clone()));
    h.form(FormMessage::RemoveKey);
    assert_eq!(h.stored(&id), None);
    h.form(FormMessage::Cancel);
    assert_eq!(h.providers.status(&id), Some(&Status::KeyMissing));
    h.send(Message::Edit(id));
    assert!(!h.opened_form().key_stored);

    // A Custom endpoint works without one.
    h.form(FormMessage::Cancel);
    h.add(PresetId::Custom, "sk-1");
    h.form(FormMessage::Url("http://localhost:1234/v1".into()));
    h.form(FormMessage::Save);
    assert!(h.settings.endpoints[1].needs_key);
    let id = h.settings.endpoints[1].id.clone();
    h.send(Message::Edit(id));
    let remove = h.update(Message::Form(FormMessage::RemoveKey));
    assert!(!h.settings.endpoints[1].needs_key);
    let failed = FormResult::KeyRemoved(Err("locked".into()));
    let operation = h.providers.operation;
    h.send(Message::FormResult(operation, failed));
    assert!(h.settings.endpoints[1].needs_key);
    h.form(FormMessage::RemoveKey);
    h.run(remove);
    assert!(!h.settings.endpoints[1].needs_key);

    // A key left behind goes with the endpoint.
    h.form(FormMessage::Cancel);
    let id = h.settings.endpoints[1].id.clone();
    let left = Redacted::new("sk-1".to_owned());
    h.secrets.set(id.as_str(), &left).unwrap();
    h.send(Message::Remove(id.clone()));
    h.send(Message::ConfirmRemove);
    assert_eq!(h.stored(&id), None);
}

#[test]
fn default_endpoint_and_removal() {
    let mut h = Harness::new(fake());
    let first = h.save(PresetId::Groq, "sk-1");
    let second = h.save(PresetId::Ollama, "");
    assert_eq!(h.settings.default_endpoint, Some(first.clone()));
    h.send(Message::MakeDefault(second.clone()));
    assert_eq!(h.settings.default_endpoint, Some(second.clone()));
    h.send(Message::MakeDefault(first.clone()));

    h.send(Message::Remove(first.clone()));
    h.send(Message::CancelRemove);
    h.send(Message::ConfirmRemove);
    assert_eq!(h.settings.endpoints.len(), 2);

    h.send(Message::Remove(first.clone()));
    h.send(Message::ConfirmRemove);
    assert_eq!(h.stored(&first), None);
    assert_eq!(h.settings.default_endpoint, Some(second));
    assert_eq!(h.settings.endpoints.len(), 1);
    assert_eq!(h.providers.error, None);
}

#[test]
fn failed_key_deletion_is_reported_if_there_was_a_key() {
    let error = SecretError::Other("locked".into());
    let mut h = Harness::with_secrets(fake(), MemorySecretStore::failing(error));
    let endpoint = preset::info(PresetId::Groq).endpoint();
    h.settings.save_endpoint(endpoint.clone());
    h.send(Message::Remove(endpoint.id));
    h.send(Message::ConfirmRemove);
    assert_eq!(h.settings.endpoints, []);
    let error = h.providers.error.clone().unwrap();
    assert!(error.starts_with("The API key of Groq was not deleted."));

    h.providers.error = None;
    let keyless = preset::info(PresetId::Custom).endpoint();
    h.settings.save_endpoint(Endpoint {
        needs_key: false,
        ..keyless.clone()
    });
    h.send(Message::Remove(keyless.id));
    h.send(Message::ConfirmRemove);
    assert_eq!(h.providers.error, None);
}

#[test]
fn links_open_in_the_browser() {
    let mut h = Harness::new(fake());
    let opener = Arc::new(RecordingOpener {
        fails: true,
        ..RecordingOpener::default()
    });
    h.providers.services.opener = opener.clone();
    h.send(Message::OpenUrl("https://example.com".into()));
    assert_eq!(*opener.opened.lock().unwrap(), ["https://example.com"]);
    assert!(h.providers.error.unwrap().contains("https://example.com"));
}
