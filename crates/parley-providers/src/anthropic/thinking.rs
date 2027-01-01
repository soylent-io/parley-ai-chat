//! Thinking blocks, which go back unchanged to the model that wrote them.

use genai::chat::{ChatMessage, ChatRole, ContentPart, MessageContent};
use parley_core::llm::{ProviderError, ThinkingBlock};
use serde_json::Value;

/// The signed thinking blocks of a complete reply, from what genai collected.
pub(crate) fn blocks(content: &MessageContent) -> Vec<ThinkingBlock> {
    let mut blocks: Vec<ThinkingBlock> = Vec::new();
    for part in content.parts() {
        match part {
            ContentPart::ThoughtSignature(signature) => blocks.push(ThinkingBlock {
                text: String::new(),
                signature: signature.clone(),
                redacted: false,
            }),
            // Follows its signature.
            ContentPart::ReasoningContent(text) => {
                if let Some(block) = blocks.last_mut() {
                    block.text.clone_from(text);
                }
            }
            ContentPart::Custom(part) if is_redacted(&part.data) => {
                blocks.push(ThinkingBlock {
                    text: String::new(),
                    signature: part.data.to_string(),
                    redacted: true,
                });
            }
            _ => {}
        }
    }
    blocks
}

/// A stored block as genai's parts; none if it cannot be sent.
pub(crate) fn parts(block: ThinkingBlock) -> Vec<ContentPart> {
    if !block.redacted {
        return vec![
            ContentPart::ThoughtSignature(block.signature),
            ContentPart::ReasoningContent(block.text),
        ];
    }
    let data = serde_json::from_str(&block.signature).ok();
    let data = data.filter(is_redacted);
    data.map(|data| ContentPart::from_custom(data, None))
        .into_iter()
        .collect()
}

fn is_redacted(block: &Value) -> bool {
    block["type"] == "redacted_thinking"
}

fn is_thinking(part: &ContentPart) -> bool {
    match part {
        ContentPart::ThoughtSignature(_) | ContentPart::ReasoningContent(_) => true,
        ContentPart::Custom(part) => is_redacted(&part.data),
        _ => false,
    }
}

/// genai sends the thinking of a message before its other parts, but Anthropic
/// wants it where it was. So another message begins where thinking follows
/// something else; Anthropic combines messages of the same role.
pub(crate) fn split(parts: Vec<ContentPart>) -> Vec<Vec<ContentPart>> {
    let mut messages: Vec<Vec<ContentPart>> = Vec::new();
    for part in parts {
        let last = messages.last_mut();
        let fits = |last: &&mut Vec<_>| !is_thinking(&part) || last.last().is_some_and(is_thinking);
        match last.filter(fits) {
            Some(message) => message.push(part),
            None => messages.push(vec![part]),
        }
    }
    messages
}

pub(crate) fn has_thinking(messages: &[ChatMessage]) -> bool {
    let mut parts = messages.iter().flat_map(|message| message.content.parts());
    parts.any(is_thinking)
}

/// What the API says about thinking blocks it does not take back. Only the text
/// tells these errors from others. The third is not in the docs.
const REJECTED: [&str; 4] = [
    "bound to a different conversation",
    "Invalid `signature` in `thinking` block",
    "Invalid `data` in `redacted_thinking` block",
    "blocks in the latest assistant message cannot be modified",
];

/// Takes thinking out of a request whose thinking blocks were rejected; `false` if
/// sending it again would not help. Anthropic ties the blocks to everything before
/// them. Those of the running turn, which its tool results need, go only if there
/// are no others.
pub(crate) fn remove_rejected(failure: &ProviderError, messages: &mut Vec<ChatMessage>) -> bool {
    let message = failure.provider_message.as_deref().unwrap_or_default();
    if failure.status != Some(400) || !REJECTED.iter().any(|text| message.contains(text)) {
        return false;
    }
    let start = turn_start(messages);
    let (earlier, running) = messages.split_at_mut(start);
    let removed = remove(earlier) || remove(running);
    // The API refuses messages without content.
    messages.retain(|message| !message.content.is_empty());
    removed
}

/// Where the running turn begins: after the last message of the user that does not
/// belong to tool results.
fn turn_start(messages: &[ChatMessage]) -> usize {
    let (mut start, mut after_results) = (0, false);
    for (index, message) in messages.iter().enumerate() {
        match message.role {
            ChatRole::Tool => after_results = true,
            ChatRole::User if after_results => {}
            ChatRole::User => start = index + 1,
            _ => after_results = false,
        }
    }
    start
}

/// `false` if there was none.
fn remove(messages: &mut [ChatMessage]) -> bool {
    let has_any = has_thinking(messages);
    for message in messages {
        if message.content.parts().iter().any(is_thinking) {
            let parts = std::mem::take(&mut message.content).into_iter();
            message.content = parts.filter(|part| !is_thinking(part)).collect();
        }
    }
    has_any
}

#[cfg(test)]
mod tests {
    use genai::chat::ToolResponse;
    use parley_core::llm::ErrorKind;
    use serde_json::json;

    use super::*;

    fn block(text: &str, signature: &str) -> ThinkingBlock {
        ThinkingBlock {
            text: text.into(),
            signature: signature.into(),
            redacted: false,
        }
    }

    fn redacted() -> ThinkingBlock {
        let data = json!({"type": "redacted_thinking", "data": "abc"});
        ThinkingBlock {
            redacted: true,
            ..block("", &data.to_string())
        }
    }

    #[test]
    fn stored_blocks_become_the_same_blocks_again() {
        let all = vec![block("one", "s1"), redacted(), block("", "s2")];
        let parts: Vec<_> = all.iter().cloned().flat_map(parts).collect();
        assert_eq!(parts.len(), 5);
        assert_eq!(blocks(&MessageContent::from_parts(parts)), all);
    }

    #[test]
    fn unreadable_redacted_block_is_left_out() {
        for stored in ["", "{}", "abc"] {
            let stored = ThinkingBlock {
                redacted: true,
                ..block("", stored)
            };
            assert!(parts(stored).is_empty());
        }
    }

    fn text(text: &str) -> ContentPart {
        ContentPart::Text(text.into())
    }

    fn rejected(text: &str) -> ProviderError {
        let mut error = ProviderError::from(ErrorKind::InvalidRequest);
        error.status = Some(400);
        error.provider_message = Some(text.into());
        error
    }

    #[test]
    fn a_message_is_split_where_thinking_follows() {
        let all = [
            parts(block("one", "s1")),
            parts(redacted()),
            vec![text("a")],
            parts(block("two", "s2")),
            vec![text("b"), text("c")],
        ];
        let lengths: Vec<_> = split(all.concat()).iter().map(Vec::len).collect();
        assert_eq!(lengths, [4, 4]);
        assert!(split(vec![]).is_empty());
    }

    #[test]
    fn thinking_of_the_running_turn_goes_last() {
        let step = || {
            let mut content = parts(block("one", "s1"));
            content.push(text("Hi"));
            ChatMessage::assistant(MessageContent::from_parts(content))
        };
        let result = || ChatMessage::from(ToolResponse::new("1", "r"));
        let only_thinking = ChatMessage::assistant(MessageContent::from_parts(parts(redacted())));
        let mut messages = vec![
            ChatMessage::user("a"),
            step(),
            only_thinking,
            ChatMessage::user("b"),
            step(),
            result(),
            // Images of the result.
            ChatMessage::user("c"),
            step(),
            result(),
        ];
        let lengths = |messages: &[ChatMessage]| -> Vec<_> {
            messages.iter().map(|m| m.content.parts().len()).collect()
        };
        assert!(!remove_rejected(&rejected("other"), &mut messages));
        assert!(remove_rejected(&rejected(REJECTED[0]), &mut messages));
        assert_eq!(lengths(&messages), [1, 1, 1, 3, 1, 1, 3, 1]);
        assert!(remove_rejected(&rejected(REJECTED[3]), &mut messages));
        assert_eq!(lengths(&messages), [1; 8]);
        assert!(!remove_rejected(&rejected(REJECTED[0]), &mut messages));
    }
}
