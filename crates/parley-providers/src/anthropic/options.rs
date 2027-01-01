//! Request parameters. Pure.

use genai::Headers;
use genai::chat::{ChatOptions, ReasoningEffort as GenaiEffort};
use parley_core::llm::{Capabilities, Params, ReasoningEffort, ThinkingType};
use serde_json::{Map, Value, json};

use super::models::thinks_by_default;

/// The smallest thinking budget the API accepts.
const MIN_BUDGET: u32 = 1024;
/// Left for the answer after the thinking budget.
const ANSWER_TOKENS: u32 = 4096;

/// What a request needs beyond the options of all presets.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct AnthropicOptions {
    pub temperature: Option<f32>,
    /// `None`: genai's default for the model; the API requires a value.
    pub max_tokens: Option<u32>,
    /// Replaces fields of genai's body.
    pub extra: Map<String, Value>,
}

/// `params` are the effective ones.
pub(crate) fn anthropic_options(
    params: &Params,
    capabilities: &Capabilities,
    model: &str,
) -> AnthropicOptions {
    let accepts = |thinking| capabilities.thinking_types.contains(&thinking);
    let limit = capabilities.max_output_tokens;
    let mut max_tokens = params.max_tokens.or(limit);
    let mut extra = Map::new();

    let adaptive = accepts(ThinkingType::Adaptive);
    let thinking = match params.reasoning {
        // Otherwise the model would think without showing it.
        None if adaptive && thinks_by_default(model) => {
            Some(json!({"type": "adaptive", "display": "summarized"}))
        }
        Some(ReasoningEffort::Off) if accepts(ThinkingType::Disabled) => {
            Some(json!({"type": "disabled"}))
        }
        Some(ReasoningEffort::Off) => {
            accepts(ThinkingType::BetweenTools).then(|| json!({"type": "between_tools"}))
        }
        Some(effort) if adaptive => {
            extra.insert("output_config".into(), json!({"effort": effort}));
            Some(json!({"type": "adaptive", "display": "summarized"}))
        }
        Some(effort) if accepts(ThinkingType::Enabled) => {
            let budget = match effort {
                ReasoningEffort::Off | ReasoningEffort::Low => MIN_BUDGET,
                ReasoningEffort::Medium => 8_000,
                ReasoningEffort::High | ReasoningEffort::XHigh | ReasoningEffort::Max => 24_000,
            };
            let needed = (budget + ANSWER_TOKENS).min(limit.unwrap_or(u32::MAX));
            // genai's default is enough for any budget.
            max_tokens = max_tokens.map(|tokens| tokens.max(needed));
            let budget = budget
                .min(needed.saturating_sub(MIN_BUDGET))
                .max(MIN_BUDGET);
            Some(json!({"type": "enabled", "budget_tokens": budget}))
        }
        None | Some(_) => None,
    };
    let thinks = thinking
        .as_ref()
        .is_some_and(|t| t["type"] == "adaptive" || t["type"] == "enabled");
    extra.extend(thinking.map(|thinking| ("thinking".to_owned(), thinking)));

    // See `options::keep_model_id`.
    if model.contains("::") || GenaiEffort::from_model_name(model).0.is_some() {
        extra.insert("model".into(), model.into());
    }
    AnthropicOptions {
        // Models that accept one do so only without thinking.
        temperature: params.temperature.filter(|_| !thinks),
        max_tokens,
        extra,
    }
}

/// Sends `version` instead of the one that genai sends.
pub(crate) fn with_version(options: ChatOptions, version: Option<&str>) -> ChatOptions {
    match version {
        Some(version) => options.with_extra_headers(Headers::from(("anthropic-version", version))),
        None => options,
    }
}

#[cfg(test)]
mod tests {
    use super::super::models::known_capabilities;
    use super::*;
    use ReasoningEffort::{High, Low, Max, Medium, Off, XHigh};

    fn built(model: &str, reasoning: Option<ReasoningEffort>) -> AnthropicOptions {
        let params = Params {
            temperature: Some(0.5),
            reasoning,
            ..Params::default()
        };
        anthropic_options(&params, &known_capabilities(model), model)
    }

    #[test]
    fn thinking_and_effort() {
        let adaptive = || json!({"type": "adaptive", "display": "summarized"});
        let with =
            |effort: &str| json!({"thinking": adaptive(), "output_config": {"effort": effort}});
        let budget =
            |tokens: u32| json!({"thinking": {"type": "enabled", "budget_tokens": tokens}});
        for (model, effort, extra) in [
            // Thinks by default.
            ("claude-opus-5-6", None, json!({"thinking": adaptive()})),
            ("claude-opus-5-6", Some(Low), with("low")),
            ("claude-opus-5-6", Some(Medium), with("medium")),
            ("claude-opus-5-6", Some(High), with("high")),
            ("claude-opus-5-6", Some(XHigh), with("xhigh")),
            ("claude-opus-5-6", Some(Max), with("max")),
            (
                "claude-opus-5",
                Some(Off),
                json!({"thinking": {"type": "disabled"}}),
            ),
            (
                "claude-sonnet-5-5",
                Some(Off),
                json!({"thinking": {"type": "between_tools"}}),
            ),
            // Does not.
            ("claude-opus-4-8", None, json!({})),
            ("claude-opus-4-8", Some(High), with("high")),
            (
                "claude-opus-4-8",
                Some(Off),
                json!({"thinking": {"type": "disabled"}}),
            ),
            // With a budget.
            ("claude-haiku-4-5", None, json!({})),
            ("claude-haiku-4-5", Some(Low), budget(1024)),
            ("claude-haiku-4-5", Some(Medium), budget(8000)),
            ("claude-haiku-4-5", Some(High), budget(24_000)),
            (
                "claude-haiku-4-5",
                Some(Off),
                json!({"thinking": {"type": "disabled"}}),
            ),
            // Cannot think.
            ("claude-3-haiku-20240307", None, json!({})),
        ] {
            let options = built(model, effort);
            assert_eq!(Value::Object(options.extra), extra, "{model} {effort:?}");
        }
    }

    #[test]
    fn temperature_only_without_thinking() {
        for (effort, expected) in [(None, Some(0.5)), (Some(Off), Some(0.5)), (Some(Low), None)] {
            for model in ["claude-haiku-4-5", "claude-opus-4-6"] {
                let options = built(model, effort);
                assert_eq!(options.temperature, expected, "{model} {effort:?}");
            }
        }
    }

    #[test]
    fn max_tokens_leave_room_for_the_answer() {
        for (effort, chosen, limit, max_tokens, budget) in [
            (None, None, None, None, None),
            (None, None, Some(64_000), Some(64_000), None),
            (None, Some(500), Some(64_000), Some(500), None),
            (Some(Medium), None, None, None, Some(8_000)),
            (Some(Medium), None, Some(64_000), Some(64_000), Some(8_000)),
            (
                Some(High),
                Some(500),
                Some(64_000),
                Some(28_096),
                Some(24_000),
            ),
            (Some(High), None, Some(8_192), Some(8_192), Some(7_168)),
        ] {
            let model = "claude-haiku-4-5";
            let params = Params {
                max_tokens: chosen,
                reasoning: effort,
                ..Params::default()
            };
            let capabilities = Capabilities {
                max_output_tokens: limit,
                ..known_capabilities(model)
            };
            let options = anthropic_options(&params, &capabilities, model);
            assert_eq!(options.max_tokens, max_tokens, "{effort:?} {limit:?}");
            let sent = options.extra.get("thinking");
            let sent = sent.and_then(|thinking| thinking["budget_tokens"].as_u64());
            assert_eq!(sent, budget, "{effort:?} {limit:?}");
        }
    }

    #[test]
    fn model_ids_that_genai_would_cut() {
        for (model, expected) in [
            ("claude-x-high", Some("claude-x-high")),
            ("a::claude-opus-5-6", Some("a::claude-opus-5-6")),
            ("claude-opus-5-6", None),
        ] {
            let extra = built(model, None).extra;
            assert_eq!(extra.get("model").and_then(Value::as_str), expected);
        }
    }

    #[test]
    fn version_header() {
        let plain = with_version(ChatOptions::default(), None);
        assert!(plain.extra_headers.is_none());
        let newer = with_version(ChatOptions::default(), Some("2026-10-21"));
        let headers = newer.extra_headers.unwrap();
        let sent: Vec<_> = headers.iter().collect();
        assert_eq!(sent.len(), 1);
    }
}
