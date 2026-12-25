//! Settings → Providers: endpoints, their keys and status.
//!
//! [`Providers::update`] is pure and returns [`Effect`]s; [`Providers::perform`] runs them.

pub mod form;

use std::collections::HashMap;

use futures::StreamExt;
use futures::stream::{self, BoxStream};
use iced::Task;
use parley_core::Redacted;
use parley_core::endpoint::{Endpoint, EndpointId, PresetId};
use parley_core::llm::{ApiKey, EndpointContext, ErrorKind, ModelInfo, ProviderError};
use parley_core::settings::Settings;
use parley_providers::preset::{self, KeyRequirement};

use crate::services::{Services, SignInEvent};
use form::{Busy, Form, FormError};

#[derive(Debug, Clone)]
pub enum Message {
    /// Show the presets.
    Add,
    CancelAdd,
    Choose(PresetId),
    Edit(EndpointId),
    MakeDefault(EndpointId),
    Verify(EndpointId),
    Remove(EndpointId),
    ConfirmRemove,
    CancelRemove,
    OpenUrl(String),
    Copy(String),
    Form(FormMessage),

    // Results of effects
    /// Answer to the check with this number.
    StatusRead(EndpointId, u64, Status),
    /// Something that is not tied to a form failed.
    Failed(String),
    /// For the form that was open as this number.
    FormResult(u64, FormResult),
}

#[derive(Debug, Clone)]
pub enum FormMessage {
    Name(String),
    Url(String),
    Key(Redacted<String>),
    Model(String),
    FreeOnly(bool),
    Verify,
    Save,
    SaveAnyway,
    RemoveKey,
    SignIn,
    CancelSignIn,
    Cancel,
}

#[derive(Debug, Clone)]
pub enum FormResult {
    Checked(Result<Vec<ModelInfo>, FormError>),
    KeyStored(Result<(), String>),
    KeyRemoved(Result<(), String>),
    SignIn(SignInEvent),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    ReadKey(u64, EndpointId),
    /// Verify a saved endpoint.
    Verify(u64, Box<Endpoint>),
    /// Verify the form's endpoint with the typed or stored key, then list its
    /// models.
    Check(u64, Box<Endpoint>, Option<ApiKey>),
    StoreKey(u64, EndpointId, ApiKey),
    RemoveKey(u64, EndpointId),
    /// The endpoint with this name is gone. None if it should have no key: a
    /// failure is only logged.
    DeleteKey(EndpointId, Option<String>),
    SignIn(u64),
    /// The endpoint was saved and has these models. Performed by the app.
    ModelsListed(EndpointId, Vec<ModelInfo>),
    /// The endpoint was saved with another URL or key, whose models are not
    /// known. Performed by the app.
    ConnectionChanged(EndpointId),
    OpenUrl(String),
    Copy(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The keychain is being read, or a request is running. Any other status set
    /// meanwhile makes its answer outdated.
    Checking(u64),
    KeyMissing,
    KeyStored,
    Verified,
    Failed(String),
    /// The keychain could not be read.
    KeyUnreadable(String),
}

/// State of the section.
pub struct Providers {
    services: Services,
    /// None for an endpoint without a key that was not verified yet.
    statuses: HashMap<EndpointId, Status>,
    pub adding: bool,
    pub form: Option<Form>,
    /// Counts operations of forms; an outdated result is ignored.
    operation: u64,
    /// Counts [`Status::Checking`].
    checks: u64,
    /// Asks for confirmation.
    pub removing: Option<EndpointId>,
    pub error: Option<String>,
    /// The browser sign-in; dropping it cancels.
    sign_in: Option<iced::task::Handle>,
}

impl Providers {
    pub fn new(services: Services) -> Self {
        Self {
            services,
            statuses: HashMap::new(),
            adding: false,
            form: None,
            operation: 0,
            checks: 0,
            removing: None,
            error: None,
            sign_in: None,
        }
    }

    pub fn status(&self, id: &EndpointId) -> Option<&Status> {
        self.statuses.get(id)
    }

    /// Settings was opened: look for the keys not seen yet this run.
    pub fn refresh(&mut self, settings: &Settings) -> Vec<Effect> {
        let mut effects = Vec::new();
        for endpoint in settings.endpoints.iter().filter(|e| e.needs_key) {
            let known = matches!(
                self.statuses.get(&endpoint.id),
                Some(
                    Status::Checking(_) | Status::KeyStored | Status::Verified | Status::Failed(_)
                )
            );
            if !known {
                let check = self.start_check(&endpoint.id);
                effects.push(Effect::ReadKey(check, endpoint.id.clone()));
            }
        }
        effects
    }

    /// Quit: what the form is doing ends, except for a running keychain change.
    /// Its results could no longer be saved.
    pub fn stop(&mut self) {
        self.sign_in = None;
        self.operation += 1;
    }

    fn start_check(&mut self, id: &EndpointId) -> u64 {
        self.checks += 1;
        self.statuses
            .insert(id.clone(), Status::Checking(self.checks));
        self.checks
    }

    /// Changes `settings` if endpoints change; the caller saves it.
    pub fn update(&mut self, message: Message, settings: &mut Settings) -> Vec<Effect> {
        match message {
            Message::Add => {
                self.error = None;
                self.adding = true;
            }
            Message::CancelAdd => self.adding = false,
            Message::Choose(id) => {
                self.adding = false;
                self.form = Some(Form::new(preset::info(id).endpoint(), true, false));
            }
            Message::Edit(id) => {
                if let Some(endpoint) = settings.endpoint(&id) {
                    self.error = None;
                    let key_stored =
                        endpoint.needs_key && self.status(&id) != Some(&Status::KeyMissing);
                    self.form = Some(Form::new(endpoint.clone(), false, key_stored));
                }
            }
            Message::MakeDefault(id) => settings.default_endpoint = Some(id),
            Message::Verify(id) => {
                if let Some(endpoint) = settings.endpoint(&id) {
                    let check = self.start_check(&id);
                    return vec![Effect::Verify(check, Box::new(endpoint.clone()))];
                }
            }
            Message::Remove(id) => self.removing = Some(id),
            Message::CancelRemove => self.removing = None,
            Message::ConfirmRemove => return self.remove(settings),
            Message::OpenUrl(url) => return vec![Effect::OpenUrl(url)],
            Message::Copy(text) => return vec![Effect::Copy(text)],
            Message::Form(message) => return self.update_form(message, settings),
            Message::StatusRead(id, check, status) => {
                // Ignored if the endpoint or its key changed meanwhile.
                if self.status(&id) == Some(&Status::Checking(check)) {
                    if let Some(form) = self.form.as_mut().filter(|f| f.endpoint.id == id) {
                        form.key_stored &= status != Status::KeyMissing;
                    }
                    self.statuses.insert(id, status);
                }
            }
            Message::Failed(error) => self.error = Some(error),
            Message::FormResult(operation, result) => {
                if operation == self.operation {
                    return self.form_result(result, settings);
                }
            }
        }
        vec![]
    }

    /// Its default model was chosen elsewhere. An open form would save the old
    /// one again.
    pub fn default_model_changed(&mut self, endpoint: &Endpoint) {
        let form = self.form.as_mut();
        if let Some(form) = form.filter(|form| form.endpoint.id == endpoint.id) {
            form.set_model(endpoint.default_model.as_deref().unwrap_or_default());
            if let Some(before) = &mut form.before_key {
                before.default_model.clone_from(&endpoint.default_model);
            }
        }
    }

    fn remove(&mut self, settings: &mut Settings) -> Vec<Effect> {
        let removed = self
            .removing
            .take()
            .and_then(|id| settings.endpoint(&id).cloned());
        let Some(endpoint) = removed else {
            return vec![];
        };
        self.error = None;
        self.statuses.remove(&endpoint.id);
        settings.remove_endpoint(&endpoint.id);
        // Even if it needs none: a deletion may have failed during a quit.
        if preset::info(endpoint.preset).key == KeyRequirement::None {
            vec![]
        } else {
            let name = endpoint.needs_key.then_some(endpoint.name);
            vec![Effect::DeleteKey(endpoint.id, name)]
        }
    }

    fn update_form(&mut self, message: FormMessage, settings: &mut Settings) -> Vec<Effect> {
        let Some(form) = &mut self.form else {
            return vec![];
        };
        match message {
            FormMessage::Name(name) => form.endpoint.name = name,
            FormMessage::Url(url) => form.set_url(url),
            FormMessage::Key(key) => {
                form.key = key;
                form.touch();
            }
            FormMessage::Model(id) => form.set_model(&id),
            FormMessage::FreeOnly(free_only) => form.set_free_only(free_only),
            FormMessage::Verify => return self.check(false),
            FormMessage::Save if form.verified => return self.save(false, settings),
            FormMessage::Save => return self.check(true),
            FormMessage::SaveAnyway => return self.save(true, settings),
            FormMessage::RemoveKey => {
                let id = form.endpoint.id.clone();
                form.before_key = settings.endpoint(&id).cloned();
                // First, as in `store_key`: a quit waits only for the keychain.
                if form.preset().key == KeyRequirement::Optional
                    && let Some(saved) = settings.endpoint_mut(&id)
                {
                    saved.needs_key = false;
                }
                return vec![Effect::RemoveKey(self.start(Busy::RemovingKey), id)];
            }
            FormMessage::SignIn => {
                form.error = form.validated_without_key().err();
                if form.error.is_some() {
                    return vec![];
                }
                return vec![Effect::SignIn(self.start(Busy::SigningIn { url: None }))];
            }
            // Not once the key is being stored.
            FormMessage::CancelSignIn if matches!(form.busy, Some(Busy::SigningIn { .. })) => {
                form.busy = None;
                self.sign_in = None;
                self.operation += 1;
            }
            FormMessage::CancelSignIn => {}
            FormMessage::Cancel => return self.cancel(settings),
        }
        vec![]
    }

    /// Marks the form as busy; the number identifies the result.
    fn start(&mut self, busy: Busy) -> u64 {
        if let Some(form) = &mut self.form {
            form.busy = Some(busy);
        }
        self.operation += 1;
        self.operation
    }

    /// Stores a key; with `then_save` the form's endpoint is complete. The
    /// endpoint is saved first: a quit must not leave a key without it.
    fn store_key(
        &mut self,
        key: ApiKey,
        then_save: Option<Endpoint>,
        settings: &mut Settings,
    ) -> Vec<Effect> {
        let Some(form) = &mut self.form else {
            return vec![];
        };
        let id = form.endpoint.id.clone();
        let busy = Busy::StoringKey {
            then_save: then_save.is_some(),
        };
        form.before_key = settings.endpoint(&id).cloned();
        let endpoint = then_save
            .or_else(|| form.before_key.clone())
            .or_else(|| form.validated_without_key().ok())
            .unwrap_or_else(|| form.endpoint.clone());
        settings.save_endpoint(Endpoint {
            needs_key: true,
            ..endpoint
        });
        vec![Effect::StoreKey(self.start(busy), id, key)]
    }

    /// Closes the form. After a sign-in a new endpoint is already saved with its
    /// key: remove both.
    fn cancel(&mut self, settings: &mut Settings) -> Vec<Effect> {
        if self.form.as_ref().is_none_or(|form| !form.can_cancel()) {
            return vec![];
        }
        self.sign_in = None;
        self.operation += 1;
        match self.form.take() {
            Some(form) if form.is_new => {
                self.statuses.remove(&form.endpoint.id);
                settings.remove_endpoint(&form.endpoint.id);
                if form.key_stored {
                    vec![Effect::DeleteKey(
                        form.endpoint.id,
                        Some(form.endpoint.name),
                    )]
                } else {
                    vec![]
                }
            }
            _ => vec![],
        }
    }

    fn check(&mut self, then_save: bool) -> Vec<Effect> {
        let Some(form) = &mut self.form else {
            return vec![];
        };
        form.touch();
        match form.validated() {
            Ok(endpoint) => {
                let key = form.typed_key();
                let operation = self.start(Busy::Verifying { then_save });
                vec![Effect::Check(operation, Box::new(endpoint), key)]
            }
            Err(error) => {
                form.error = Some(error);
                vec![]
            }
        }
    }

    /// Stores a typed key, then the endpoint. `anyway`: not verified, or
    /// without a model.
    fn save(&mut self, anyway: bool, settings: &mut Settings) -> Vec<Effect> {
        let Some(form) = &mut self.form else {
            return vec![];
        };
        let endpoint = match form.validated() {
            Ok(endpoint) if anyway => endpoint,
            Ok(endpoint) if endpoint.default_model.is_some() && !form.model_is_gone() => endpoint,
            Ok(endpoint) => {
                let text = match endpoint.default_model {
                    Some(model) => format!("{} does not list the model {model}.", endpoint.name),
                    None => "Choose a default model.".to_owned(),
                };
                form.error = Some(FormError {
                    can_save: true,
                    ..FormError::new(text)
                });
                return vec![];
            }
            Err(error) => {
                form.error = Some(error);
                return vec![];
            }
        };
        if let Some(key) = form.typed_key() {
            return self.store_key(key, Some(endpoint), settings);
        }
        let status = if form.verified {
            Some(Status::Verified)
        } else {
            endpoint.needs_key.then_some(Status::KeyStored)
        };
        match status {
            Some(status) => self.statuses.insert(endpoint.id.clone(), status),
            None => self.statuses.remove(&endpoint.id),
        };
        let id = endpoint.id.clone();
        let effect = if form.verified {
            Some(Effect::ModelsListed(id, form.take_models()))
        } else {
            let old = settings.endpoint(&id);
            let is_other = old.is_none_or(|old| old.base_url != endpoint.base_url);
            (is_other || form.key_changed).then_some(Effect::ConnectionChanged(id))
        };
        self.form = None;
        settings.save_endpoint(endpoint);
        effect.into_iter().collect()
    }

    fn form_result(&mut self, result: FormResult, settings: &mut Settings) -> Vec<Effect> {
        let Some(form) = &mut self.form else {
            return vec![];
        };
        let busy = form.busy.take();
        match result {
            FormResult::Checked(Ok(models)) => {
                form.verified = true;
                form.set_models(models);
                if busy == Some(Busy::Verifying { then_save: true }) {
                    return self.save(false, settings);
                }
            }
            FormResult::Checked(Err(error)) => form.error = Some(error),
            FormResult::KeyStored(Ok(())) => {
                form.key = Redacted::default();
                form.key_stored = true;
                form.key_changed = true;
                let id = form.endpoint.id.clone();
                self.statuses
                    .insert(form.endpoint.id.clone(), Status::KeyStored);
                if busy == Some(Busy::StoringKey { then_save: true }) {
                    // Everything else was checked before the key was stored.
                    return self.save(true, settings);
                }
                // The form may be cancelled.
                let mut effects = vec![Effect::ConnectionChanged(id)];
                effects.extend(self.check(false));
                return effects;
            }
            FormResult::KeyRemoved(Ok(())) => {
                form.key_stored = false;
                form.touch();
                // At once: the key is gone even if the form is cancelled.
                let requirement = form.preset().key;
                if let Some(saved) = settings.endpoint_mut(&form.endpoint.id) {
                    if requirement == KeyRequirement::Optional {
                        self.statuses.remove(&saved.id);
                    } else {
                        self.statuses.insert(saved.id.clone(), Status::KeyMissing);
                    }
                    return vec![Effect::ConnectionChanged(saved.id.clone())];
                }
            }
            FormResult::KeyStored(Err(error)) => {
                match form.before_key.take() {
                    Some(endpoint) => settings.save_endpoint(endpoint),
                    None => settings.remove_endpoint(&form.endpoint.id),
                }
                form.error = Some(FormError::new(error));
            }
            FormResult::KeyRemoved(Err(error)) => {
                if let Some(endpoint) = form.before_key.take() {
                    settings.save_endpoint(endpoint);
                }
                form.error = Some(FormError::new(error));
            }
            FormResult::SignIn(SignInEvent::Finished(Ok(key))) => {
                self.sign_in = None;
                return self.store_key(key, None, settings);
            }
            FormResult::SignIn(SignInEvent::Finished(Err(error))) => {
                self.sign_in = None;
                form.error = Some(FormError::new(error));
            }
            FormResult::SignIn(SignInEvent::Waiting(url)) => {
                form.busy = Some(Busy::SigningIn { url: Some(url) });
            }
        }
        vec![]
    }

    pub fn perform(&mut self, effect: Effect) -> Task<Message> {
        if let Effect::Copy(text) = effect {
            return iced::clipboard::write(text);
        }
        let is_sign_in = matches!(effect, Effect::SignIn(_));
        let task = Task::stream(run(effect, self.services.clone()));
        if !is_sign_in {
            return task;
        }
        let (task, handle) = task.abortable();
        self.sign_in = Some(handle.abort_on_drop());
        task
    }
}

/// Performs an effect and reports its results.
fn run(effect: Effect, services: Services) -> BoxStream<'static, Message> {
    if let Effect::SignIn(operation) = effect {
        return services
            .backend
            .sign_in()
            .map(move |event| Message::FormResult(operation, FormResult::SignIn(event)))
            .boxed();
    }
    stream::once(run_once(effect, services))
        .filter_map(std::future::ready)
        .boxed()
}

async fn run_once(effect: Effect, services: Services) -> Option<Message> {
    let text = |e: parley_platform::secrets::SecretError| e.to_string();
    Some(match effect {
        Effect::ReadKey(check, id) => {
            let account = id.clone();
            let key = services.with_secrets(move |s| s.get(account.as_str()));
            let status = match key.await {
                Ok(Some(_)) => Status::KeyStored,
                Ok(None) => Status::KeyMissing,
                Err(error) => Status::KeyUnreadable(text(error)),
            };
            Message::StatusRead(id, check, status)
        }
        Effect::Verify(check, endpoint) => {
            let status = match services.protocol(&endpoint, None).await {
                Ok(protocol) => match protocol.verify().await {
                    Ok(()) => Status::Verified,
                    Err(error) if error.is_missing_key() => Status::KeyMissing,
                    Err(error) => Status::Failed(form_error(&error, &endpoint).text),
                },
                Err(error) => Status::KeyUnreadable(text(error)),
            };
            Message::StatusRead(endpoint.id, check, status)
        }
        Effect::Check(operation, endpoint, key) => {
            let result = check(&services, &endpoint, key).await;
            Message::FormResult(operation, FormResult::Checked(result))
        }
        Effect::StoreKey(operation, id, key) => {
            let stored = services.change_secrets(move |s| s.set(id.as_str(), &key));
            let result = FormResult::KeyStored(stored.await.map_err(text));
            Message::FormResult(operation, result)
        }
        Effect::RemoveKey(operation, id) => {
            let removed = services.change_secrets(move |s| s.delete(id.as_str()));
            let result = FormResult::KeyRemoved(removed.await.map_err(text));
            Message::FormResult(operation, result)
        }
        Effect::DeleteKey(id, name) => {
            let deleted = services.change_secrets(move |s| s.delete(id.as_str()));
            let error = deleted.await.err()?;
            tracing::warn!(%error, "cannot delete a key");
            let name = name?;
            Message::Failed(format!("The API key of {name} was not deleted. {error}"))
        }
        Effect::OpenUrl(url) => {
            if services.open_url(&url).await {
                return None;
            }
            Message::Failed(format!("Cannot open {url} in the browser."))
        }
        // Not asynchronous work of a service.
        Effect::SignIn(_)
        | Effect::Copy(_)
        | Effect::ModelsListed(..)
        | Effect::ConnectionChanged(_) => return None,
    })
}

/// Verifies the endpoint with `key` or the stored one, then lists its models.
async fn check(
    services: &Services,
    endpoint: &Endpoint,
    key: Option<ApiKey>,
) -> Result<Vec<ModelInfo>, FormError> {
    let protocol = if key.is_some() {
        services.backend.protocol(endpoint, key, None)
    } else {
        let stored = services.protocol(endpoint, None).await;
        stored.map_err(|e| FormError::new(e.to_string()))?
    };
    let (verified, models) = futures::join!(protocol.verify(), protocol.models());
    verified.and(models).map_err(|e| form_error(&e, endpoint))
}

fn form_error(error: &ProviderError, endpoint: &Endpoint) -> FormError {
    FormError {
        text: error.user_message(&EndpointContext::of(endpoint)),
        detail: error.provider_message.clone(),
        can_save: !matches!(
            error.kind,
            ErrorKind::Auth | ErrorKind::Permission | ErrorKind::Quota(_)
        ),
    }
}

#[cfg(test)]
mod tests;
