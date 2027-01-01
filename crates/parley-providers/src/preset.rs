//! The provider presets and built-in knowledge about their models.

use genai::adapter::AdapterKind;
use parley_core::endpoint::{Endpoint, EndpointId, PresetId, Protocol};
use parley_core::llm::{Capabilities, ReasoningEffort};

use crate::anthropic;
use ReasoningEffort::{High, Low, Medium, Off, XHigh};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRequirement {
    Required,
    Optional,
    None,
}

/// A provider template: what an endpoint starts from and how it behaves.
#[derive(Debug)]
pub struct PresetInfo {
    pub id: PresetId,
    pub name: &'static str,
    pub protocol: Protocol,
    pub(crate) adapter: AdapterKind,
    /// Empty for Custom.
    pub default_base_url: &'static str,
    pub key: KeyRequirement,
    /// Where to get a key.
    pub key_url: Option<&'static str>,
    /// Label and URL of the website and the pages about limits and terms.
    pub links: &'static [(&'static str, &'static str)],
    /// What it costs and how to use it at no cost, without numbers: limits change often.
    pub cost_hint: &'static str,
}

/// All presets, in the order they are offered.
pub static PRESETS: [PresetInfo; 6] = [
    PresetInfo {
        id: PresetId::Ollama,
        name: "Ollama",
        protocol: Protocol::Ollama,
        adapter: AdapterKind::Ollama,
        default_base_url: "http://localhost:11434",
        key: KeyRequirement::None,
        key_url: None,
        links: &[("Website", "https://ollama.com")],
        cost_hint: "Runs models on this computer; free and private.",
    },
    PresetInfo {
        id: PresetId::Gemini,
        name: "Gemini",
        protocol: Protocol::Gemini,
        adapter: AdapterKind::Gemini,
        default_base_url: "https://generativelanguage.googleapis.com/v1beta/",
        key: KeyRequirement::Required,
        key_url: Some("https://aistudio.google.com/apikey"),
        links: &[
            ("Website", "https://aistudio.google.com"),
            ("Limits", "https://aistudio.google.com/docs/rate-limits"),
            ("Terms", "https://aistudio.google.com/docs/terms"),
        ],
        cost_hint: "Free tier with a Google AI Studio key; limits are per model and much lower \
                    for Flash and Pro than for Flash-Lite. On the free tier Google may use \
                    prompts and replies to improve its products.",
    },
    PresetInfo {
        id: PresetId::OpenRouter,
        name: "OpenRouter",
        protocol: Protocol::OpenAiCompatible,
        adapter: AdapterKind::OpenRouter,
        default_base_url: "https://openrouter.ai/api/v1/",
        key: KeyRequirement::Required,
        key_url: Some("https://openrouter.ai/settings/keys"),
        links: &[
            ("Website", "https://openrouter.ai"),
            ("Limits", "https://openrouter.ai/docs/api/reference/limits"),
            ("Terms", "https://openrouter.ai/privacy"),
        ],
        cost_hint: "Models ending in “:free” cost nothing, with a daily request limit. Providers \
                    of free models may log or use prompts.",
    },
    PresetInfo {
        id: PresetId::Groq,
        name: "Groq",
        protocol: Protocol::OpenAiCompatible,
        adapter: AdapterKind::Groq,
        default_base_url: "https://api.groq.com/openai/v1/",
        key: KeyRequirement::Required,
        key_url: Some("https://console.groq.com/keys"),
        links: &[
            ("Website", "https://groq.com"),
            ("Limits", "https://console.groq.com/docs/rate-limits"),
            ("Terms", "https://groq.com/terms-of-use"),
        ],
        cost_hint: "Free tier with per-minute and per-day limits.",
    },
    PresetInfo {
        id: PresetId::Anthropic,
        name: "Anthropic",
        protocol: Protocol::Anthropic,
        adapter: AdapterKind::Anthropic,
        default_base_url: "https://api.anthropic.com",
        key: KeyRequirement::Required,
        key_url: Some("https://platform.claude.com/settings/keys"),
        links: &[
            ("Website", "https://platform.claude.com"),
            (
                "Limits",
                "https://platform.claude.com/docs/en/api/rate-limits",
            ),
            (
                "Prices",
                "https://platform.claude.com/docs/en/about-claude/pricing",
            ),
            ("Terms", "https://www.anthropic.com/legal/commercial-terms"),
        ],
        cost_hint: "Claude models. No free tier: each reply is paid from the credit of your \
                    Anthropic account.",
    },
    PresetInfo {
        id: PresetId::Custom,
        name: "Custom",
        protocol: Protocol::OpenAiCompatible,
        adapter: AdapterKind::OpenAI,
        default_base_url: "",
        key: KeyRequirement::Optional,
        key_url: None,
        links: &[],
        cost_hint: "Any OpenAI-compatible server, e.g. LM Studio or llama.cpp on this computer.",
    },
];

/// The preset's entry in [`PRESETS`].
pub fn info(id: PresetId) -> &'static PresetInfo {
    let index = match id {
        PresetId::Ollama => 0,
        PresetId::Gemini => 1,
        PresetId::OpenRouter => 2,
        PresetId::Groq => 3,
        PresetId::Anthropic => 4,
        PresetId::Custom => 5,
    };
    &PRESETS[index]
}

impl PresetInfo {
    /// A new endpoint with the preset's defaults.
    pub fn endpoint(&self) -> Endpoint {
        Endpoint {
            id: EndpointId::random(),
            name: self.name.to_owned(),
            protocol: self.protocol,
            preset: self.id,
            base_url: self.default_base_url.to_owned(),
            default_model: None,
            needs_key: self.key == KeyRequirement::Required,
        }
    }
}

/// Built-in facts about models of one preset, by id prefix.
struct KnownModel {
    preset: PresetId,
    prefix: &'static str,
    reasoning: &'static [ReasoningEffort],
    images: bool,
    /// Writes its thinking into the text unless asked for a separate field.
    think_tags: bool,
}

impl KnownModel {
    const fn groq(prefix: &'static str, reasoning: &'static [ReasoningEffort]) -> Self {
        Self {
            preset: PresetId::Groq,
            prefix,
            reasoning,
            images: false,
            think_tags: true,
        }
    }
}

/// The first match counts. From the Groq reasoning and vision docs (2026-12).
static KNOWN_MODELS: &[KnownModel] = &[
    KnownModel {
        // Has no `reasoning_format`; thinking always arrives separately.
        think_tags: false,
        ..KnownModel::groq("openai/gpt-oss-", &[Low, Medium, High])
    },
    KnownModel {
        images: true,
        ..KnownModel::groq("qwen/qwen3.8-", &[Off, Low, Medium, High])
    },
    KnownModel::groq("qwen/qwen3-", &[Off]),
    KnownModel {
        images: true,
        ..KnownModel::groq("meta-models/muse-spark-", &[Low, Medium, High, XHigh])
    },
    KnownModel::groq("minimaxai/minimax-m2", &[]),
];

fn known_model(preset: PresetId, model: &str) -> Option<&'static KnownModel> {
    KNOWN_MODELS
        .iter()
        .find(|k| k.preset == preset && model.starts_with(k.prefix))
}

/// For a model that is not in the provider's list, which says what the others
/// accept: all that can be sent, so the provider decides. `None` if the list says
/// no more than [`known_capabilities`].
pub(crate) fn unlisted_capabilities(preset: PresetId, model: &str) -> Option<Capabilities> {
    matches!(preset, PresetId::Ollama | PresetId::OpenRouter).then(|| Capabilities {
        images: true,
        pdf: preset == PresetId::OpenRouter,
        ..known_capabilities(preset, model)
    })
}

/// Capabilities of a model from built-in knowledge, for lists that do not
/// report them and before a list was loaded.
pub(crate) fn known_capabilities(preset: PresetId, model: &str) -> Capabilities {
    if preset == PresetId::Gemini {
        return gemini_capabilities(model, gemini_thinks(model));
    }
    if preset == PresetId::Anthropic {
        return anthropic::models::known_capabilities(model);
    }
    let Some(known) = known_model(preset, model) else {
        return Capabilities {
            // Such servers do not say what a model accepts; they reject what it
            // does not.
            images: preset == PresetId::Custom,
            tools: !(preset == PresetId::Groq && groq_lacks_tools(model)),
            ..Capabilities::default()
        };
    };
    Capabilities {
        images: known.images,
        reasoning: known.reasoning.iter().copied().collect(),
        thinking_output: true,
        ..Capabilities::default()
    }
}

/// Systems with tools of their own, and small Arabic models.
fn groq_lacks_tools(model: &str) -> bool {
    model.starts_with("groq/compound") || model.starts_with("allam-")
}

/// See [`KnownModel::think_tags`].
pub(crate) fn has_think_tags(preset: PresetId, model: &str) -> bool {
    known_model(preset, model).is_some_and(|k| k.think_tags)
}

/// Capabilities of a Gemini API model that follow from its id.
pub(crate) fn gemini_capabilities(model: &str, thinking: bool) -> Capabilities {
    let gemini = model.starts_with("gemini-");
    Capabilities {
        images: gemini,
        pdf: gemini,
        // Gemma models reject system instructions.
        system_prompt: !model.starts_with("gemma-"),
        reasoning: if thinking {
            gemini_reasoning(model).iter().copied().collect()
        } else {
            [].into()
        },
        thinking_output: thinking,
        // Gemma 3 and older cannot call functions.
        tools: (gemini && !has_other_use(model)) || model.starts_with("gemma-4"),
        ..Capabilities::default()
    }
}

/// The version after `gemini-`, e.g. `(3, 1)` for `gemini-3.1-pro-preview`.
pub(crate) fn gemini_version(model: &str) -> Option<(u32, u32)> {
    let version = model.strip_prefix("gemini-")?.split('-').next()?;
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Gemini 3 and later work best at their default temperature, at Google and
/// `OpenRouter` alike.
pub fn prefers_default_temperature(model: &str) -> bool {
    let model = model.strip_prefix("google/").unwrap_or(model);
    gemini_version(model).is_some_and(|version| version >= (3, 0))
}

/// Efforts genai can express: a thinking level for Gemini 3+ and Gemma 4 (which
/// cannot be turned off), a token budget for Gemini 2.5. None for ids without a
/// version (`gemini-flash-latest`): which of the two applies is unknown.
fn gemini_reasoning(model: &str) -> &'static [ReasoningEffort] {
    match gemini_version(model) {
        Some((3.., _)) => &[Low, Medium, High],
        Some((2, 5)) if model.contains("-pro") => &[Low, Medium, High],
        Some((2, 5)) => &[Off, Low, Medium, High],
        None if model.starts_with("gemma-4") => &[Low, Medium, High],
        _ => &[],
    }
}

/// Whether a chat model of this id thinks; the models list is authoritative.
fn gemini_thinks(model: &str) -> bool {
    gemini_version(model).is_some_and(|v| v >= (2, 5)) && !has_other_use(model)
}

/// Not for chats with text.
fn has_other_use(model: &str) -> bool {
    const OTHER_USES: [&str; 5] = ["image", "tts", "live", "audio", "embedding"];
    OTHER_USES.iter().any(|word| model.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_have_what_their_form_needs() {
        for preset in &PRESETS {
            assert_eq!(info(preset.id).id, preset.id);
            let links = preset.links.iter().map(|(_, url)| *url);
            for url in links.chain(preset.key_url) {
                assert!(url.starts_with("https://"), "{url}");
            }
            assert_eq!(
                preset.key_url.is_some(),
                preset.key == KeyRequirement::Required,
                "{}",
                preset.name
            );
            assert!(!preset.cost_hint.contains(|c: char| c.is_ascii_digit()));

            let endpoint = preset.endpoint();
            assert_eq!(endpoint.preset, preset.id);
            assert_eq!(endpoint.protocol, preset.protocol);
            assert_eq!(endpoint.needs_key, preset.key == KeyRequirement::Required);
        }
        for id in [PresetId::Gemini, PresetId::OpenRouter, PresetId::Groq] {
            assert!(info(id).default_base_url.starts_with("https://"));
            assert!(matches!(
                info(id).links,
                [("Website", _), ("Limits", _), ("Terms", _)]
            ));
        }
        for id in [PresetId::Gemini, PresetId::OpenRouter] {
            assert!(info(id).cost_hint.contains("may"), "data use of {id:?}");
        }
    }

    fn efforts(preset: PresetId, model: &str) -> Vec<ReasoningEffort> {
        known_capabilities(preset, model)
            .reasoning
            .into_iter()
            .collect()
    }

    #[test]
    fn known_reasoning_levels() {
        use PresetId::{Custom, Gemini, Groq};
        for (preset, model, expected) in [
            (Groq, "openai/gpt-oss-120b", vec![Low, Medium, High]),
            (Groq, "qwen/qwen3-32b", vec![Off]),
            (Groq, "qwen/qwen3.8-27b", vec![Off, Low, Medium, High]),
            (
                Groq,
                "meta-models/muse-spark-open",
                vec![Low, Medium, High, XHigh],
            ),
            (Groq, "llama-3.3-70b-versatile", vec![]),
            (Custom, "openai/gpt-oss-120b", vec![]),
            (Gemini, "gemini-3.1-pro-preview", vec![Low, Medium, High]),
            (Gemini, "gemini-4-carbon", vec![Low, Medium, High]),
            (Gemini, "gemini-2.5-pro", vec![Low, Medium, High]),
            (Gemini, "gemini-2.5-flash", vec![Off, Low, Medium, High]),
            (Gemini, "gemini-2.5-flash-image", vec![]),
            (Gemini, "gemini-2.0-flash", vec![]),
            (Gemini, "gemini-flash-latest", vec![]),
            (Gemini, "gemma-4-31b-it", vec![]),
        ] {
            assert_eq!(efforts(preset, model), expected, "{model}");
        }
        let gemma: Vec<_> = gemini_capabilities("gemma-4-31b-it", true)
            .reasoning
            .into_iter()
            .collect();
        assert_eq!(gemma, [Low, Medium, High]);
    }

    #[test]
    fn gemini_3_prefers_its_temperature() {
        for (model, expected) in [
            ("gemini-3.8-flash", true),
            ("google/gemini-3-pro", true),
            ("gemini-2.5-flash", false),
            ("gemini-flash-latest", false),
            ("gemma-4-31b-it", false),
        ] {
            assert_eq!(prefers_default_temperature(model), expected, "{model}");
        }
    }

    #[test]
    fn known_media_and_system_prompt() {
        let gemini = known_capabilities(PresetId::Gemini, "gemini-3.8-flash");
        assert!(gemini.images && gemini.pdf && gemini.system_prompt && gemini.thinking_output);
        let gemma = known_capabilities(PresetId::Gemini, "gemma-3-27b-it");
        assert!(!gemma.images && !gemma.system_prompt && !gemma.thinking_output);
        for (preset, model, images) in [
            (PresetId::Groq, "qwen/qwen3.8-27b", true),
            (PresetId::Groq, "meta-models/muse-spark-open", true),
            (PresetId::Groq, "llama-3.3-70b-versatile", false),
            (PresetId::Groq, "unknown", false),
            (PresetId::Custom, "unknown", true),
            (PresetId::OpenRouter, "unknown", false),
        ] {
            let known = known_capabilities(preset, model);
            assert_eq!((known.images, known.pdf), (images, false), "{model}");
        }
        assert_eq!(
            known_capabilities(PresetId::Ollama, "anything"),
            Capabilities::default()
        );
    }

    #[test]
    fn known_tool_support() {
        use PresetId::{Custom, Gemini, Groq, Ollama, OpenRouter};
        for (preset, model, expected) in [
            (Gemini, "gemini-3.8-flash", true),
            (Gemini, "gemini-flash-latest", true),
            (Gemini, "gemini-2.5-flash-image", false),
            (Gemini, "gemma-4-31b-it", true),
            (Gemini, "gemma-3-27b-it", false),
            (Groq, "openai/gpt-oss-120b", true),
            (Groq, "llama-3.3-70b-versatile", true),
            (Groq, "groq/compound-mini", false),
            (Groq, "allam-2-7b", false),
            (Custom, "unknown", true),
            (Ollama, "unknown", true),
            (OpenRouter, "unknown", true),
        ] {
            let known = known_capabilities(preset, model);
            assert_eq!(known.tools, expected, "{model}");
        }
    }

    #[test]
    fn think_tags_only_where_the_format_can_be_chosen() {
        assert!(has_think_tags(PresetId::Groq, "qwen/qwen3-32b"));
        assert!(!has_think_tags(PresetId::Groq, "openai/gpt-oss-20b"));
        assert!(!has_think_tags(PresetId::Groq, "llama-3.1-8b-instant"));
        assert!(!has_think_tags(PresetId::OpenRouter, "qwen/qwen3-32b"));
    }
}
