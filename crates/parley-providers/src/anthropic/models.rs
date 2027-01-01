//! Model list and built-in knowledge about Claude models.

use std::collections::BTreeSet;

use parley_core::llm::{Capabilities, ModelInfo, ReasoningEffort, ThinkingType};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::errors::Failure;
use crate::http::Api;
use crate::models::{data, number, pages, string, with_param};

use ReasoningEffort::{High, Low, Max, Medium, Off, XHigh};
use ThinkingType::{Adaptive, BetweenTools, Disabled, Enabled};

pub(crate) async fn list(api: &Api<'_>) -> Result<Vec<ModelInfo>, Failure> {
    let first = "models?limit=1000";
    let next = |page: &Value| {
        let last = string(page, "/last_id").filter(|_| page["has_more"] == true)?;
        Some(with_param(first, "after_id", last))
    };
    let entries = pages(api, first, data, next).await?;
    Ok(entries.iter().filter_map(model).collect())
}

fn model(entry: &Value) -> Option<ModelInfo> {
    let id = string(entry, "/id")?;
    let mut display_name = string(entry, "/display_name").unwrap_or(id).to_owned();
    if string(entry, "/lifecycle") == Some("deprecated") {
        display_name.push_str(" (deprecated)");
    }
    let known = known_capabilities(id);
    let listed = entry.get("capabilities").filter(|c| c.is_object());
    let capabilities = match listed {
        Some(listed) => listed_capabilities(listed, known),
        None => known,
    };
    Some(ModelInfo {
        id: id.to_owned(),
        display_name,
        free: false,
        capabilities: Some(Capabilities {
            max_output_tokens: number(entry, "/max_tokens"),
            context_window: number(entry, "/max_input_tokens"),
            ..capabilities
        }),
    })
}

/// What the list says; what it leaves out is taken from `known`.
fn listed_capabilities(listed: &Value, mut known: Capabilities) -> Capabilities {
    let supports = |name: &str| listed.get(name)?.get("supported")?.as_bool();
    let thinking_types = match supports("thinking") {
        Some(false) => Some(BTreeSet::new()),
        Some(true) => supported(&listed["thinking"]["types"]),
        None => None,
    }
    .unwrap_or_else(|| known.thinking_types.clone());
    let efforts = match supports("effort") {
        Some(false) => Some(BTreeSet::new()),
        Some(true) => supported(&listed["effort"]),
        None => None,
    }
    .unwrap_or_else(|| known.reasoning.clone());
    known.images = supports("image_input").unwrap_or(known.images);
    known.pdf = supports("pdf_input").unwrap_or(known.pdf);
    set_thinking(&mut known, thinking_types, efforts);
    known
}

/// The names with `supported: true` that Parley knows, or `None` if no name is
/// described.
fn supported<T: DeserializeOwned + Ord>(names: &Value) -> Option<BTreeSet<T>> {
    let names = names.as_object()?;
    names.values().find(|entry| entry.is_object())?;
    let supported = names
        .iter()
        .filter(|(_, entry)| entry["supported"] == true)
        .filter_map(|(name, _)| serde_json::from_value(name.as_str().into()).ok());
    Some(supported.collect())
}

/// `efforts` are those of `output_config.effort`.
fn set_thinking(
    capabilities: &mut Capabilities,
    thinking_types: BTreeSet<ThinkingType>,
    efforts: BTreeSet<ReasoningEffort>,
) {
    let accepts = |thinking| thinking_types.contains(&thinking);
    let mut reasoning = if accepts(Adaptive) {
        efforts
    } else if accepts(Enabled) {
        // Mapped to token budgets.
        [Low, Medium, High].into()
    } else {
        BTreeSet::new()
    };
    reasoning.remove(&Off);
    if accepts(Disabled) || accepts(BetweenTools) {
        reasoning.insert(Off);
    }
    capabilities.reasoning = reasoning;
    capabilities.thinking_output = accepts(Adaptive) || accepts(Enabled);
    capabilities.thinking_types = thinking_types;
}

/// For models that the list does not describe and before it was loaded. From the
/// thinking and effort docs (2027-01).
pub(crate) fn known_capabilities(model: &str) -> Capabilities {
    let family = family(model);
    let all = [Low, Medium, High, XHigh, Max];
    let (thinking_types, efforts): (&[_], &[_]) = match family {
        // Of another vendor, behind a gateway, or too old.
        None | Some((_, (..=3, ..=6))) => (&[], &[]),
        Some((_, (..=3, _) | (4, ..=5))) => (&[Enabled, Disabled], &[]),
        Some((_, (4, 6))) => (&[Adaptive, Enabled, Disabled], &[Low, Medium, High, Max]),
        // Mythos Preview.
        Some(("mythos", (u32::MAX, _))) => (&[Adaptive], &[Low, Medium, High, Max]),
        Some((_, (4, _)) | ("opus" | "sonnet", (5, 0)) | ("haiku", (5, _))) => {
            (&[Adaptive, Disabled], &all)
        }
        Some(("sonnet", (5, 5))) => (&[Adaptive, BetweenTools], &all),
        Some(_) => (&[Adaptive], &all),
    };
    let mut capabilities = Capabilities {
        // If it does not accept them, the provider says so.
        images: true,
        pdf: true,
        temperature: family.is_none_or(|(_, version)| version < (4, 7)),
        temperature_with_thinking: false,
        max_temperature: Some(1.0),
        ..Capabilities::default()
    };
    set_thinking(
        &mut capabilities,
        thinking_types.iter().copied().collect(),
        efforts.iter().copied().collect(),
    );
    capabilities
}

/// Whether the model thinks if the request does not mention it: all but those of
/// generation 4 and earlier. The list does not say.
pub(crate) fn thinks_by_default(model: &str) -> bool {
    family(model).is_some_and(|(_, version)| version >= (5, 0))
}

/// Name and version of a Claude model: `claude-opus-4-8`,
/// `claude-haiku-4-5-20251001`, `claude-3-5-sonnet-20241022`. One without a
/// version counts as the newest.
fn family(model: &str) -> Option<(&str, (u32, u32))> {
    // `anthropic/claude-…` and `us.anthropic.claude-…` behind gateways.
    let (_, rest) = model.split_once("claude-")?;
    let words = || rest.split(|c: char| !c.is_ascii_alphanumeric());
    let name = words().find(|word| word.starts_with(|c: char| c.is_ascii_alphabetic()));
    let mut numbers = words()
        // Not a date.
        .filter(|word| (1..=2).contains(&word.len()))
        .map_while(|word| word.parse().ok());
    let major = numbers.next();
    let version = major.map_or((u32::MAX, 0), |major| (major, numbers.next().unwrap_or(0)));
    Some((name.unwrap_or_default(), version))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn families() {
        for (model, expected) in [
            ("claude-opus-4-8", Some(("opus", (4, 8)))),
            ("claude-opus-5", Some(("opus", (5, 0)))),
            ("claude-sonnet-4-20250514", Some(("sonnet", (4, 0)))),
            ("claude-haiku-4-5-20251001", Some(("haiku", (4, 5)))),
            ("claude-3-5-sonnet-20241022", Some(("sonnet", (3, 5)))),
            ("claude-3-haiku-20240307", Some(("haiku", (3, 0)))),
            ("anthropic/claude-sonnet-4.6", Some(("sonnet", (4, 6)))),
            ("claude-opus-4-8@default", Some(("opus", (4, 8)))),
            ("claude-sonnet-4@20250514", Some(("sonnet", (4, 0)))),
            (
                "us.anthropic.claude-haiku-4-5-20251001-v1:0",
                Some(("haiku", (4, 5))),
            ),
            ("claude-opus-5-5[1m]", Some(("opus", (5, 5)))),
            ("claude-mythos-preview", Some(("mythos", (u32::MAX, 0)))),
            ("qwen3-max", None),
        ] {
            assert_eq!(family(model), expected, "{model}");
        }
    }

    #[test]
    fn known_models() {
        let all = [Low, Medium, High, XHigh, Max];
        let with_off = [Off, Low, Medium, High, XHigh, Max];
        let budgets = [Off, Low, Medium, High];
        for (model, reasoning, temperature, by_default) in [
            ("claude-fable-5-2", &all[..], false, true),
            (
                "claude-mythos-preview",
                &[Low, Medium, High, Max],
                false,
                true,
            ),
            ("claude-opus-5-6", &all, false, true),
            ("claude-opus-5-5", &all, false, true),
            ("claude-opus-5", &with_off, false, true),
            ("claude-sonnet-5-6", &all, false, true),
            ("claude-sonnet-5-5", &with_off, false, true),
            ("claude-sonnet-5", &with_off, false, true),
            ("claude-haiku-5-5", &with_off, false, true),
            ("claude-opus-4-8", &with_off, false, false),
            ("claude-opus-4-7", &with_off, false, false),
            (
                "claude-opus-4-6",
                &[Off, Low, Medium, High, Max],
                true,
                false,
            ),
            ("claude-opus-4-5", &budgets, true, false),
            ("claude-haiku-4-5", &budgets, true, false),
            ("claude-3-7-sonnet-20250219", &budgets, true, false),
            ("claude-3-haiku-20240307", &[], true, false),
            ("other", &[], true, false),
        ] {
            let known = known_capabilities(model);
            let efforts: Vec<_> = known.reasoning.iter().copied().collect();
            assert_eq!(efforts, reasoning, "{model}");
            assert_eq!(known.temperature, temperature, "{model}");
            assert_eq!(thinks_by_default(model), by_default, "{model}");
            assert!(known.images && known.pdf && known.system_prompt);
        }
    }

    #[test]
    fn partial_capabilities() {
        // Fields this version of the API may leave out or set to null.
        let entry = json!({
            "id": "claude-opus-4-6",
            "capabilities": {
                "image_input": {"supported": false},
                "effort": {"supported": true, "low": {"supported": true}, "xhigh": null},
            },
        });
        let model = model(&entry).unwrap();
        assert_eq!(model.display_name, "claude-opus-4-6");
        let capabilities = model.capabilities.unwrap();
        assert!(!capabilities.images && capabilities.pdf);
        assert_eq!(capabilities.reasoning, [Off, Low].into());
        assert_eq!(
            capabilities.thinking_types,
            [Adaptive, Enabled, Disabled].into()
        );
        assert_eq!(capabilities.max_output_tokens, None);
    }

    #[test]
    fn support_without_details() {
        for details in [
            json!({"supported": true}),
            json!({"supported": true, "types": null}),
        ] {
            let entry = json!({
                "id": "claude-opus-5-6",
                "capabilities": {"thinking": details, "effort": {"supported": true}},
            });
            let capabilities = model(&entry).unwrap().capabilities.unwrap();
            let known = known_capabilities("claude-opus-5-6");
            assert_eq!(capabilities.thinking_types, known.thinking_types);
            assert_eq!(capabilities.reasoning, known.reasoning);
        }
    }

    #[test]
    fn model_that_does_not_think() {
        let entry = json!({
            "id": "claude-new-6",
            "capabilities": {"thinking": {"supported": false}},
        });
        let capabilities = model(&entry).unwrap().capabilities.unwrap();
        assert!(!capabilities.thinking_output);
        assert_eq!(capabilities.reasoning, [].into());
    }
}
