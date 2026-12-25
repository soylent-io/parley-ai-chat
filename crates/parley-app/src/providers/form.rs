//! The form for adding or editing one endpoint.

use std::fmt;

use iced::widget::combo_box;
use parley_core::Redacted;
use parley_core::endpoint::Endpoint;
use parley_core::llm::{ApiKey, ModelInfo};
use parley_providers::default_model;
use parley_providers::preset::{self, KeyRequirement, PresetInfo};
use url::Url;

/// The form shows what it is doing and accepts only Cancel meanwhile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Busy {
    Verifying {
        then_save: bool,
    },
    StoringKey {
        /// Save the endpoint afterwards, else verify it (sign-in).
        then_save: bool,
    },
    RemovingKey,
    SigningIn {
        /// To open by hand if no browser appears; known once Parley listens.
        url: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormError {
    pub text: String,
    /// The provider's own words.
    pub detail: Option<String>,
    /// The endpoint may be fine: offer "Save anyway".
    pub can_save: bool,
}

impl FormError {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            detail: None,
            can_save: false,
        }
    }
}

/// An entry of the model picker.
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

impl fmt::Display for ModelChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

#[expect(clippy::struct_excessive_bools, reason = "independent facts")]
#[derive(Debug)]
pub struct Form {
    /// The edited copy.
    pub endpoint: Endpoint,
    pub is_new: bool,
    /// Typed, not stored yet.
    pub key: Redacted<String>,
    /// The keychain has a key for this endpoint.
    pub key_stored: bool,
    /// The saved endpoint before a key was stored, to restore it on failure.
    pub before_key: Option<Endpoint>,
    pub busy: Option<Busy>,
    /// The last verification succeeded and nothing relevant changed since.
    pub verified: bool,
    pub error: Option<FormError>,
    models: Vec<ModelInfo>,
    /// The user typed a model id that is not in the list.
    model_typed: bool,
    /// The default model is the preset's choice.
    model_preselected: bool,
    pub choices: combo_box::State<ModelChoice>,
    /// Applies if some of the models are free.
    pub free_only: bool,
}

impl Form {
    pub fn new(endpoint: Endpoint, is_new: bool, key_stored: bool) -> Self {
        Self {
            endpoint,
            is_new,
            free_only: true,
            key: Redacted::default(),
            key_stored,
            before_key: None,
            busy: None,
            verified: false,
            error: None,
            models: Vec::new(),
            model_typed: false,
            model_preselected: false,
            choices: combo_box::State::new(Vec::new()),
        }
    }

    pub fn preset(&self) -> &'static PresetInfo {
        preset::info(self.endpoint.preset)
    }

    /// The typed key, without surrounding space.
    pub fn typed_key(&self) -> Option<ApiKey> {
        let key = self.key.expose().trim();
        (!key.is_empty()).then(|| Redacted::new(key.to_owned()))
    }

    pub fn has_models(&self) -> bool {
        !self.models.is_empty()
    }

    pub fn has_free_models(&self) -> bool {
        self.models.iter().any(|m| m.free)
    }

    /// While the keychain changes, what happens to the key is not known.
    pub fn can_cancel(&self) -> bool {
        !matches!(self.busy, Some(Busy::StoringKey { .. } | Busy::RemovingKey))
    }

    /// Something that affects verification changed.
    pub fn touch(&mut self) {
        self.verified = false;
        self.error = None;
    }

    /// Forgets what the old server listed.
    pub fn set_url(&mut self, url: String) {
        self.endpoint.base_url = url;
        self.touch();
        self.models.clear();
        self.update_choices();
        if self.model_preselected {
            self.endpoint.default_model = None;
        }
    }

    pub fn set_model(&mut self, id: &str) {
        self.endpoint.default_model = Some(id.to_owned()).filter(|id| !id.trim().is_empty());
        self.model_preselected = false;
        self.model_typed = !id.trim().is_empty() && !self.lists(id);
        // Without a list, verification uses this model.
        if self.has_models() {
            self.error = None;
        } else {
            self.touch();
        }
    }

    /// The default model was chosen from an earlier list and is not in this one.
    pub fn model_is_gone(&self) -> bool {
        let model = self.endpoint.default_model.as_deref();
        !self.model_typed && self.has_models() && model.is_some_and(|id| !self.lists(id))
    }

    fn lists(&self, id: &str) -> bool {
        let id = id.trim();
        // Ollama's default tag may be left out.
        let is = |listed: &str| listed == id || listed.strip_suffix(":latest") == Some(id);
        self.models.iter().any(|m| is(&m.id))
    }

    pub fn set_free_only(&mut self, free_only: bool) {
        self.free_only = free_only;
        self.update_choices();
    }

    pub fn set_models(&mut self, models: Vec<ModelInfo>) {
        self.models = models;
        // A choice of the user is theirs to replace.
        if self.model_preselected && self.model_is_gone() {
            self.endpoint.default_model = None;
        }
        if self.endpoint.default_model.is_none() {
            self.model_typed = false;
            self.model_preselected = true;
            self.endpoint.default_model =
                default_model(self.endpoint.preset, &self.models).map(str::to_owned);
        }
        self.update_choices();
    }

    fn update_choices(&mut self) {
        let free_only = self.free_only && self.has_free_models();
        let shown = self.models.iter().filter(|m| m.free || !free_only);
        self.choices = combo_box::State::new(shown.map(ModelChoice::from).collect());
    }

    /// The endpoint as it will be saved, or what the user has to correct.
    pub fn validated(&self) -> Result<Endpoint, FormError> {
        let endpoint = self.validated_without_key()?;
        if self.preset().key == KeyRequirement::Required && !endpoint.needs_key {
            return Err(FormError::new("Enter an API key."));
        }
        Ok(endpoint)
    }

    /// [`Self::validated`], but the key may be missing.
    pub fn validated_without_key(&self) -> Result<Endpoint, FormError> {
        let has_key = self.key_stored || self.typed_key().is_some();
        let endpoint = Endpoint {
            name: self.endpoint.name.trim().to_owned(),
            base_url: self.endpoint.base_url.trim().to_owned(),
            default_model: self
                .endpoint
                .default_model
                .as_ref()
                .map(|model| model.trim().to_owned()),
            needs_key: self.preset().key != KeyRequirement::None && has_key,
            ..self.endpoint.clone()
        };
        let url = Url::parse(&endpoint.base_url).ok();
        let is_web = |url: &Url| matches!(url.scheme(), "http" | "https") && url.has_host();
        let has_credentials = |url: &Url| !url.username().is_empty() || url.password().is_some();
        if endpoint.name.is_empty() {
            Err(FormError::new("Enter a name."))
        } else if !url.as_ref().is_some_and(is_web) {
            Err(FormError::new(
                "The base URL must start with http:// or https://.",
            ))
        } else if url.as_ref().is_some_and(has_credentials) {
            // It would be saved in `settings.toml`.
            Err(FormError::new(
                "The base URL must not contain a user name or password.",
            ))
        } else if url.is_some_and(|url| url.query().is_some() || url.fragment().is_some()) {
            // Paths are appended to it.
            Err(FormError::new("The base URL must not contain ? or #."))
        } else {
            Ok(endpoint)
        }
    }
}
