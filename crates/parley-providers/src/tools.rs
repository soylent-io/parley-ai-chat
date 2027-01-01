//! Tools, calls and results between Parley and genai. Pure.

use std::collections::{BTreeMap, BTreeSet};

use genai::ModelIden;
use genai::chat::{
    ChatMessage as GenaiMessage, ContentPart, MessageContent, StreamEnd, Tool, ToolCall,
    ToolResponse,
};
use parley_core::endpoint::{PresetId, Protocol};
use parley_core::llm::{ChatEvent, ChatMessage, ErrorKind, Part, ProviderError};
use parley_core::schema::{Removed, keep_referenced};
use parley_core::tools::ToolSpec;
use serde_json::{Map, Value};

use crate::options::{binary, file_text};
use crate::preset::PresetInfo;

/// The schemas are sent unchanged, except to Claude.
pub(crate) fn genai_tools(
    specs: Vec<ToolSpec>,
    is_claude: bool,
) -> Result<Vec<Tool>, ProviderError> {
    let tool = |mut spec: ToolSpec| {
        if !spec.has_valid_name() {
            return Err(ErrorKind::Unsupported.into());
        }
        if is_claude {
            remove_refused_properties(&mut spec.input_schema);
        }
        Ok(Tool::new(spec.name)
            .with_description(spec.description)
            .with_schema(spec.input_schema))
    };
    specs.into_iter().map(tool).collect()
}

/// Anthropic refuses a request if a tool has a parameter such as `$filter`. Without
/// it, at most the calls that need it fail.
fn remove_refused_properties(schema: &mut Value) {
    const MAX_NAME: usize = 64;
    let is_accepted = |name: &str| {
        let is_valid = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
        (1..=MAX_NAME).contains(&name.len()) && name.chars().all(is_valid)
    };
    let mut removed = vec![];
    if let Some(Value::Object(properties)) = schema.get_mut("properties") {
        properties.retain(|name, property| {
            let is_accepted = is_accepted(name);
            if !is_accepted {
                removed.push(Removed::property(name, property.take()));
            }
            is_accepted
        });
    }
    if let Some(Value::Array(required)) = schema.get_mut("required") {
        required.retain(|name| name.as_str().is_none_or(is_accepted));
    }
    keep_referenced(schema, removed);
}

/// A call of an assistant message, after what has to go back before it.
pub(crate) fn call_parts(
    preset: &PresetInfo,
    model: &str,
    call_id: String,
    fn_name: String,
    fn_arguments: Value,
    signatures: Vec<String>,
) -> Vec<ContentPart> {
    let (mut before, mut thought_signatures) = (Vec::new(), None);
    match preset.id {
        PresetId::Gemini => {
            thought_signatures = Some(signatures).filter(|signatures| !signatures.is_empty());
        }
        PresetId::OpenRouter => {
            let details = signatures
                .iter()
                .filter_map(|s| serde_json::from_str(s).ok());
            let iden = ModelIden::new(preset.adapter, model);
            before.extend(details.map(|data| ContentPart::from_custom(data, Some(iden.clone()))));
        }
        PresetId::Anthropic | PresetId::Groq | PresetId::Ollama | PresetId::Custom => {}
    }
    before.push(ContentPart::ToolCall(ToolCall {
        call_id,
        fn_name,
        fn_arguments,
        thought_signatures,
    }));
    before
}

/// All results in one message, as Anthropic wants them, except for Ollama, to which
/// genai sends only the last one of a message. Results are only text, so images
/// follow in messages of the user, one per result: genai sends the texts of a
/// message to Ollama apart from its images.
pub(crate) fn result_messages(
    results: Vec<Part>,
    protocol: Protocol,
) -> Result<Vec<GenaiMessage>, ProviderError> {
    let mut responses = Vec::new();
    let mut images = Vec::new();
    for result in results {
        let Part::ToolResult {
            tool_use_id,
            name,
            content,
            is_error,
        } = result
        else {
            return Err(ErrorKind::Unsupported.into());
        };
        let mut texts = Vec::new();
        let mut files = Vec::new();
        for part in content {
            match part {
                Part::Text(text) => texts.push(text),
                Part::Attachment(attachment) => {
                    if let Some(text) = file_text(&attachment) {
                        texts.push(text);
                        continue;
                    }
                    if files.is_empty() {
                        files.push(ContentPart::Text(format!("Images returned by {name}:")));
                        texts.push("The images follow.".into());
                    }
                    files.push(binary(attachment));
                }
                _ => return Err(ErrorKind::Unsupported.into()),
            }
        }
        if !files.is_empty() {
            images.push(GenaiMessage::user(MessageContent::from_parts(files)));
        }
        let mut text = texts.join("\n");
        if text.trim().is_empty() {
            "(no output)".clone_into(&mut text);
        }
        if is_error {
            // genai has no flag for it.
            text.insert_str(0, "Error: ");
        }
        responses.push(ToolResponse::new(tool_use_id, text).with_fn_name(name));
    }
    let mut messages: Vec<GenaiMessage> = if protocol == Protocol::Ollama {
        responses.into_iter().map(Into::into).collect()
    } else {
        vec![responses.into()]
    };
    messages.extend(images);
    Ok(messages)
}

/// genai makes up such an id for Gemini (`call#name#0`).
const MADE_UP: &str = "call#";

/// Only genai's Gemini adapter knows the ids it made up. Others get ids that are
/// short and have no special characters, which some of them require. Anthropic is
/// `strict`: ids of any provider must have this form and be unique in the chat.
pub(crate) fn replace_ids(messages: &mut [ChatMessage], strict: bool) {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut ids = BTreeMap::new();
    let mut used = BTreeSet::new();
    let mut count = 0;
    for part in messages.iter_mut().flat_map(|message| &mut message.parts) {
        match part {
            Part::ToolUse { id, .. } => {
                let is_valid = || id.chars().all(is_plain) && !used.contains(id);
                if !id.starts_with(MADE_UP) && (!strict || is_valid()) {
                    used.insert(id.clone());
                    continue;
                }
                count += 1;
                let new = format!("parley_{count}");
                // A later reply may have the same id again.
                ids.insert(std::mem::replace(id, new.clone()), new);
            }
            Part::ToolResult { tool_use_id, .. } => {
                if let Some(new) = ids.get(tool_use_id) {
                    tool_use_id.clone_from(new);
                }
            }
            _ => {}
        }
    }
}

/// The tool calls of a reply while it streams.
pub(crate) struct Calls {
    preset: PresetId,
    /// Each chunk is a complete call with its own signature, which the end of the
    /// stream gives to another call. Otherwise chunks are fragments.
    complete_chunks: bool,
    /// Given to calls.
    ids: BTreeSet<String>,
    /// Calls that came as fragments: genai's id, ours and whether it is complete.
    started: Vec<(String, String, bool)>,
    /// With our ids.
    complete: Vec<ToolCall>,
}

impl Calls {
    pub(crate) fn new(preset: PresetId) -> Self {
        Self {
            preset,
            complete_chunks: matches!(preset, PresetId::Gemini | PresetId::Ollama),
            ids: BTreeSet::new(),
            started: Vec::new(),
            complete: Vec::new(),
        }
    }

    /// Announces the call unless that was done.
    pub(crate) fn chunk(&mut self, call: ToolCall) -> Option<ChatEvent> {
        if call.fn_name.is_empty() {
            return None;
        }
        if self.complete_chunks {
            let id = self.unique(&call.call_id, &call.fn_name);
            let start = start(&id, &call.fn_name);
            self.complete.push(ToolCall {
                call_id: id,
                ..call
            });
            return Some(start);
        }
        if self.started.iter().any(|(raw, ..)| *raw == call.call_id) {
            return None;
        }
        let id = self.unique(&call.call_id, &call.fn_name);
        let start = start(&id, &call.fn_name);
        self.started.push((call.call_id, id, false));
        Some(start)
    }

    /// The complete calls, each announced before it if it was not. `is_cut`: the
    /// reply was too long, so the last one may not be complete.
    pub(crate) fn end(&mut self, end: StreamEnd, is_cut: bool) -> Vec<ChatEvent> {
        let mut events = Vec::new();
        let mut details = Vec::new();
        if !self.complete_chunks {
            let parts = end.captured_content.map(MessageContent::into_parts);
            for part in parts.unwrap_or_default() {
                match part {
                    ContentPart::Custom(part)
                        if self.preset == PresetId::OpenRouter
                            && part.typ().is_some_and(|t| t.starts_with("reasoning")) =>
                    {
                        details.push(part.data.to_string());
                    }
                    ContentPart::ToolCall(call) => {
                        let mut started = self.started.iter_mut();
                        let started = started
                            .find(|(raw, _, is_complete)| *raw == call.call_id && !is_complete);
                        let id = if let Some((_, id, is_complete)) = started {
                            *is_complete = true;
                            id.clone()
                        } else {
                            let id = self.unique(&call.call_id, &call.fn_name);
                            events.push(start(&id, &call.fn_name));
                            id
                        };
                        self.complete.push(ToolCall {
                            call_id: id,
                            thought_signatures: None,
                            ..call
                        });
                    }
                    _ => {}
                }
            }
        }
        let calls = std::mem::take(&mut self.complete);
        let last = calls.len().saturating_sub(1);
        for (index, call) in calls.into_iter().enumerate() {
            let has_none = matches!(&call.fn_arguments, Value::String(s) if s.trim().is_empty());
            let (input, mut invalid_input) = arguments(call.fn_arguments);
            if is_cut && index == last && has_none {
                // Not a call without arguments: they did not come.
                invalid_input = Some(String::new());
            }
            let mut signatures = call.thought_signatures.unwrap_or_default();
            signatures.append(&mut details);
            events.push(ChatEvent::ToolCall {
                id: call.call_id,
                name: call.fn_name,
                input,
                invalid_input,
                signatures,
            });
        }
        events
    }

    /// Whether the signature came with a call, not with the thinking.
    pub(crate) fn has_signature(&self, signature: &str) -> bool {
        let mut signatures = self.complete.iter().flat_map(|c| &c.thought_signatures);
        signatures.any(|signatures| signatures.iter().any(|s| s == signature))
    }

    /// genai makes up ids for Gemini (`call#name#0`), counting from 0 in every
    /// chunk. It knows them by this form and does not send them back, so others
    /// must have it too.
    fn unique(&mut self, raw: &str, name: &str) -> String {
        let made_up = raw.starts_with(MADE_UP);
        let base = if raw.is_empty() { "call" } else { raw };
        let others = (1..).map(|n| {
            if made_up {
                format!("{MADE_UP}{name}#{n}")
            } else {
                format!("{base}_{n}")
            }
        });
        let first = (!raw.is_empty()).then(|| raw.to_owned());
        let mut ids = first.into_iter().chain(others);
        let id = ids.find(|id| !self.ids.contains(id)).unwrap_or_default();
        self.ids.insert(id.clone());
        id
    }
}

fn start(id: &str, name: &str) -> ChatEvent {
    ChatEvent::ToolCallStart {
        id: id.to_owned(),
        name: name.to_owned(),
    }
}

/// An object, and what came if that was none.
fn arguments(arguments: Value) -> (Value, Option<String>) {
    let empty = || Value::Object(Map::new());
    match arguments {
        Value::Object(_) => (arguments, None),
        Value::Null => (empty(), None),
        Value::String(text) if text.trim().is_empty() => (empty(), None),
        // genai keeps what it cannot parse.
        Value::String(text) => match serde_json::from_str(&text) {
            Ok(Value::Object(object)) => (Value::Object(object), None),
            _ => (empty(), Some(text)),
        },
        other => (empty(), Some(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use parley_core::domain::AttachmentKind;
    use parley_core::llm::Role;
    use serde_json::json;

    use super::*;
    use crate::options::attached;

    fn call(id: &str, name: &str, arguments: Value, signature: Option<&str>) -> ToolCall {
        ToolCall {
            call_id: id.into(),
            fn_name: name.into(),
            fn_arguments: arguments,
            thought_signatures: signature.map(|s| vec![s.to_owned()]),
        }
    }

    fn end(parts: Vec<ContentPart>) -> StreamEnd {
        StreamEnd {
            captured_content: Some(MessageContent::from_parts(parts)),
            ..StreamEnd::default()
        }
    }

    fn complete(id: &str, name: &str, input: Value, signatures: &[&str]) -> ChatEvent {
        ChatEvent::ToolCall {
            id: id.into(),
            name: name.into(),
            input,
            invalid_input: None,
            signatures: signatures.iter().map(|s| (*s).into()).collect(),
        }
    }

    #[test]
    fn names_are_checked() {
        let spec = |name: &str| ToolSpec {
            name: name.into(),
            description: "d".into(),
            input_schema: json!({"$ref": "#/x"}),
        };
        let tools = genai_tools(vec![spec("files__read-1")], true).unwrap();
        assert_eq!(tools[0].schema, Some(json!({"$ref": "#/x"})));
        for name in ["", "a b", "ä"] {
            let error = genai_tools(vec![spec("a"), spec(name)], false).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Unsupported, "{name:?}");
        }
    }

    #[test]
    fn claude_gets_only_properties_it_accepts() {
        let long = "a".repeat(65);
        let given = json!({
            "type": "object",
            "properties": {
                "$filter": {"type": "string"},
                "@type": {},
                "a.b-c_1": {"properties": {"$x": {"$ref": "#/properties/$filter"}}},
                "": {},
                &long: {},
            },
            "required": ["$filter", "a.b-c_1"],
        });
        let kept = json!({
            "type": "object",
            "properties": {"a.b-c_1": {"properties": {"$x": {"$ref": "#/$defs/part_1"}}}},
            "required": ["a.b-c_1"],
            "$defs": {"part_1": {"type": "string"}},
        });
        for (is_claude, expected) in [(true, kept), (false, given.clone())] {
            let spec = ToolSpec {
                name: "a".into(),
                description: String::new(),
                input_schema: given.clone(),
            };
            let tools = genai_tools(vec![spec], is_claude).unwrap();
            assert_eq!(tools[0].schema, Some(expected));
        }
    }

    #[test]
    fn complete_chunks_keep_their_signatures_and_get_unique_ids() {
        let mut calls = Calls::new(PresetId::Gemini);
        for (raw, id, signature) in [
            ("call#a#0", "call#a#0", Some("s1")),
            ("call#a#0", "call#a#1", None),
            ("call#a#1", "call#a#2", Some("s2")),
            ("x", "x", None),
            ("", "call_1", None),
        ] {
            let started = calls.chunk(call(raw, "a", json!({"q": raw}), signature));
            assert_eq!(started, Some(start(id, "a")));
        }
        assert!(calls.has_signature("s2") && !calls.has_signature("s3"));
        // genai gives all signatures to the first call there.
        let all = call("call#a#0", "a", json!({}), Some("wrong"));
        assert_eq!(
            calls.end(end(vec![ContentPart::ToolCall(all)]), false),
            [
                complete("call#a#0", "a", json!({"q": "call#a#0"}), &["s1"]),
                complete("call#a#1", "a", json!({"q": "call#a#0"}), &[]),
                complete("call#a#2", "a", json!({"q": "call#a#1"}), &["s2"]),
                complete("x", "a", json!({"q": "x"}), &[]),
                complete("call_1", "a", json!({"q": ""}), &[]),
            ]
        );
    }

    #[test]
    fn fragments_are_announced_once() {
        let mut calls = Calls::new(PresetId::Groq);
        let chunk = |id: &str, name: &str| call(id, name, "{".into(), None);
        assert_eq!(calls.chunk(chunk("1", "a")), Some(start("1", "a")));
        assert_eq!(calls.chunk(chunk("1", "a")), None);
        assert_eq!(calls.chunk(chunk("2", "")), None);
        assert_eq!(calls.chunk(chunk("", "b")), Some(start("call_1", "b")));
        let parts = [
            call("1", "a", json!({"q": 1}), None),
            call("2", "c", "".into(), None),
            call("", "b", Value::Null, None),
            call("", "b", json!({}), None),
        ];
        assert_eq!(
            calls.end(end(parts.map(ContentPart::ToolCall).into()), false),
            [
                start("2", "c"),
                start("call_2", "b"),
                complete("1", "a", json!({"q": 1}), &[]),
                complete("2", "c", json!({}), &[]),
                complete("call_1", "b", json!({}), &[]),
                complete("call_2", "b", json!({}), &[]),
            ]
        );
    }

    #[test]
    fn a_call_cut_before_its_arguments_is_invalid() {
        let parts = || {
            let call = |id| ContentPart::ToolCall(call(id, "a", "".into(), None));
            vec![call("1"), call("2")]
        };
        for (is_cut, expected) in [(false, None), (true, Some(""))] {
            let events = Calls::new(PresetId::Groq).end(end(parts()), is_cut);
            let invalid = events.iter().filter_map(|event| match event {
                ChatEvent::ToolCall { invalid_input, .. } => Some(invalid_input.as_deref()),
                _ => None,
            });
            assert_eq!(invalid.collect::<Vec<_>>(), [None, expected]);
        }
    }

    #[test]
    fn ids_are_replaced() {
        let step = |id: &str| {
            let call = Part::ToolUse {
                id: id.into(),
                name: "a".into(),
                input: json!({}),
                signatures: vec![],
            };
            let result = Part::ToolResult {
                tool_use_id: id.into(),
                name: "a".into(),
                content: vec![],
                is_error: false,
            };
            [(Role::Assistant, call), (Role::Tool, result)].map(|(role, part)| ChatMessage {
                role,
                parts: vec![part],
            })
        };
        let steps = |ids: [&str; 3]| ids.map(step).concat();
        for (strict, sent, expected) in [
            (
                false,
                ["call#a#0", "x", "call#a#0"],
                ["parley_1", "x", "parley_2"],
            ),
            (false, ["f.a:0", "x", "x"], ["f.a:0", "x", "x"]),
            (true, ["f.a:0", "x", "x"], ["parley_1", "x", "parley_2"]),
        ] {
            let mut messages = steps(sent);
            replace_ids(&mut messages, strict);
            assert_eq!(messages, steps(expected), "{sent:?}");
        }
    }

    #[test]
    fn arguments_that_are_no_object() {
        for (raw, input, invalid) in [
            (json!({"a": 1}), json!({"a": 1}), None),
            (json!(""), json!({}), None),
            (json!(" "), json!({}), None),
            (Value::Null, json!({}), None),
            (json!("{\"a\": 1}"), json!({"a": 1}), None),
            (json!("{\"a\""), json!({}), Some("{\"a\"")),
            (json!([1]), json!({}), Some("[1]")),
            (json!("[1]"), json!({}), Some("[1]")),
        ] {
            let expected = (input, invalid.map(str::to_owned));
            assert_eq!(arguments(raw.clone()), expected, "{raw}");
        }
    }

    #[test]
    fn reasoning_details_go_with_the_first_call_of_openrouter() {
        let detail = json!({"type": "reasoning.encrypted", "data": "x"});
        let parts = || {
            vec![
                ContentPart::from_custom(detail.clone(), None),
                ContentPart::from_custom(json!({"type": "other"}), None),
                ContentPart::ToolCall(call("1", "a", json!({}), None)),
                ContentPart::ToolCall(call("2", "a", json!({}), None)),
            ]
        };
        let text = detail.to_string();
        for (preset, signatures) in [
            (PresetId::OpenRouter, &[text.as_str()][..]),
            (PresetId::Custom, &[]),
        ] {
            let events = Calls::new(preset).end(end(parts()), false);
            assert_eq!(events[2], complete("1", "a", json!({}), signatures));
            assert_eq!(events[3], complete("2", "a", json!({}), &[]));
        }
    }

    #[test]
    fn signatures_go_back_as_they_came() {
        let sent = |preset, signature: &str| {
            let preset = crate::preset::info(preset);
            let parts = call_parts(
                preset,
                "m",
                "1".into(),
                "a".into(),
                json!({}),
                vec![signature.into()],
            );
            let kinds = parts.into_iter().map(|part| match part {
                ContentPart::Custom(part) => part.data.to_string(),
                ContentPart::ToolCall(call) => format!("{:?}", call.thought_signatures),
                _ => panic!("unexpected part"),
            });
            kinds.collect::<Vec<_>>()
        };
        let detail = r#"{"type":"reasoning.text"}"#;
        assert_eq!(sent(PresetId::Gemini, "s"), [r#"Some(["s"])"#]);
        assert_eq!(sent(PresetId::OpenRouter, detail), [detail, "None"]);
        // Not from OpenRouter.
        assert_eq!(sent(PresetId::OpenRouter, "s"), ["None"]);
        assert_eq!(sent(PresetId::Ollama, "s"), ["None"]);
    }

    #[test]
    fn results_are_single_messages_and_images_follow() {
        let result = |id: &str, content, is_error| Part::ToolResult {
            tool_use_id: id.into(),
            name: "a".into(),
            content,
            is_error,
        };
        let text = |text: &str| Part::Text(text.into());
        let image = || attached(AttachmentKind::Image, "i.png", "image/png", b"abc");
        let results = || {
            vec![
                result("1", vec![text("x"), image(), text("y"), image()], false),
                result("2", vec![text("no")], true),
                result("3", vec![], false),
                result("4", vec![image()], false),
            ]
        };
        let together = result_messages(results(), Protocol::Anthropic).unwrap();
        let counts: Vec<_> = together.iter().map(|m| m.content.parts().len()).collect();
        assert_eq!(counts, [4, 3, 2]);
        let messages = result_messages(results(), Protocol::Ollama).unwrap();
        let shown: Vec<_> = messages
            .into_iter()
            .map(|message| {
                let parts = message.content.into_iter().map(|part| match part {
                    ContentPart::Text(text) => text,
                    ContentPart::Binary(image) => image.into_url(),
                    ContentPart::ToolResponse(response) => {
                        assert_eq!(response.fn_name.as_deref(), Some("a"));
                        format!("{} {}", response.call_id, response.content)
                    }
                    _ => panic!("unexpected part"),
                });
                parts.collect::<Vec<_>>()
            })
            .collect();
        let image = "data:image/png;base64,YWJj";
        assert_eq!(
            shown,
            [
                vec!["1 x\nThe images follow.\ny"],
                vec!["2 Error: no"],
                vec!["3 (no output)"],
                vec!["4 The images follow."],
                vec!["Images returned by a:", image, image],
                vec!["Images returned by a:", image],
            ]
        );
    }
}
