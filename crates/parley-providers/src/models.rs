//! Model lists and the verification call of each preset.

use std::collections::BTreeSet;

use futures::{FutureExt, StreamExt, future, stream};
use parley_core::endpoint::PresetId;
use parley_core::llm::{Capabilities, ErrorKind, ModelInfo, ReasoningEffort};
use serde_json::{Value, json};
use url::form_urlencoded;

use crate::anthropic;
use crate::errors::Failure;
use crate::http::Api;
use crate::preset::{gemini_capabilities, gemini_version, known_capabilities};

use ReasoningEffort::{High, Low, Max, Medium, Off, XHigh};

/// Guards against a list that never ends.
const MAX_PAGES: usize = 50;

/// The chat models of the endpoint; empty if a Custom server has no list.
pub(crate) async fn list(api: &Api<'_>) -> Result<Vec<ModelInfo>, Failure> {
    match api.preset.id {
        PresetId::Ollama => ollama(api).await,
        PresetId::Gemini => gemini(api).await,
        PresetId::OpenRouter => openrouter(api).await,
        PresetId::Anthropic => anthropic::models::list(api).await,
        PresetId::Groq | PresetId::Custom => match api.get("models").await {
            Ok(body) => openai_compatible(api.preset.id, &body),
            Err(failure) if has_no_list(api, &failure) => Ok(Vec::new()),
            Err(failure) => Err(failure),
        },
    }
}

/// The cheapest call that proves the endpoint works. `Ok(false)`: a Custom
/// server answered but has no such call.
pub(crate) async fn verify(api: &Api<'_>) -> Result<bool, Failure> {
    // The second is a field of every valid answer.
    let (path, field) = match api.preset.id {
        PresetId::Ollama => ("api/tags", "models"),
        PresetId::Gemini => ("models?pageSize=1", "models"),
        PresetId::OpenRouter => ("key", "data"),
        PresetId::Anthropic => ("models?limit=1", "data"),
        PresetId::Groq | PresetId::Custom => ("models", "data"),
    };
    match api.get(path).await {
        Ok(body) if body.get(field).is_some() || is_bare_list(api.preset.id, &body) => Ok(true),
        // Some other server.
        Ok(_) => Err(ErrorKind::Protocol.into()),
        Err(failure) if has_no_list(api, &failure) => Ok(false),
        Err(failure) => Err(failure),
    }
}

fn has_no_list(api: &Api<'_>, failure: &Failure) -> bool {
    api.preset.id == PresetId::Custom && matches!(failure.error.status, Some(404 | 405))
}

/// The model to preselect for a new endpoint. None for `OpenRouter` and
/// Anthropic: the choice decides about cost.
pub fn default_model(preset: PresetId, models: &[ModelInfo]) -> Option<&str> {
    let model = match preset {
        // Flash-Lite has the highest free limits.
        PresetId::Gemini => models
            .iter()
            .filter_map(|m| Some((stable_flash_lite(&m.id)?, m)))
            .max_by_key(|(version, _)| *version)
            .map(|(_, model)| model),
        PresetId::OpenRouter | PresetId::Anthropic => None,
        PresetId::Ollama | PresetId::Groq | PresetId::Custom => models.first(),
    };
    model.map(|m| m.id.as_str())
}

/// The model with this id in an endpoint's list.
pub fn find_model<'a>(models: &'a [ModelInfo], id: &str) -> Option<&'a ModelInfo> {
    let exact = models.iter().find(|m| m.id == id);
    exact.or_else(|| {
        // Ollama's default tag may be left out.
        let is_default = |m: &&ModelInfo| m.id.strip_suffix(":latest") == Some(id);
        models.iter().find(is_default)
    })
}

/// What `model` supports according to the endpoint's list, else to built-in
/// knowledge.
pub fn capabilities(preset: PresetId, models: &[ModelInfo], model: &str) -> Capabilities {
    find_model(models, model)
        .and_then(|listed| listed.capabilities.clone())
        .unwrap_or_else(|| known_capabilities(preset, model))
}

/// The version of `gemini-<version>-flash-lite`, without any suffix.
fn stable_flash_lite(model: &str) -> Option<(u32, u32)> {
    let version = gemini_version(model)?;
    let (_, variant) = model.strip_prefix("gemini-")?.split_once('-')?;
    (variant == "flash-lite").then_some(version)
}

/// The list in this field. Some servers send `null` for an empty one.
pub(crate) fn array<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], Failure> {
    match value.get(key) {
        Some(Value::Array(list)) => Ok(list),
        Some(Value::Null) => Ok(&[]),
        _ => Err(ErrorKind::Protocol.into()),
    }
}

pub(crate) fn string<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer)?.as_str()
}

pub(crate) fn number(value: &Value, pointer: &str) -> Option<u32> {
    let number = value.pointer(pointer)?.as_u64()?;
    u32::try_from(number).ok().filter(|n| *n > 0)
}

fn contains(value: &Value, pointer: &str, word: &str) -> bool {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().any(|item| item == word))
}

/// The entries of all pages; `next` gives the path of the following page.
pub(crate) async fn pages(
    api: &Api<'_>,
    first: &str,
    entries: impl Fn(&Value) -> Result<Vec<Value>, Failure>,
    next: impl Fn(&Value) -> Option<String>,
) -> Result<Vec<Value>, Failure> {
    let mut all = Vec::new();
    let mut path = first.to_owned();
    for _ in 0..MAX_PAGES {
        let page = api.get(&path).await?;
        all.extend(entries(&page)?);
        match next(&page) {
            Some(next) => path = next,
            None => break,
        }
    }
    Ok(all)
}

/// The entries of a page that has them in `data`.
pub(crate) fn data(page: &Value) -> Result<Vec<Value>, Failure> {
    array(page, "data").map(<[_]>::to_vec)
}

/// `path` has a query already.
pub(crate) fn with_param(path: &str, name: &str, value: &str) -> String {
    let value: String = form_urlencoded::byte_serialize(value.as_bytes()).collect();
    format!("{path}&{name}={value}")
}

async fn gemini(api: &Api<'_>) -> Result<Vec<ModelInfo>, Failure> {
    let first = "models?pageSize=1000";
    // An empty page has no `models`.
    let entries = |page: &Value| Ok(array(page, "models").unwrap_or_default().to_vec());
    let next = |page: &Value| {
        let token = string(page, "/nextPageToken").filter(|t| !t.is_empty())?;
        Some(with_param(first, "pageToken", token))
    };
    let entries = pages(api, first, entries, next).await?;
    Ok(entries.iter().filter_map(gemini_model).collect())
}

fn gemini_model(entry: &Value) -> Option<ModelInfo> {
    if !contains(entry, "/supportedGenerationMethods", "generateContent") {
        return None;
    }
    let name = string(entry, "/name")?;
    let id = name.strip_prefix("models/").unwrap_or(name);
    let thinking = entry["thinking"] == true;
    #[expect(clippy::cast_possible_truncation, reason = "a value such as 2.0")]
    let max_temperature = entry["maxTemperature"].as_f64().map(|t| t as f32);
    Some(ModelInfo {
        id: id.to_owned(),
        display_name: string(entry, "/displayName").unwrap_or(id).to_owned(),
        free: false,
        capabilities: Some(Capabilities {
            max_temperature,
            max_output_tokens: number(entry, "/outputTokenLimit"),
            context_window: number(entry, "/inputTokenLimit"),
            ..gemini_capabilities(id, thinking)
        }),
    })
}

async fn openrouter(api: &Api<'_>) -> Result<Vec<ModelInfo>, Failure> {
    // Only its query: behind a gateway the rest may differ.
    let next = |page: &Value| {
        let (_, query) = string(page, "/links/next")?.split_once('?')?;
        Some(format!("models?{query}"))
    };
    let entries = pages(api, "models?limit=1000", data, next).await?;
    Ok(entries.iter().filter_map(openrouter_model).collect())
}

fn openrouter_model(entry: &Value) -> Option<ModelInfo> {
    let id = string(entry, "/id")?;
    let outputs = "/architecture/output_modalities";
    if entry.pointer(outputs).is_some() && !contains(entry, outputs, "text") {
        return None;
    }
    let price = |name| entry["pricing"][name].as_str();
    let costs_nothing = |price: &str| price.parse() == Ok(0.0);
    let is_free = price("prompt").is_some_and(costs_nothing)
        && price("completion").is_some_and(costs_nothing)
        && price("request").is_none_or(costs_nothing)
        && price("image").is_none_or(costs_nothing);
    let supports = |parameter| contains(entry, "/supported_parameters", parameter);
    let reasoning = openrouter_reasoning(entry);
    Some(ModelInfo {
        id: id.to_owned(),
        display_name: string(entry, "/name").unwrap_or(id).to_owned(),
        free: id.ends_with(":free") || is_free,
        capabilities: Some(Capabilities {
            images: contains(entry, "/architecture/input_modalities", "image"),
            pdf: contains(entry, "/architecture/input_modalities", "file"),
            temperature: supports("temperature"),
            tools: supports("tools"),
            thinking_output: supports("reasoning")
                || entry.get("reasoning").is_some_and(Value::is_object),
            reasoning,
            max_output_tokens: number(entry, "/top_provider/max_completion_tokens"),
            context_window: number(entry, "/context_length"),
            ..Capabilities::default()
        }),
    })
}

/// From `reasoning {mandatory, supported_efforts}`: a list of efforts, `null` for
/// all, or missing for a model whose effort cannot be selected.
fn openrouter_reasoning(entry: &Value) -> BTreeSet<ReasoningEffort> {
    let Some(reasoning) = entry.get("reasoning").filter(|r| r.is_object()) else {
        return if contains(entry, "/supported_parameters", "reasoning") {
            [Off, Low, Medium, High].into()
        } else {
            [].into()
        };
    };
    let mandatory = reasoning["mandatory"] == true;
    let mut efforts: BTreeSet<_> = match reasoning.get("supported_efforts") {
        Some(Value::Array(names)) => names.iter().filter_map(effort).collect(),
        Some(_) => [Low, Medium, High, XHigh, Max].into(),
        // Only on or off.
        None if mandatory => [].into(),
        None => [Medium].into(),
    };
    if mandatory {
        efforts.remove(&Off);
    } else {
        efforts.insert(Off);
    }
    efforts
}

fn effort(name: &Value) -> Option<ReasoningEffort> {
    match name.as_str()? {
        "none" => Some(Off),
        "low" => Some(Low),
        "medium" => Some(Medium),
        "high" => Some(High),
        "xhigh" => Some(XHigh),
        "max" => Some(Max),
        _ => None,
    }
}

/// Some servers, e.g. Together AI, leave out the object around the list.
fn is_bare_list(preset: PresetId, body: &Value) -> bool {
    preset == PresetId::Custom && body.is_array()
}

fn openai_compatible(preset: PresetId, body: &Value) -> Result<Vec<ModelInfo>, Failure> {
    let entries = match body {
        Value::Array(entries) if is_bare_list(preset, body) => entries,
        _ => array(body, "data")?,
    };
    Ok(entries
        .iter()
        .filter_map(|entry| openai_compatible_model(preset, entry))
        .collect())
}

fn openai_compatible_model(preset: PresetId, entry: &Value) -> Option<ModelInfo> {
    let id = string(entry, "/id")?;
    if entry["active"] == false || !is_chat_model(preset, id) {
        return None;
    }
    let known = known_capabilities(preset, id);
    Some(ModelInfo {
        id: id.to_owned(),
        display_name: id.to_owned(),
        free: false,
        capabilities: Some(Capabilities {
            max_output_tokens: number(entry, "/max_completion_tokens"),
            context_window: number(entry, "/context_window"),
            ..known
        }),
    })
}

/// The list also has other models, without saying so: at Groq for speech and
/// moderation, at LM Studio for embeddings, at `OpenAI` for all sorts.
fn is_chat_model(preset: PresetId, id: &str) -> bool {
    let others: &[_] = match preset {
        PresetId::Groq => &["whisper", "tts", "guard", "safeguard", "orpheus"],
        _ => &[
            "embed",
            "embedding",
            "embeddings",
            "whisper",
            "tts",
            "dall",
            "image",
            "moderation",
        ],
    };
    // Whole words of the name: llama.cpp may give a file path.
    let name = id.rsplit(['/', '\\']).next().unwrap_or(id).to_lowercase();
    !name
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| others.contains(&word))
}

async fn ollama(api: &Api<'_>) -> Result<Vec<ModelInfo>, Failure> {
    let body = api.get("api/tags").await?;
    let names = array(&body, "models")?.iter();
    let ids = names.filter_map(|entry| Some(string(entry, "/name")?.to_owned()));
    let details = ids.map(|id| async move {
        // Without details the model is still usable.
        let details = api.post("api/show", &json!({ "model": id })).await.ok();
        ollama_model(&id, details.as_ref())
    });
    // Boxed: https://github.com/rust-lang/rust/issues/102211
    let details = stream::iter(details.map(FutureExt::boxed).collect::<Vec<_>>());
    Ok(details
        .buffered(4)
        .filter_map(future::ready)
        .collect()
        .await)
}

fn ollama_model(id: &str, details: Option<&Value>) -> Option<ModelInfo> {
    // Unknown without details: a guess would be cached and refuse images.
    let mut known = None;
    if let Some(details) = details.filter(|d| d.get("capabilities").is_some()) {
        let can = |what| contains(details, "/capabilities", what);
        // An embedding model.
        if !can("completion") {
            return None;
        }
        let mut capabilities = Capabilities {
            images: can("vision"),
            thinking_output: can("thinking"),
            tools: can("tools"),
            ..Capabilities::default()
        };
        if can("thinking") {
            capabilities.reasoning = ollama_reasoning(details);
        }
        let architecture = string(details, "/model_info/general.architecture");
        capabilities.context_window = architecture.and_then(|architecture| {
            number(
                details,
                &format!("/model_info/{architecture}.context_length"),
            )
        });
        known = Some(capabilities);
    }
    Some(ModelInfo {
        id: id.to_owned(),
        display_name: id.to_owned(),
        free: false,
        capabilities: known,
    })
}

/// From `thinking.values` (booleans or level names); older servers report only
/// that the model thinks, and there only gpt-oss has levels.
fn ollama_reasoning(details: &Value) -> BTreeSet<ReasoningEffort> {
    let values = details
        .pointer("/thinking/values")
        .and_then(Value::as_array);
    if let Some(values) = values {
        let efforts = values.iter().filter_map(|value| match value {
            Value::Bool(on) => Some(if *on { Medium } else { Off }),
            name => effort(name),
        });
        return efforts.collect();
    }
    if string(details, "/model_info/general.architecture") == Some("gptoss") {
        [Low, Medium, High].into()
    } else {
        [Off, Medium].into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_only_without_any_price() {
        for (pricing, free) in [
            (json!({"prompt": "0", "completion": "0"}), true),
            (
                json!({"prompt": "0", "completion": "0", "request": "0.04"}),
                false,
            ),
            (json!({"prompt": "0", "completion": "0.1"}), false),
            (json!({}), false),
        ] {
            let model = openrouter_model(&json!({"id": "a/b", "pricing": pricing}));
            assert_eq!(model.unwrap().free, free, "{pricing}");
        }
    }

    fn models(ids: &[&str]) -> Vec<ModelInfo> {
        ids.iter()
            .map(|id| ModelInfo {
                id: (*id).to_owned(),
                ..ModelInfo::default()
            })
            .collect()
    }

    #[test]
    fn listed_capabilities_come_first() {
        let mut list = models(&["a:latest", "a:7b", "gemini-3.8-flash"]);
        for model in &mut list[..2] {
            model.capabilities = Some(Capabilities {
                pdf: model.id == "a:7b",
                images: true,
                ..Capabilities::default()
            });
        }
        assert_eq!(find_model(&list, "a"), Some(&list[0]));
        assert_eq!(find_model(&list, "a:7b"), Some(&list[1]));
        assert_eq!(find_model(&list, "b"), None);
        assert!(capabilities(PresetId::Ollama, &list, "a").images);
        assert!(capabilities(PresetId::Ollama, &list, "a:7b").pdf);
        assert_eq!(
            capabilities(PresetId::Ollama, &list, "b"),
            Capabilities::default()
        );
        // The list does not say.
        assert!(capabilities(PresetId::Gemini, &list, "gemini-3.8-flash").images);
    }

    #[test]
    fn default_model_per_preset() {
        let gemini = models(&[
            "gemini-3.8-flash",
            "gemini-2.5-flash-lite",
            "gemini-3.5-flash-lite",
            "gemini-3.10-flash-lite-preview",
            "gemini-3.6-flash-lite-image",
            "gemini-flash-lite-latest",
        ]);
        let default = default_model(PresetId::Gemini, &gemini);
        assert_eq!(default, Some("gemini-3.5-flash-lite"));
        let newer = models(&["gemini-3.9-flash-lite", "gemini-3.10-flash-lite"]);
        let default = default_model(PresetId::Gemini, &newer);
        assert_eq!(default, Some("gemini-3.10-flash-lite"));
        let none = models(&["gemini-3.8-flash"]);
        assert_eq!(default_model(PresetId::Gemini, &none), None);

        let others = models(&["b", "a"]);
        assert_eq!(default_model(PresetId::OpenRouter, &others), None);
        for preset in [PresetId::Ollama, PresetId::Groq, PresetId::Custom] {
            assert_eq!(default_model(preset, &others), Some("b"));
            assert_eq!(default_model(preset, &[]), None);
        }
    }

    #[test]
    fn openrouter_efforts() {
        for (entry, expected) in [
            (json!({}), vec![]),
            (
                json!({"supported_parameters": ["reasoning"]}),
                vec![Off, Low, Medium, High],
            ),
            (
                json!({"reasoning": {"mandatory": false}}),
                vec![Off, Medium],
            ),
            (json!({"reasoning": {"mandatory": true}}), vec![]),
            (
                json!({"reasoning": {"mandatory": true, "supported_efforts": ["max", "high", "low"]}}),
                vec![Low, High, Max],
            ),
            (
                json!({"reasoning": {"supported_efforts": ["high", "minimal"]}}),
                vec![Off, High],
            ),
            (
                json!({"reasoning": {"mandatory": true, "supported_efforts": null}}),
                vec![Low, Medium, High, XHigh, Max],
            ),
        ] {
            let efforts: Vec<_> = openrouter_reasoning(&entry).into_iter().collect();
            assert_eq!(efforts, expected, "{entry}");
        }
    }

    #[test]
    fn ollama_details() {
        let capabilities =
            |details: Value| ollama_model("m", Some(&details)).and_then(|m| m.capabilities);
        let gpt_oss = capabilities(json!({
            "capabilities": ["completion", "thinking"],
            "model_info": {"general.architecture": "gptoss", "gptoss.context_length": 131_072},
        }))
        .unwrap();
        assert_eq!(gpt_oss.reasoning, [Low, Medium, High].into());
        assert_eq!(gpt_oss.context_window, Some(131_072));
        assert!(gpt_oss.thinking_output && !gpt_oss.images);

        for (values, expected) in [
            (json!([false, true]), vec![Off, Medium]),
            (json!([false]), vec![Off]),
            (json!(["low", "high"]), vec![Low, High]),
            (Value::Null, vec![Off, Medium]),
        ] {
            let details = json!({
                "capabilities": ["completion", "thinking", "vision"],
                "thinking": {"values": values},
            });
            let capabilities = capabilities(details).unwrap();
            assert!(capabilities.images);
            let efforts: Vec<_> = capabilities.reasoning.into_iter().collect();
            assert_eq!(efforts, expected, "{values}");
        }

        let embedding = json!({"capabilities": ["embedding"]});
        assert!(ollama_model("m", Some(&embedding)).is_none());
        for details in [None, Some(&json!({}))] {
            assert_eq!(ollama_model("m", details).unwrap().capabilities, None);
        }
    }
}
