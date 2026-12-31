//! The endpoints' model lists, cached in the store, and the pickers showing them.
//!
//! [`Models::update`] is pure and returns [`Effect`]s; [`perform`] runs them.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use iced::Task;
use iced::widget::combo_box;
use jiff::tz::TimeZone;
use parley_core::clock::{Clock, UnixMillis};
use parley_core::endpoint::{Endpoint, EndpointId};
use parley_core::format::local_time;
use parley_core::llm::{Capabilities, EndpointContext, ModelInfo, Params};
use parley_core::model_list::{ModelList, needs_refresh};
use parley_core::settings::Settings;
use parley_core::store::Store;
use parley_providers::find_model;

use crate::services::Services;

#[derive(Debug, Clone)]
pub enum Message {
    /// Something shows this endpoint's models: refresh them if they are old.
    Shown(Place, EndpointId),
    Refresh(EndpointId),
    FreeOnly(bool),
    /// Text in the model field.
    Typed(Place, String),
    /// The model field lost the focus.
    Closed(Place),

    // Results of effects
    Loaded(Vec<(EndpointId, ModelList)>),
    /// Of the fetch with this number; the error is for the user.
    Fetched(EndpointId, u64, Result<Vec<ModelInfo>, String>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Read the cached lists.
    Load,
    Fetch(u64, Box<Endpoint>),
    Save(EndpointId, ModelList),
    Delete(EndpointId),
}

/// Where a model is picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// For the open chat.
    Chat,
    /// For new chats, in Settings.
    NewChats,
}

/// What the user chose for a chat or for new chats.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Endpoint(EndpointId),
    /// Its id, listed or not.
    Model(String),
    Params(Params),
}

/// An entry of a model picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub id: String,
    label: String,
}

impl From<&ModelInfo> for ModelChoice {
    fn from(model: &ModelInfo) -> Self {
        let ModelInfo {
            id, display_name, ..
        } = model;
        let mut label = if display_name == id {
            id.clone()
        } else {
            format!("{display_name} ({id})")
        };
        if model.free {
            label.push_str(" · Free");
        }
        Self {
            id: id.clone(),
            label,
        }
    }
}

impl ModelChoice {
    /// A model by its id only.
    pub fn text(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: id.to_owned(),
        }
    }

    /// Offers a typed id.
    pub fn unlisted(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: format!("Use “{id}”"),
        }
    }
}

impl fmt::Display for ModelChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

pub fn has_free(models: &[ModelInfo]) -> bool {
    models.iter().any(|model| model.free)
}

/// What a picker offers. `free_only` applies if some of the models are free.
pub fn offered(models: &[ModelInfo], free_only: bool) -> impl Iterator<Item = &ModelInfo> {
    let free_only = free_only && has_free(models);
    models.iter().filter(move |model| model.free || !free_only)
}

#[derive(Default)]
struct Entry {
    list: Option<ModelList>,
    /// The latest fetch, while it runs.
    fetching: Option<u64>,
    /// Why the last fetch failed.
    error: Option<String>,
}

/// State of one model field.
#[derive(Default)]
struct Picker {
    endpoint: Option<EndpointId>,
    /// [`Models::revision`] the choices were made from.
    revision: u64,
    /// While the field is open.
    typed: Option<String>,
    /// How often it was closed.
    closed: u64,
    choices: combo_box::State<ModelChoice>,
}

pub struct Models {
    clock: Arc<dyn Clock>,
    time_zone: fn() -> TimeZone,
    entries: HashMap<EndpointId, Entry>,
    /// Endpoints whose lists changed before the cached ones were read; `None`
    /// afterwards. Until then the store may miss changes.
    changed_early: Option<HashSet<EndpointId>>,
    /// Counts fetches; the result of an outdated one is ignored.
    fetches: u64,
    /// Counts changes of what the pickers offer.
    revision: u64,
    /// Applies if some of the models are free.
    pub free_only: bool,
    /// By [`Place`].
    pickers: [Picker; 2],
}

impl Models {
    pub fn new(clock: Arc<dyn Clock>, time_zone: fn() -> TimeZone) -> Self {
        Self {
            clock,
            time_zone,
            entries: HashMap::new(),
            changed_early: Some(HashSet::new()),
            fetches: 0,
            revision: 0,
            free_only: true,
            pickers: Default::default(),
        }
    }

    pub fn list(&self, endpoint: &EndpointId) -> &[ModelInfo] {
        self.cached(endpoint).map_or(&[], |list| &list.models)
    }

    /// For a protocol: this model, if it is listed; `None` if no list is known.
    pub fn known(&self, endpoint: &EndpointId, model: &str) -> Option<Vec<ModelInfo>> {
        let list = &self.cached(endpoint)?.models;
        Some(find_model(list, model).cloned().into_iter().collect())
    }

    fn cached(&self, endpoint: &EndpointId) -> Option<&ModelList> {
        self.entries.get(endpoint)?.list.as_ref()
    }

    pub fn has_free(&self, endpoint: &EndpointId) -> bool {
        has_free(self.list(endpoint))
    }

    pub fn capabilities(&self, endpoint: &Endpoint, model: &str) -> Capabilities {
        parley_providers::capabilities(endpoint.preset, self.list(&endpoint.id), model)
    }

    pub fn is_fetching(&self, endpoint: &EndpointId) -> bool {
        let entry = self.entries.get(endpoint);
        entry.is_some_and(|entry| entry.fetching.is_some())
    }

    /// How current the endpoint's list is, and whether it has the model.
    pub fn status(&self, endpoint: &Endpoint, model: Option<&str>) -> String {
        let list = self.list(&endpoint.id);
        let is_unlisted =
            !list.is_empty() && model.is_some_and(|id| find_model(list, id).is_none());
        let unlisted = is_unlisted.then(|| format!("Not listed by {}", endpoint.name));
        let updated = self
            .cached(&endpoint.id)
            .map(|list| format!("Updated {}", self.time(list.fetched_at)));
        let error = self
            .entries
            .get(&endpoint.id)
            .and_then(|e| e.error.as_ref());
        let fetch = if self.is_fetching(&endpoint.id) {
            Some("loading the models…".to_owned())
        } else if let Some(error) = error {
            Some(format!("refresh failed: {error}"))
        } else {
            updated.is_none().then(|| "models not loaded".to_owned())
        };
        let parts: Vec<_> = [unlisted, updated, fetch].into_iter().flatten().collect();
        capitalized(&parts.join(" · "))
    }

    fn time(&self, at: UnixMillis) -> String {
        local_time(at, &(self.time_zone)(), "%b %-d, %H:%M")
    }

    pub fn choices(&self, place: Place) -> &combo_box::State<ModelChoice> {
        &self.pickers[place as usize].choices
    }

    /// What was typed into the field while it is open.
    pub fn typed(&self, place: Place) -> Option<&str> {
        self.pickers[place as usize].typed.as_deref()
    }

    /// Identifies the field's widget: a used one remembers how far its
    /// list was scrolled, and the entry that Enter chooses may be out of view.
    pub fn field_key(&self, place: Place) -> u64 {
        self.pickers[place as usize].closed
    }

    fn picker(&mut self, place: Place) -> &mut Picker {
        &mut self.pickers[place as usize]
    }

    /// Makes the picker offer this endpoint's models. Cheap if it already does.
    pub fn show(&mut self, place: Place, endpoint: Option<&EndpointId>) {
        let revision = self.revision;
        let picker = self.picker(place);
        let is_same = picker.endpoint.as_ref() == endpoint;
        if is_same && picker.revision == revision {
            return;
        }
        if !is_same {
            picker.endpoint = endpoint.cloned();
            picker.typed = None;
        }
        self.build(place);
    }

    fn build(&mut self, place: Place) {
        let picker = &self.pickers[place as usize];
        let endpoint = picker.endpoint.as_ref();
        let list = endpoint.map_or(&[][..], |id| self.list(id));
        let mut choices: Vec<_> = offered(list, self.free_only)
            .map(ModelChoice::from)
            .collect();
        let id = picker.typed.as_deref().unwrap_or_default().trim();
        let hides_paid = self.free_only && has_free(list);
        let listed = find_model(list, id).filter(|m| m.free || !hides_paid);
        if let Some(listed) = listed {
            // Enter chooses the first match unless another is highlighted, and longer
            // ids match too.
            choices.sort_by_key(|choice| choice.id != listed.id);
        } else if id.contains(|c: char| c.is_ascii_alphanumeric()) {
            choices.push(ModelChoice::unlisted(id));
        } else if !id.is_empty() {
            // iced looks only at ASCII letters and digits: every entry matches.
            choices.insert(0, ModelChoice::unlisted(id));
        }
        let revision = self.revision;
        let picker = self.picker(place);
        picker.choices = combo_box::State::new(choices);
        picker.revision = revision;
    }

    /// Empties the model field: its text was used or given up.
    pub fn close(&mut self, place: Place) {
        let picker = self.picker(place);
        let Some(typed) = picker.typed.take() else {
            return;
        };
        picker.closed += 1;
        if !typed.trim().is_empty() {
            self.build(place);
        }
    }

    /// The focus moves or the fields go away; iced does not tell then.
    pub fn close_all(&mut self) {
        for place in [Place::Chat, Place::NewChats] {
            self.close(place);
        }
    }

    pub fn update(&mut self, message: Message, settings: &Settings) -> Vec<Effect> {
        match message {
            Message::Shown(place, id) => {
                self.picker(place).typed = Some(String::new());
                if let Some(endpoint) = settings.endpoint(&id) {
                    return self.refresh_if_old(endpoint);
                }
            }
            Message::Refresh(id) => {
                if let Some(endpoint) = settings.endpoint(&id)
                    && !self.is_fetching(&id)
                {
                    return vec![self.fetch(endpoint)];
                }
            }
            Message::FreeOnly(free_only) => {
                self.free_only = free_only;
                self.revision += 1;
            }
            Message::Typed(place, text) => {
                self.picker(place).typed = Some(text);
                self.build(place);
            }
            Message::Closed(place) => self.close(place),
            Message::Loaded(lists) => {
                let changed = self.changed_early.take().unwrap_or_default();
                for (id, list) in lists {
                    if !changed.contains(&id) {
                        self.entries.entry(id).or_default().list = Some(list);
                    }
                }
                self.revision += 1;
                let store = |id: EndpointId| match self.cached(&id) {
                    Some(list) => Effect::Save(id, list.clone()),
                    None => Effect::Delete(id),
                };
                return changed.into_iter().map(store).collect();
            }
            Message::Fetched(id, number, result) => {
                let entry = self.entries.get_mut(&id);
                let Some(entry) = entry.filter(|e| e.fetching == Some(number)) else {
                    return vec![];
                };
                entry.fetching = None;
                match result {
                    Ok(models) => return vec![self.set(id, models)],
                    Err(error) => entry.error = Some(error),
                }
            }
        }
        vec![]
    }

    pub fn refresh_if_old(&mut self, endpoint: &Endpoint) -> Vec<Effect> {
        let list = self.cached(&endpoint.id);
        if self.is_fetching(&endpoint.id) || !needs_refresh(list, self.clock.now()) {
            return vec![];
        }
        vec![self.fetch(endpoint)]
    }

    fn fetch(&mut self, endpoint: &Endpoint) -> Effect {
        self.fetches += 1;
        let entry = self.entries.entry(endpoint.id.clone()).or_default();
        entry.fetching = Some(self.fetches);
        Effect::Fetch(self.fetches, Box::new(endpoint.clone()))
    }

    /// The endpoint has these models now; a running fetch is outdated.
    pub fn set(&mut self, id: EndpointId, models: Vec<ModelInfo>) -> Effect {
        let list = ModelList {
            fetched_at: self.clock.now(),
            models,
        };
        let entry = Entry {
            list: Some(list.clone()),
            ..Entry::default()
        };
        self.entries.insert(id.clone(), entry);
        self.list_changed(&id);
        Effect::Save(id, list)
    }

    /// The endpoint has another URL or key: its old list says nothing.
    pub fn connection_changed(&mut self, endpoint: &Endpoint) -> Vec<Effect> {
        vec![self.forget(&endpoint.id), self.fetch(endpoint)]
    }

    /// The endpoint was removed.
    pub fn forget(&mut self, id: &EndpointId) -> Effect {
        self.entries.remove(id);
        self.list_changed(id);
        Effect::Delete(id.clone())
    }

    fn list_changed(&mut self, id: &EndpointId) {
        self.revision += 1;
        if let Some(changed) = &mut self.changed_early {
            changed.insert(id.clone());
        }
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().into_iter().flat_map(char::to_uppercase);
    first.chain(chars).collect()
}

/// Turns an effect into a task. Without a store nothing is cached.
pub fn perform(effect: Effect, store: Option<&Store>, services: &Services) -> Task<Message> {
    let saved = match (effect, store) {
        (Effect::Fetch(number, endpoint), _) => {
            let services = services.clone();
            return Task::future(async move {
                let result = fetch(&endpoint, &services).await;
                Message::Fetched(endpoint.id, number, result)
            });
        }
        (_, None) => return Task::none(),
        (Effect::Load, Some(store)) => {
            return Task::perform(store.model_lists(), |lists| {
                Message::Loaded(lists.unwrap_or_else(|error| {
                    tracing::warn!(%error, "cannot read the cached model lists");
                    vec![]
                }))
            });
        }
        (Effect::Save(id, list), Some(store)) => store.save_model_list(id, list),
        (Effect::Delete(id), Some(store)) => store.delete_model_list(id),
    };
    Task::future(async {
        if let Err(error) = saved.await {
            tracing::warn!(%error, "cannot cache a model list");
        }
    })
    .discard()
}

async fn fetch(endpoint: &Endpoint, services: &Services) -> Result<Vec<ModelInfo>, String> {
    let protocol = services.protocol(endpoint, None).await;
    let protocol = protocol.map_err(|error| error.to_string())?;
    let models = protocol.models().await;
    models.map_err(|error| error.user_message(&EndpointContext::of(endpoint)))
}

#[cfg(test)]
mod tests;
