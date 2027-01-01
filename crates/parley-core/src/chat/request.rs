//! The request for the next reply.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::domain::{AttachmentId, Message, MessagePart, ResultContent, Role, SessionSettings};
use crate::llm::{Capabilities, ChatMessage, ChatRequest, Part, effective_params};
use crate::tools::{ToolSpec, valid_name};

/// Of a call or a result sent as text, in bytes.
const MAX_INPUT_TEXT: usize = 2 * 1024;
const MAX_RESULT_TEXT: usize = 4 * 1024;

/// The request for the next reply to `history`. `attachments` has what is sent for
/// each attachment, before the text of its message. Replies without text and tool
/// calls (failed, or stopped before anything arrived) are left out; a partial text
/// is what the user saw, so it is included. Thinking is passed on unchanged: the
/// protocol decides whether to send it. Of the parameters only those the model
/// supports are sent.
///
/// `tools` are sent if the model supports them. Each call in the history gets a
/// result: without one the provider would refuse the request. If no tools are sent,
/// calls and results become text, which every model accepts.
pub fn build_request(
    model: &str,
    session: &SessionSettings,
    capabilities: &Capabilities,
    tools: &[ToolSpec],
    history: &[Message],
    attachments: &BTreeMap<AttachmentId, Part>,
) -> ChatRequest {
    let tools = if capabilities.tools { tools } else { &[] };
    let builder = Builder {
        model,
        as_text: tools.is_empty(),
        attachments,
    };
    let mut messages = Vec::new();
    for (index, message) in history.iter().enumerate() {
        match message.role {
            Role::User => messages.push(builder.message(message)),
            Role::Assistant => {
                let has_calls = message.tool_calls().next().is_some();
                if !has_calls && message.text().trim().is_empty() {
                    continue;
                }
                messages.push(builder.message(message));
                if has_calls {
                    let results = history.get(index + 1).filter(|m| m.role == Role::Tool);
                    messages.extend(builder.results(message, results));
                }
            }
            // Sent with their calls.
            Role::Tool => {}
        }
    }
    ChatRequest {
        model: model.to_owned(),
        system: session.system_prompt.clone(),
        messages,
        params: effective_params(&session.params, capabilities),
        tools: tools.to_vec(),
    }
}

struct Builder<'a> {
    model: &'a str,
    /// Tool calls and results.
    as_text: bool,
    attachments: &'a BTreeMap<AttachmentId, Part>,
}

impl Builder<'_> {
    fn message(&self, message: &Message) -> ChatMessage {
        let attachments = message.attachments.iter();
        let attachments = attachments.filter_map(|id| self.attachments.get(id).cloned());
        let parts = message.parts.iter().filter_map(|p| self.part(p, message));
        ChatMessage {
            role: message.role,
            parts: attachments.chain(parts).collect(),
        }
    }

    fn part(&self, part: &MessagePart, message: &Message) -> Option<Part> {
        Some(match part {
            MessagePart::Text { text } => Part::Text(text.clone()),
            MessagePart::Thinking { text, signature } => Part::Thinking {
                text: text.clone(),
                signature: signature.clone(),
                redacted: false,
                model: message.model.clone(),
            },
            MessagePart::ToolUse {
                name,
                input,
                invalid_input,
                ..
            } if self.as_text => {
                let input = invalid_input.clone().unwrap_or_else(|| input.to_string());
                let input = shortened(&input, MAX_INPUT_TEXT);
                Part::Text(format!("[Called tool {name} with {input}]"))
            }
            MessagePart::ToolUse {
                id,
                name,
                input,
                invalid_input,
                signatures,
            } => {
                let is_same = message.model.as_deref() == Some(self.model);
                Part::ToolUse {
                    id: id.clone(),
                    name: valid_name(name).into_owned(),
                    input: match invalid_input {
                        Some(_) => Value::Object(serde_json::Map::default()),
                        None => input.clone(),
                    },
                    signatures: if is_same { signatures.clone() } else { vec![] },
                }
            }
            MessagePart::ToolResult { .. } => return None,
        })
    }

    /// The results of the calls in `message`, in their order.
    fn results(&self, message: &Message, results: Option<&Message>) -> Vec<ChatMessage> {
        let results = message.tool_calls().map(|call| {
            let (content, is_error) = match results.and_then(|m| m.tool_result(call.id)) {
                Some(result) => (self.content(result.content), result.is_error),
                None => (vec![Part::Text("Tool call was not run.".into())], true),
            };
            (call.id, call.name, content, is_error)
        });
        if self.as_text {
            let mut messages = Vec::new();
            let mut parts = Vec::new();
            for (_, name, content, _) in results {
                let result = as_text(name, content);
                let has_files = result.len() > 1;
                parts.extend(result);
                // Ollama gets the texts of a message apart from its images.
                if has_files {
                    messages.push(std::mem::take(&mut parts));
                }
            }
            messages.extend((!parts.is_empty()).then_some(parts));
            let role = Role::User;
            let messages = messages.into_iter();
            return messages.map(|parts| ChatMessage { role, parts }).collect();
        }
        let parts = results.map(|(id, name, content, is_error)| Part::ToolResult {
            tool_use_id: id.to_owned(),
            name: valid_name(name).into_owned(),
            content,
            is_error,
        });
        vec![ChatMessage {
            role: Role::Tool,
            parts: parts.collect(),
        }]
    }

    fn content(&self, content: &[ResultContent]) -> Vec<Part> {
        let parts = content.iter().filter_map(|content| match content {
            ResultContent::Text { text } => Some(Part::Text(text.clone())),
            ResultContent::Attachment { id } => self.attachments.get(id).cloned(),
        });
        parts.collect()
    }
}

/// The texts of a result together, then its images.
fn as_text(name: &str, content: Vec<Part>) -> Vec<Part> {
    let mut texts = Vec::new();
    let mut others = Vec::new();
    for part in content {
        match part {
            Part::Text(text) => texts.push(text),
            part => others.push(part),
        }
    }
    let text = texts.join("\n");
    let text = shortened(&text, MAX_RESULT_TEXT);
    let mut parts = vec![Part::Text(format!("[Result of {name}: {text}]"))];
    parts.extend(others);
    parts
}

fn shortened(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    format!("{}…", &text[..text.floor_char_boundary(max)])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::chat::tests::{message, text};
    use crate::domain::{MessageStatus, ToolOutcome};

    fn spec() -> ToolSpec {
        ToolSpec {
            name: "find".into(),
            description: "Finds".into(),
            input_schema: json!({"type": "object"}),
        }
    }

    fn call(id: &str, invalid: Option<&str>) -> MessagePart {
        MessagePart::ToolUse {
            id: id.into(),
            name: "find".into(),
            input: json!({"q": id}),
            invalid_input: invalid.map(str::to_owned),
            signatures: vec![format!("sig-{id}")],
        }
    }

    fn result(id: &str, content: Vec<ResultContent>) -> MessagePart {
        MessagePart::ToolResult {
            tool_use_id: id.into(),
            content,
            is_error: false,
            outcome: ToolOutcome::Ok,
        }
    }

    fn found(text: &str) -> Vec<ResultContent> {
        vec![ResultContent::Text { text: text.into() }]
    }

    fn user() -> Message {
        message(Role::User, MessageStatus::Complete, vec![text("hi")])
    }

    fn reply(status: MessageStatus, parts: Vec<MessagePart>) -> Message {
        message(Role::Assistant, status, parts)
    }

    fn results(parts: Vec<MessagePart>) -> Message {
        message(Role::Tool, MessageStatus::Complete, parts)
    }

    fn request(model: &str, can: bool, offered: &[ToolSpec], history: &[Message]) -> ChatRequest {
        let capabilities = Capabilities {
            tools: can,
            ..Capabilities::default()
        };
        let settings = SessionSettings::default();
        build_request(
            model,
            &settings,
            &capabilities,
            offered,
            history,
            &BTreeMap::new(),
        )
    }

    fn sent_call(id: &str, signatures: &[&str]) -> Part {
        Part::ToolUse {
            id: id.into(),
            name: "find".into(),
            input: json!({"q": id}),
            signatures: signatures.iter().map(|s| (*s).into()).collect(),
        }
    }

    fn sent_result(id: &str, text: &str, is_error: bool) -> Part {
        Part::ToolResult {
            tool_use_id: id.into(),
            name: "find".into(),
            content: vec![Part::Text(text.into())],
            is_error,
        }
    }

    const NOT_RUN: &str = "Tool call was not run.";

    #[test]
    fn tools_are_sent_if_the_model_supports_them() {
        for (can, offered, expected) in [
            (true, vec![spec()], vec![spec()]),
            (true, vec![], vec![]),
            (false, vec![spec()], vec![]),
        ] {
            assert_eq!(request("m", can, &offered, &[user()]).tools, expected);
        }
    }

    #[test]
    fn every_call_has_its_result() {
        let calls = || {
            reply(
                MessageStatus::Complete,
                vec![call("1", None), call("2", None)],
            )
        };
        let both = [sent_result("1", "a", false), sent_result("2", "b", false)];
        let missing = [
            sent_result("1", NOT_RUN, true),
            sent_result("2", NOT_RUN, true),
        ];
        let partly = [
            sent_result("1", "a", false),
            sent_result("2", NOT_RUN, true),
        ];
        let one = || result("1", found("a"));
        for (case, history, expected) in [
            (
                "in the order of the calls",
                vec![calls(), results(vec![result("2", found("b")), one()])],
                both,
            ),
            ("killed", vec![calls()], missing.clone()),
            (
                "killed between",
                vec![calls(), results(vec![one()])],
                partly,
            ),
            (
                "the ids of another step",
                vec![calls(), user(), results(vec![one()])],
                missing,
            ),
        ] {
            let request = request("m", true, &[spec()], &history);
            let role = Role::Tool;
            let parts = expected.to_vec();
            assert_eq!(request.messages[1], ChatMessage { role, parts }, "{case}");
        }
    }

    #[test]
    fn a_stopped_step_keeps_its_calls() {
        let history = [
            user(),
            reply(MessageStatus::Stopped, vec![call("1", None)]),
            user(),
        ];
        let request = request("m", true, &[spec()], &history);
        let roles: Vec<_> = request.messages.iter().map(|m| m.role).collect();
        assert_eq!(roles, [Role::User, Role::Assistant, Role::Tool, Role::User]);
    }

    #[test]
    fn signatures_go_to_the_same_model() {
        let history = [reply(MessageStatus::Complete, vec![call("1", None)])];
        for (model, signatures) in [("m", &["sig-1"][..]), ("other", &[])] {
            let request = request(model, true, &[spec()], &history);
            assert_eq!(request.messages[0].parts, [sent_call("1", signatures)]);
        }
    }

    #[test]
    fn made_up_names_are_sent_valid() {
        let long = "a".repeat(65);
        for (name, expected) in [
            ("get weather", "get_weather"),
            ("functions.fínd", "functions_f_nd"),
            ("", "unknown"),
            (&long, &long[..64]),
        ] {
            let mut made_up = call("1", None);
            let MessagePart::ToolUse { name: called, .. } = &mut made_up else {
                unreachable!();
            };
            name.clone_into(called);
            let history = [reply(MessageStatus::Complete, vec![made_up])];
            let request = request("m", true, &[spec()], &history);
            let names = request.messages.iter().map(|m| match &m.parts[..] {
                [Part::ToolUse { name, .. } | Part::ToolResult { name, .. }] => name.as_str(),
                other => panic!("{other:?}"),
            });
            assert_eq!(names.collect::<Vec<_>>(), [expected, expected]);
        }
    }

    #[test]
    fn invalid_arguments_are_sent_empty() {
        let history = [reply(
            MessageStatus::Complete,
            vec![call("1", Some("{\"q"))],
        )];
        let request = request("m", true, &[spec()], &history);
        assert!(matches!(
            &request.messages[0].parts[..],
            [Part::ToolUse { input, .. }] if *input == json!({})
        ));
    }

    #[test]
    fn without_tools_calls_become_text() {
        let long = "ä".repeat(3000);
        let history = [
            user(),
            reply(
                MessageStatus::Complete,
                vec![text("Let me see"), call("1", None), call("2", Some("{"))],
            ),
            results(vec![result("1", found(&long))]),
            reply(MessageStatus::Complete, vec![text("Done")]),
        ];
        for (can, offered) in [(false, vec![spec()]), (true, vec![])] {
            let request = request("m", can, &offered, &history);
            let expected = [
                ChatMessage::text(Role::User, "hi"),
                ChatMessage {
                    role: Role::Assistant,
                    parts: [
                        "Let me see",
                        r#"[Called tool find with {"q":"1"}]"#,
                        "[Called tool find with {]",
                    ]
                    .map(|text| Part::Text(text.into()))
                    .to_vec(),
                },
                ChatMessage {
                    role: Role::User,
                    parts: [
                        format!("[Result of find: {}…]", "ä".repeat(2048)),
                        format!("[Result of find: {NOT_RUN}]"),
                    ]
                    .map(Part::Text)
                    .to_vec(),
                },
                ChatMessage::text(Role::Assistant, "Done"),
            ];
            assert_eq!(request.messages, expected);
        }
    }

    #[test]
    fn images_sent_with_text_end_their_message() {
        let id = AttachmentId::generate();
        let image = result("1", vec![ResultContent::Attachment { id }]);
        let parts = vec![image, result("2", found("b"))];
        let history = [
            reply(
                MessageStatus::Complete,
                vec![call("1", None), call("2", None)],
            ),
            results(parts),
        ];
        let sent = Part::Thinking {
            text: "stands for an image".into(),
            signature: None,
            redacted: false,
            model: None,
        };
        let request = build_request(
            "m",
            &SessionSettings::default(),
            &Capabilities::default(),
            &[],
            &history,
            &[(id, sent.clone())].into(),
        );
        let first = [Part::Text("[Result of find: ]".into()), sent];
        assert_eq!(request.messages[1].parts, first);
        let second = [Part::Text("[Result of find: b]".into())];
        assert_eq!(request.messages[2].parts, second);
    }

    #[test]
    fn images_of_results() {
        let (known, unknown) = (AttachmentId::generate(), AttachmentId::generate());
        let content = vec![
            ResultContent::Text { text: "a".into() },
            ResultContent::Attachment { id: known },
            ResultContent::Attachment { id: unknown },
        ];
        let mut answer = results(vec![result("1", content)]);
        answer.attachments = vec![known, unknown];
        let history = [
            reply(MessageStatus::Complete, vec![call("1", None)]),
            answer,
        ];
        let image = Part::Text("image".into());
        let request = build_request(
            "m",
            &SessionSettings::default(),
            &Capabilities::default(),
            &[spec()],
            &history,
            &[(known, image.clone())].into(),
        );
        let [Part::ToolResult { content, .. }] = &request.messages[1].parts[..] else {
            panic!("{request:?}");
        };
        assert_eq!(content[..], [Part::Text("a".into()), image]);
    }
}
