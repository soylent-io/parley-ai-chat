//! Configured provider connections (`[[endpoints]]` in `settings.toml`).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::settings::{self, Settings};

/// Identifies an endpoint; also the account name of its key in the keychain.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EndpointId(String);

impl EndpointId {
    /// A new random id.
    pub fn random() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for EndpointId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

impl fmt::Display for EndpointId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Wire protocol of an endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    /// Native Ollama API (`/api/chat`).
    Ollama,
    /// Native Gemini API (`models/<id>:streamGenerateContent`).
    Gemini,
    /// Anthropic Messages (`/v1/messages`).
    Anthropic,
    /// `OpenAI` Chat Completions.
    OpenAiCompatible,
}

/// The preset an endpoint was created from; decides provider-specific behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PresetId {
    Ollama,
    Gemini,
    OpenRouter,
    Groq,
    Anthropic,
    /// Any OpenAI-compatible server.
    Custom,
}

/// One configured provider connection, without its key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub id: EndpointId,
    pub name: String,
    pub protocol: Protocol,
    pub preset: PresetId,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// Requests need the key stored in the keychain.
    pub needs_key: bool,
}

impl Settings {
    pub fn endpoint(&self, id: &EndpointId) -> Option<&Endpoint> {
        self.endpoints.iter().find(|e| e.id == *id)
    }

    pub fn endpoint_mut(&mut self, id: &EndpointId) -> Option<&mut Endpoint> {
        self.endpoints.iter_mut().find(|e| e.id == *id)
    }

    /// The endpoint for new chats: the chosen one, else the first.
    pub fn default_endpoint(&self) -> Option<&Endpoint> {
        self.default_endpoint
            .as_ref()
            .and_then(|id| self.endpoint(id))
            .or_else(|| self.endpoints.first())
    }

    /// Adds the endpoint or replaces the one with its id. The first one becomes
    /// the default.
    pub fn save_endpoint(&mut self, endpoint: Endpoint) {
        match self.endpoint_mut(&endpoint.id) {
            Some(existing) => *existing = endpoint,
            None => self.endpoints.push(endpoint),
        }
        if self.default_endpoint.is_none() {
            self.default_endpoint = self.endpoints.first().map(|e| e.id.clone());
        }
    }

    /// Removes the endpoint. If it was the default, the first remaining one is.
    pub fn remove_endpoint(&mut self, id: &EndpointId) {
        self.endpoints.retain(|e| e.id != *id);
        // Another id may name an endpoint of a newer version.
        if self.default_endpoint.as_ref() == Some(id) {
            self.default_endpoint = self.endpoints.first().map(|e| e.id.clone());
        }
    }
}

/// Entries that [`lenient_list`] skips, e.g. of a newer version, unless `saved`
/// has one with the same id.
pub(crate) fn unusable(file: &toml::Table, saved: &[Endpoint]) -> Vec<toml::Value> {
    let entries = file.get("endpoints").and_then(toml::Value::as_array);
    let unusable = |entry: &&toml::Value| {
        let id = entry.get("id").and_then(toml::Value::as_str);
        let replaced = saved.iter().any(|e| Some(e.id.as_str()) == id);
        !replaced && (*entry).clone().try_into::<Endpoint>().is_err()
    };
    entries
        .into_iter()
        .flatten()
        .filter(unusable)
        .cloned()
        .collect()
}

/// Skips entries that cannot be read instead of failing the file.
pub(crate) fn lenient_list<'de, D>(d: D) -> Result<Vec<Endpoint>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let entries: Vec<toml::Value> = settings::lenient(d)?;
    let endpoints = entries
        .into_iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let endpoint = entry.try_into().ok();
            if endpoint.is_none() {
                // Not the error: it quotes values, perhaps a misplaced key.
                tracing::warn!(index, "ignoring an unusable endpoint");
            }
            endpoint
        });
    Ok(endpoints.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str) -> Endpoint {
        Endpoint {
            id: id.into(),
            name: "Local".into(),
            protocol: Protocol::OpenAiCompatible,
            preset: PresetId::Custom,
            base_url: "http://localhost:1234/v1".into(),
            default_model: Some("qwen/qwen3-8b".into()),
            needs_key: false,
        }
    }

    #[test]
    fn endpoint_round_trips() {
        for (preset, name) in [
            (PresetId::Ollama, "ollama"),
            (PresetId::Gemini, "gemini"),
            (PresetId::OpenRouter, "openrouter"),
            (PresetId::Groq, "groq"),
            (PresetId::Anthropic, "anthropic"),
            (PresetId::Custom, "custom"),
        ] {
            for protocol in [
                Protocol::Ollama,
                Protocol::Gemini,
                Protocol::Anthropic,
                Protocol::OpenAiCompatible,
            ] {
                let endpoint = Endpoint {
                    preset,
                    protocol,
                    default_model: None,
                    ..endpoint("a")
                };
                let text = toml::to_string(&endpoint).unwrap();
                assert!(text.contains(&format!("preset = \"{name}\"")), "{text}");
                assert_eq!(toml::from_str::<Endpoint>(&text).unwrap(), endpoint);
            }
        }
        let text = toml::to_string(&endpoint("a")).unwrap();
        assert!(text.contains("protocol = \"open-ai-compatible\""), "{text}");
        assert_eq!(toml::from_str::<Endpoint>(&text).unwrap(), endpoint("a"));
    }

    #[test]
    fn default_changes_only_with_its_endpoint() {
        let mut settings = Settings::default();
        settings.save_endpoint(endpoint("a"));
        settings.save_endpoint(endpoint("b"));
        // Missing in the file: the first counts as chosen.
        settings.default_endpoint = None;
        settings.save_endpoint(endpoint("b"));
        assert_eq!(settings.default_endpoint, Some("a".into()));
        // An endpoint of a newer version.
        settings.default_endpoint = Some("future".into());
        settings.save_endpoint(endpoint("c"));
        settings.remove_endpoint(&"c".into());
        assert_eq!(settings.default_endpoint, Some("future".into()));
        assert_eq!(settings.default_endpoint().unwrap().id, "a".into());
    }

    #[test]
    fn default_follows_adding_and_removing() {
        let mut settings = Settings::default();
        assert_eq!(settings.default_endpoint(), None);

        settings.save_endpoint(endpoint("a"));
        settings.save_endpoint(endpoint("b"));
        settings.save_endpoint(endpoint("c"));
        assert_eq!(settings.default_endpoint, Some("a".into()));

        settings.default_endpoint = Some("b".into());
        settings.remove_endpoint(&"c".into());
        assert_eq!(settings.default_endpoint, Some("b".into()));
        settings.remove_endpoint(&"b".into());
        assert_eq!(settings.default_endpoint, Some("a".into()));
        settings.remove_endpoint(&"a".into());
        assert_eq!(settings.default_endpoint, None);
        assert_eq!(settings.endpoints, []);
    }

    #[test]
    fn saving_a_known_id_replaces_in_place() {
        let mut settings = Settings::default();
        settings.save_endpoint(endpoint("a"));
        settings.save_endpoint(endpoint("b"));
        let renamed = Endpoint {
            name: "Renamed".into(),
            ..endpoint("a")
        };
        settings.save_endpoint(renamed.clone());
        assert_eq!(settings.endpoints, [renamed, endpoint("b")]);
    }

    #[test]
    fn dangling_default_falls_back_to_the_first() {
        let settings = Settings {
            endpoints: vec![endpoint("a")],
            default_endpoint: Some("gone".into()),
            ..Settings::default()
        };
        assert_eq!(settings.default_endpoint(), Some(&endpoint("a")));
    }
}
