//! Parley requests → genai requests and options. Pure.

use std::collections::BTreeSet;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use genai::chat::{
    Binary, ChatMessage as GenaiMessage, ChatOptions, ChatRequest as GenaiRequest, ContentPart,
    MessageContent, ReasoningEffort as GenaiEffort,
};
use genai::resolver::{AuthData, Endpoint as GenaiEndpoint};
use genai::{Headers, ModelIden, ServiceTarget};
use parley_core::domain::AttachmentKind;
use parley_core::endpoint::{PresetId, Protocol};
use parley_core::llm::{
    ApiKey, Capabilities, ChatRequest, ErrorKind, Part, ProviderError, ReasoningEffort,
    ResolvedAttachment, Role, ThinkingBlock, effective_params,
};
use serde_json::{Map, Value, json};

use crate::anthropic::options::anthropic_options;
use crate::anthropic::{self, thinking};
use crate::preset::{PresetInfo, gemini_version, has_think_tags};
use crate::tools::{call_parts, genai_tools, replace_ids, result_messages};

/// Reasoning models can be silent for minutes.
const READ_TIMEOUT: Duration = Duration::from_secs(300);
const HEADER_TIMEOUT: Duration = Duration::from_secs(120);
/// Local servers may send nothing until they have loaded the model and read the
/// prompt.
const LOCAL_TIMEOUT: Duration = Duration::from_mins(30);

/// Where a request goes. `base_url` ends with `/`.
pub(crate) fn service_target(
    preset: &PresetInfo,
    base_url: &str,
    key: Option<&ApiKey>,
    model: &str,
) -> ServiceTarget {
    let auth = match key {
        Some(key) => AuthData::from_single(key.expose()),
        // genai would send an empty `Authorization` header.
        None if preset.protocol == Protocol::OpenAiCompatible => AuthData::RequestOverride {
            url: format!("{base_url}chat/completions"),
            headers: Headers::default(),
        },
        None => AuthData::None,
    };
    ServiceTarget {
        endpoint: GenaiEndpoint::from_owned(base_url),
        auth,
        model: ModelIden::new(preset.adapter, model),
    }
}

pub(crate) fn chat_options(
    request: &ChatRequest,
    capabilities: &Capabilities,
    preset: &PresetInfo,
) -> ChatOptions {
    let (header_timeout, read_timeout) = match preset.id {
        PresetId::Ollama | PresetId::Custom => (LOCAL_TIMEOUT, LOCAL_TIMEOUT),
        PresetId::Gemini | PresetId::OpenRouter | PresetId::Groq | PresetId::Anthropic => {
            (HEADER_TIMEOUT, READ_TIMEOUT)
        }
    };
    let mut options = ChatOptions::default()
        .with_capture_usage(true)
        .with_stream_header_timeout(header_timeout)
        .with_stream_read_timeout(read_timeout);
    let mut params = effective_params(&request.params, capabilities);
    let mut extra = Map::new();
    if preset.protocol == Protocol::Anthropic {
        extra = anthropic_options(&mut params, capabilities, &request.model);
        // genai gives thinking blocks with their signatures only then.
        options = options.with_capture_reasoning_content(true);
        let version = Headers::from(("anthropic-version", anthropic::VERSION));
        options = options.with_extra_headers(version);
    }
    if let Some(temperature) = params.temperature {
        // Rounded so that 0.7 is not sent as 0.699999988079071.
        let temperature = (f64::from(temperature) * 1000.0).round() / 1000.0;
        options = options.with_temperature(temperature);
    }
    if let Some(tokens) = params.max_tokens {
        options = options.with_max_tokens(tokens);
    }

    let effort = params.reasoning;
    // Requests thought summaries, which Gemini rejects if the model does not
    // think. The other adapters return thinking anyway and would only copy it.
    // 2.5 Flash-Lite thinks only if asked to; an alias may name it.
    let off_by_default = request.model.contains("flash-lite")
        && gemini_version(&request.model).is_none_or(|v| v <= (2, 5));
    let thinks = capabilities.thinking_output
        && effort != Some(ReasoningEffort::Off)
        && (effort.is_some() || !off_by_default);
    if preset.id == PresetId::Gemini && thinks {
        options = options.with_capture_reasoning_content(true);
    }
    if !request.tools.is_empty() {
        options = options.with_capture_tool_calls(true);
        if preset.id == PresetId::OpenRouter {
            // Also its `reasoning_details`, which have to go back with the calls.
            options = options.with_capture_reasoning_content(true);
        }
    }
    let genai_effort = match preset.id {
        PresetId::Gemini => Some(gemini_effort(effort)),
        PresetId::OpenRouter => {
            if let Some(effort) = effort {
                let effort = match effort {
                    ReasoningEffort::Off => "none".to_owned(),
                    _ => genai_effort(effort).to_string(),
                };
                extra.insert("reasoning".into(), json!({ "effort": effort }));
            }
            None
        }
        PresetId::Ollama => effort.map(|e| ollama_effort(e, &capabilities.reasoning)),
        PresetId::Groq | PresetId::Custom => effort.map(genai_effort),
        // See `anthropic_options`. Without one, genai would read an effort from
        // the end of the model id.
        PresetId::Anthropic => has_effort_suffix(&request.model).then_some(GenaiEffort::Zero),
    };
    if has_think_tags(preset.id, &request.model) {
        extra.insert("reasoning_format".into(), "parsed".into());
    }
    if matches!(
        preset.protocol,
        Protocol::OpenAiCompatible | Protocol::Anthropic
    ) {
        extra.extend(keep_model_id(&request.model, genai_effort.is_some()));
    }
    if let Some(effort) = genai_effort {
        options = options.with_reasoning_effort(effort);
    }
    if !extra.is_empty() {
        options = options.with_extra_body(Value::Object(extra));
    }
    options
}

/// genai cuts `x::` off the start of a model id and, if no effort is set, an
/// effort word off its end (`qwen/qwen3-max`). The extra body overrides both.
fn keep_model_id(model: &str, has_effort: bool) -> Map<String, Value> {
    let mut extra = Map::new();
    let has_suffix = !has_effort && has_effort_suffix(model);
    if has_suffix {
        extra.insert("reasoning_effort".into(), Value::Null);
    }
    if has_suffix || model.contains("::") {
        extra.insert("model".into(), model.into());
    }
    extra
}

fn has_effort_suffix(model: &str) -> bool {
    GenaiEffort::from_model_name(model).0.is_some()
}

fn genai_effort(effort: ReasoningEffort) -> GenaiEffort {
    match effort {
        ReasoningEffort::Off => GenaiEffort::Zero,
        ReasoningEffort::Low => GenaiEffort::Low,
        ReasoningEffort::High => GenaiEffort::High,
        ReasoningEffort::XHigh => GenaiEffort::XHigh,
        ReasoningEffort::Max => GenaiEffort::Max,
        ReasoningEffort::Medium => GenaiEffort::Medium,
    }
}

/// A model that only has thinking on or off (Off and Medium here) gets
/// `think: true`, which genai sends for a budget, instead of a level.
fn ollama_effort(effort: ReasoningEffort, supported: &BTreeSet<ReasoningEffort>) -> GenaiEffort {
    let on_off = supported
        .iter()
        .all(|e| matches!(e, ReasoningEffort::Off | ReasoningEffort::Medium));
    if on_off && effort != ReasoningEffort::Off {
        GenaiEffort::Budget(1)
    } else {
        genai_effort(effort)
    }
}

/// Always an explicit effort: genai would else cut an effort word off the model
/// id, which is in the URL. `Zero` sends no thinking config (model default).
fn gemini_effort(effort: Option<ReasoningEffort>) -> GenaiEffort {
    match effort {
        None => GenaiEffort::Zero,
        Some(ReasoningEffort::Off) => GenaiEffort::Budget(0),
        Some(effort) => genai_effort(effort),
    }
}

/// Also the index of the first message after the last one of the user, where the
/// running turn begins.
pub(crate) fn to_genai_request(
    mut request: ChatRequest,
    capabilities: &Capabilities,
    preset: &PresetInfo,
) -> Result<(GenaiRequest, usize), ProviderError> {
    let system = request
        .system
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let (system, mut inline_system) = if capabilities.system_prompt {
        (system, None)
    } else {
        (None, system)
    };

    let is_anthropic = preset.protocol == Protocol::Anthropic;
    if preset.id != PresetId::Gemini {
        replace_ids(&mut request.messages, is_anthropic);
    }
    // Also by way of OpenRouter.
    let is_claude = is_anthropic || request.model.contains("claude");
    let tools = genai_tools(request.tools, is_claude)?;
    let mut messages = Vec::with_capacity(request.messages.len());
    let mut turn_start = 0;
    for message in request.messages {
        if message.role == Role::Tool {
            messages.extend(result_messages(message.parts, preset.protocol)?);
            continue;
        }
        let mut parts = Vec::new();
        for part in message.parts {
            match part {
                Part::Text(text) if text.is_empty() => {}
                // Rejected, though Claude may write such a block.
                Part::Text(text) if is_anthropic && text.trim().is_empty() => {}
                // Claude gets its reply back unchanged.
                Part::Text(text) if is_anthropic && message.role == Role::Assistant => {
                    parts.push(ContentPart::Text(text));
                }
                Part::Text(text) => add_text(&mut parts, text),
                Part::Attachment(attachment) => match file_text(&attachment) {
                    Some(text) => add_text(&mut parts, text),
                    None => parts.push(binary(attachment)),
                },
                // Sent back only to the Gemini or Claude model that signed it;
                // others reject or ignore earlier thinking.
                Part::Thinking {
                    signature: Some(signature),
                    model: Some(model),
                    ..
                } if preset.id == PresetId::Gemini && model == request.model => {
                    // genai attaches it to the next part.
                    parts.insert(0, ContentPart::ThoughtSignature(signature));
                }
                Part::Thinking {
                    text,
                    signature: Some(signature),
                    redacted,
                    model: Some(model),
                } if is_anthropic && model == request.model => {
                    parts.extend(thinking::parts(ThinkingBlock {
                        text,
                        signature,
                        redacted,
                    }));
                }
                Part::Thinking { .. } => {}
                Part::ToolUse {
                    id,
                    name,
                    input,
                    signatures,
                } if message.role == Role::Assistant => {
                    let model = &request.model;
                    parts.extend(call_parts(preset, model, id, name, input, signatures));
                }
                _ => return Err(ErrorKind::Unsupported.into()),
            }
        }
        if parts.is_empty() {
            continue;
        }
        match message.role {
            Role::User => {
                if let Some(system) = inline_system.take() {
                    parts.insert(0, ContentPart::Text(format!("{system}\n\n")));
                }
                messages.push(GenaiMessage::user(MessageContent::from_parts(parts)));
                turn_start = messages.len();
            }
            Role::Assistant if is_anthropic => {
                let split = thinking::split(&parts).into_iter();
                let split = split.map(MessageContent::from_parts);
                messages.extend(split.map(GenaiMessage::assistant));
            }
            Role::Assistant => {
                messages.push(GenaiMessage::assistant(MessageContent::from_parts(parts)));
            }
            // Above.
            Role::Tool => {}
        }
    }

    let mut genai = GenaiRequest::new(messages);
    if !tools.is_empty() {
        genai = genai.with_tools(tools);
    }
    if let Some(system) = system {
        genai = genai.with_system(system);
    }
    Ok((genai, turn_start))
}

/// Joined with a text before it: Ollama would get both without a space between.
fn add_text(parts: &mut Vec<ContentPart>, text: String) {
    if let Some(ContentPart::Text(before)) = parts.last_mut() {
        before.push_str("\n\n");
        before.push_str(&text);
    } else {
        parts.push(ContentPart::Text(text));
    }
}

pub(crate) fn binary(attachment: ResolvedAttachment) -> ContentPart {
    let data = BASE64.encode(&**attachment.data.expose());
    let name = Some(attachment.file_name);
    ContentPart::Binary(Binary::from_base64(attachment.media_type, data, name))
}

/// The content of a text file with its name; `None` for images and PDFs.
pub(crate) fn file_text(attachment: &ResolvedAttachment) -> Option<String> {
    if matches!(attachment.kind, AttachmentKind::Image | AttachmentKind::Pdf) {
        return None;
    }
    let name = attachment.file_name.replace('"', "'");
    let text = String::from_utf8_lossy(attachment.data.expose());
    Some(format!("<file name=\"{name}\">\n{text}\n</file>"))
}

/// A file as the tests attach it.
#[cfg(test)]
pub(crate) fn attached(
    kind: AttachmentKind,
    file_name: &str,
    media_type: &str,
    data: &[u8],
) -> Part {
    Part::Attachment(ResolvedAttachment {
        file_name: file_name.into(),
        media_type: media_type.into(),
        kind,
        data: parley_core::Redacted::new(data.to_vec().into()),
    })
}

#[cfg(test)]
mod tests {
    use parley_core::Redacted;
    use parley_core::llm::{ChatMessage, Params};
    use parley_core::tools::ToolSpec;

    use super::*;
    use crate::preset::{info, known_capabilities};
    use ReasoningEffort::{High, Low, Max, Medium, Off, XHigh};

    fn request(model: &str, params: Params) -> ChatRequest {
        ChatRequest {
            model: model.into(),
            params,
            ..ChatRequest::default()
        }
    }

    fn with_reasoning(levels: &[ReasoningEffort]) -> Capabilities {
        Capabilities {
            reasoning: levels.iter().copied().collect(),
            ..Capabilities::default()
        }
    }

    #[test]
    fn target_per_preset() {
        let key = Redacted::new("k".to_owned());
        for preset in &crate::preset::PRESETS {
            let target = service_target(preset, "http://h/v1/", Some(&key), "m-high");
            assert_eq!(target.endpoint.base_url(), "http://h/v1/");
            assert_eq!(target.model.adapter_kind, preset.adapter);
            assert_eq!(&*target.model.model_name, "m-high");
            assert!(matches!(target.auth, AuthData::Key(k) if k == "k"));
        }
        let keyless = service_target(info(PresetId::Custom), "http://h/v1/", None, "m");
        let AuthData::RequestOverride { url, headers } = keyless.auth else {
            panic!("no override");
        };
        assert_eq!(url, "http://h/v1/chat/completions");
        assert_eq!(headers.iter().count(), 0);
        let ollama = service_target(info(PresetId::Ollama), "http://h/", None, "m");
        assert!(matches!(ollama.auth, AuthData::None));
    }

    #[test]
    fn unset_parameters_are_omitted() {
        let options = chat_options(
            &request("m", Params::default()),
            &Capabilities::default(),
            info(PresetId::Groq),
        );
        assert_eq!(options.temperature, None);
        assert_eq!(options.max_tokens, None);
        assert!(options.reasoning_effort.is_none());
        assert_eq!(options.extra_body, None);
        assert_eq!(options.capture_usage, Some(true));
        assert_eq!(options.capture_reasoning_content, None);
        assert_eq!(options.stream_read_timeout, Some(READ_TIMEOUT));
        assert_eq!(options.stream_header_timeout, Some(HEADER_TIMEOUT));
        for preset in [PresetId::Ollama, PresetId::Custom] {
            let request = request("m", Params::default());
            let options = chat_options(&request, &Capabilities::default(), info(preset));
            assert_eq!(options.stream_header_timeout, Some(LOCAL_TIMEOUT));
            assert_eq!(options.stream_read_timeout, Some(LOCAL_TIMEOUT));
        }
    }

    #[test]
    fn calls_are_captured_if_there_are_tools() {
        let captured = |preset, tools: Vec<ToolSpec>| {
            let request = ChatRequest {
                tools,
                ..request("m", Params::default())
            };
            let options = chat_options(&request, &Capabilities::default(), info(preset));
            (
                options.capture_tool_calls,
                options.capture_reasoning_content,
            )
        };
        let tool = || {
            vec![ToolSpec {
                name: "a".into(),
                description: String::new(),
                input_schema: json!({}),
            }]
        };
        assert_eq!(captured(PresetId::OpenRouter, vec![]), (None, None));
        let both = (Some(true), Some(true));
        assert_eq!(captured(PresetId::OpenRouter, tool()), both);
        assert_eq!(captured(PresetId::Groq, tool()), (Some(true), None));
    }

    #[test]
    fn options_have_the_effective_params() {
        let params = Params {
            temperature: Some(0.7),
            max_tokens: Some(9000),
            reasoning: None,
        };
        for (capabilities, temperature, tokens) in [
            (Capabilities::default(), Some(0.7), Some(9000)),
            (
                Capabilities {
                    max_temperature: Some(0.5),
                    max_output_tokens: Some(8192),
                    ..Capabilities::default()
                },
                Some(0.5),
                Some(8192),
            ),
        ] {
            let options = chat_options(&request("m", params), &capabilities, info(PresetId::Groq));
            assert_eq!(options.temperature, temperature);
            assert_eq!(options.max_tokens, tokens);
        }
    }

    #[test]
    fn reasoning_per_preset() {
        use PresetId::{Custom, Gemini, Groq, Ollama, OpenRouter};
        let all = with_reasoning(&[Off, Low, Medium, High, XHigh, Max]);
        for (preset, effort, genai, extra) in [
            (Ollama, None, None, None),
            (Ollama, Some(Off), Some("zero"), None),
            (Ollama, Some(Medium), Some("medium"), None),
            (Gemini, None, Some("zero"), None),
            (Gemini, Some(Off), Some("0"), None),
            (Gemini, Some(High), Some("high"), None),
            (OpenRouter, None, None, None),
            (
                OpenRouter,
                Some(Off),
                None,
                Some(json!({"reasoning": {"effort": "none"}})),
            ),
            (
                OpenRouter,
                Some(XHigh),
                None,
                Some(json!({"reasoning": {"effort": "xhigh"}})),
            ),
            (Groq, Some(Off), Some("zero"), None),
            (Groq, Some(Low), Some("low"), None),
            (Custom, Some(Max), Some("max"), None),
        ] {
            let params = Params {
                reasoning: effort,
                ..Params::default()
            };
            let options = chat_options(&request("m", params), &all, info(preset));
            assert_eq!(
                options.reasoning_effort.map(|e| e.to_string()).as_deref(),
                genai,
                "{preset:?} {effort:?}"
            );
            assert_eq!(options.extra_body, extra, "{preset:?} {effort:?}");
        }
    }

    #[test]
    fn ollama_models_without_levels_get_on_or_off() {
        let on_off = [Off, Medium].into();
        assert_eq!(ollama_effort(Medium, &on_off).to_string(), "1");
        assert_eq!(ollama_effort(Off, &on_off).to_string(), "zero");
        let levels = [Low, Medium, High].into();
        assert_eq!(ollama_effort(Medium, &levels).to_string(), "medium");
    }

    #[test]
    fn effort_words_in_model_ids_are_kept() {
        let extra = |preset, model: &str, reasoning| {
            let params = Params {
                reasoning,
                ..Params::default()
            };
            let capabilities = with_reasoning(&[Low]);
            chat_options(&request(model, params), &capabilities, info(preset)).extra_body
        };
        for word in [
            "zero", "none", "low", "medium", "high", "xhigh", "max", "minimal",
        ] {
            let id = format!("qwen/qwen3-{word}");
            let expected = json!({"model": id, "reasoning_effort": null});
            assert_eq!(
                extra(PresetId::OpenRouter, &id, None),
                Some(expected),
                "{id}"
            );
        }
        assert_eq!(
            extra(PresetId::OpenRouter, "x-max", Some(Low)),
            Some(json!({
                "reasoning": {"effort": "low"},
                "model": "x-max",
                "reasoning_effort": null,
            }))
        );
        // An explicit effort switches the parsing off; the others do not parse.
        assert_eq!(extra(PresetId::Custom, "x-max", Some(Low)), None);
        assert_eq!(
            extra(PresetId::Custom, "a::x-max", Some(Low)),
            Some(json!({"model": "a::x-max"}))
        );
        assert_eq!(extra(PresetId::OpenRouter, "x-max:free", None), None);
        assert_eq!(extra(PresetId::Ollama, "x-max", None), None);
        assert_eq!(extra(PresetId::Gemini, "x-max", None), None);
    }

    #[test]
    fn groq_think_tags_are_parsed_by_the_server() {
        let extra = |model| {
            let capabilities = known_capabilities(PresetId::Groq, model);
            let request = request(model, Params::default());
            let options = chat_options(&request, &capabilities, info(PresetId::Groq));
            options.extra_body
        };
        assert_eq!(
            extra("qwen/qwen3-32b"),
            Some(json!({"reasoning_format": "parsed"}))
        );
        assert_eq!(extra("openai/gpt-oss-20b"), None);
    }

    fn conversation() -> ChatRequest {
        ChatRequest {
            model: "gemini-3.8-flash".into(),
            system: Some("  Be brief.\n".into()),
            messages: vec![
                ChatMessage::text(Role::User, "Hi"),
                ChatMessage {
                    role: Role::Assistant,
                    parts: vec![
                        Part::Thinking {
                            text: "hm".into(),
                            signature: Some("sig".into()),
                            redacted: false,
                            model: Some("gemini-3.8-flash".into()),
                        },
                        Part::Text("Hello".into()),
                    ],
                },
                ChatMessage::text(Role::User, "Bye"),
            ],
            ..ChatRequest::default()
        }
    }

    /// Each message as role and parts.
    fn converted(
        request: &ChatRequest,
        capabilities: &Capabilities,
        preset: PresetId,
    ) -> Vec<String> {
        let genai = to_genai_request(request.clone(), capabilities, info(preset))
            .unwrap()
            .0;
        let mut lines: Vec<_> = genai
            .system
            .iter()
            .map(|s| format!("system: {s}"))
            .collect();
        for message in genai.messages {
            let parts: Vec<_> = message
                .content
                .into_iter()
                .map(|part| match part {
                    ContentPart::Text(text) => format!("{text:?}"),
                    ContentPart::ThoughtSignature(signature) => format!("<{signature}>"),
                    _ => panic!("unexpected part"),
                })
                .collect();
            lines.push(format!("{}: {}", message.role, parts.join(" ")));
        }
        lines
    }

    #[test]
    fn signature_goes_back_to_the_same_gemini_model_only() {
        let capabilities = Capabilities::default();
        let mut request = conversation();
        assert_eq!(
            converted(&request, &capabilities, PresetId::Gemini),
            [
                "system: Be brief.",
                "User: \"Hi\"",
                "Assistant: <sig> \"Hello\"",
                "User: \"Bye\""
            ]
        );
        assert_eq!(
            converted(&request, &capabilities, PresetId::OpenRouter)[2],
            "Assistant: \"Hello\""
        );
        request.model = "gemini-3.5-flash-lite".into();
        assert_eq!(
            converted(&request, &capabilities, PresetId::Gemini)[2],
            "Assistant: \"Hello\""
        );
    }

    #[test]
    fn system_prompt_forms() {
        let mut request = conversation();
        let gemma = Capabilities {
            system_prompt: false,
            ..Capabilities::default()
        };
        let lines = converted(&request, &gemma, PresetId::Gemini);
        assert_eq!(lines[0], "User: \"Be brief.\\n\\n\" \"Hi\"");
        assert_eq!(lines[2], "User: \"Bye\"");

        for blank in [None, Some(String::new()), Some(" \n".into())] {
            request.system = blank;
            for capabilities in [&gemma, &Capabilities::default()] {
                let lines = converted(&request, capabilities, PresetId::Gemini);
                assert_eq!(lines[0], "User: \"Hi\"");
            }
        }
    }

    #[test]
    fn empty_messages_are_left_out() {
        let request = ChatRequest {
            messages: vec![
                ChatMessage::text(Role::User, "a"),
                ChatMessage::text(Role::Assistant, ""),
                ChatMessage::text(Role::User, "b"),
            ],
            ..ChatRequest::default()
        };
        let lines = converted(&request, &Capabilities::default(), PresetId::Groq);
        assert_eq!(lines, ["User: \"a\"", "User: \"b\""]);
    }

    #[test]
    fn attachments_become_parts() {
        use AttachmentKind::{Image, Pdf, Text};
        let request = ChatRequest {
            messages: vec![ChatMessage {
                role: Role::User,
                parts: vec![
                    attached(Text, "a\".rs", "text/plain", b"fn main() {}"),
                    attached(Text, "b.svg", "image/svg+xml", b"<svg/>"),
                    attached(Image, "c.png", "image/png", b"abc"),
                    attached(Pdf, "d.pdf", "application/pdf", b"abcd"),
                    attached(Text, "e.txt", "text/plain", b"caf\xe9"),
                    Part::Text("Look".into()),
                ],
            }],
            ..ChatRequest::default()
        };
        let preset = info(PresetId::Gemini);
        let genai = to_genai_request(request, &Capabilities::default(), preset)
            .unwrap()
            .0;
        let parts = genai.messages.into_iter().next().unwrap().content;
        let parts: Vec<_> = parts
            .into_iter()
            .map(|part| match part {
                ContentPart::Text(text) => text,
                ContentPart::Binary(binary) => {
                    format!("{:?} {}", binary.name.clone().unwrap(), binary.into_url())
                }
                _ => panic!("unexpected part"),
            })
            .collect();
        assert_eq!(
            parts,
            [
                "<file name=\"a'.rs\">\nfn main() {}\n</file>\n\n\
                 <file name=\"b.svg\">\n<svg/>\n</file>",
                "\"c.png\" data:image/png;base64,YWJj",
                "\"d.pdf\" data:application/pdf;base64,YWJjZA==",
                "<file name=\"e.txt\">\ncaf\u{fffd}\n</file>\n\nLook",
            ]
        );
    }
}
