//! Request parameters. Pure.

use parley_core::llm::{Capabilities, Params, ReasoningEffort, ThinkingType};
use serde_json::{Map, Value, json};

use super::models::thinks_by_default;

/// The smallest thinking budget the API accepts.
const MIN_BUDGET: u32 = 1024;
/// Left for the answer after the thinking budget.
const ANSWER_TOKENS: u32 = 4096;

/// Adapts the effective `params` to the model and returns the fields that replace
/// those of genai's body. Without `max_tokens` genai sends its default for the
/// model, as the API requires a value.
pub(crate) fn anthropic_options(
    params: &mut Params,
    capabilities: &Capabilities,
    model: &str,
) -> Map<String, Value> {
    let accepts = |thinking| capabilities.thinking_types.contains(&thinking);
    let limit = capabilities.max_output_tokens;
    params.max_tokens = params.max_tokens.or(limit);
    let mut extra = Map::new();

    let adaptive = accepts(ThinkingType::Adaptive);
    let summarized = json!({"type": "adaptive", "display": "summarized"});
    let thinking = match params.reasoning {
        // Otherwise the model would think without showing it.
        None if adaptive && thinks_by_default(model) => summarized,
        Some(ReasoningEffort::Off) if accepts(ThinkingType::Disabled) => {
            json!({"type": "disabled"})
        }
        Some(ReasoningEffort::Off) if accepts(ThinkingType::BetweenTools) => {
            json!({"type": "between_tools"})
        }
        Some(effort) if adaptive && effort != ReasoningEffort::Off => {
            extra.insert("output_config".into(), json!({"effort": effort}));
            summarized
        }
        Some(effort) if accepts(ThinkingType::Enabled) => {
            let budget = match effort {
                ReasoningEffort::Medium => 8_000,
                ReasoningEffort::High | ReasoningEffort::XHigh | ReasoningEffort::Max => 24_000,
                _ => MIN_BUDGET,
            };
            let needed = (budget + ANSWER_TOKENS).min(limit.unwrap_or(u32::MAX));
            // genai's default is enough for any budget.
            params.max_tokens = params.max_tokens.map(|tokens| tokens.max(needed));
            let budget = budget
                .min(needed.saturating_sub(MIN_BUDGET))
                .max(MIN_BUDGET);
            json!({"type": "enabled", "budget_tokens": budget})
        }
        _ => Value::Null,
    };
    if !thinking.is_null() {
        extra.insert("thinking".into(), thinking);
    }
    extra
}

#[cfg(test)]
mod tests {
    use super::super::models::known_capabilities;
    use super::*;
    use ReasoningEffort::{High, Low, Max, Medium, Off, XHigh};

    fn built(model: &str, reasoning: Option<ReasoningEffort>) -> Map<String, Value> {
        let mut params = Params {
            reasoning,
            ..Params::default()
        };
        anthropic_options(&mut params, &known_capabilities(model), model)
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
            let sent = built(model, effort);
            assert_eq!(Value::Object(sent), extra, "{model} {effort:?}");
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
            let mut params = Params {
                max_tokens: chosen,
                reasoning: effort,
                ..Params::default()
            };
            let capabilities = Capabilities {
                max_output_tokens: limit,
                ..known_capabilities(model)
            };
            let extra = anthropic_options(&mut params, &capabilities, model);
            assert_eq!(params.max_tokens, max_tokens, "{effort:?} {limit:?}");
            let sent = extra.get("thinking");
            let sent = sent.and_then(|thinking| thinking["budget_tokens"].as_u64());
            assert_eq!(sent, budget, "{effort:?} {limit:?}");
        }
    }
}
