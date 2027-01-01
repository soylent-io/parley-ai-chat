//! Thinking blocks, which go back unchanged to the model that wrote them.

use genai::chat::{ChatMessage, ContentPart, MessageContent};
use parley_core::llm::{ProviderError, ThinkingBlock};
use serde_json::Value;

/// The thinking blocks of a complete reply, from what genai collected. Empty if
/// some of the `streamed` bytes of thinking are not in them: a block without a
/// signature cannot be sent back, and the others not without it.
pub(crate) fn blocks(content: MessageContent, streamed: usize) -> Vec<ThinkingBlock> {
    let mut blocks: Vec<ThinkingBlock> = Vec::new();
    for part in content {
        match part {
            ContentPart::ThoughtSignature(signature) => blocks.push(ThinkingBlock {
                text: String::new(),
                signature,
                redacted: false,
            }),
            // Follows its signature.
            ContentPart::ReasoningContent(text) => {
                if let Some(block) = blocks.last_mut() {
                    block.text = text;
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
    let signed: usize = blocks.iter().map(|block| block.text.len()).sum();
    if signed != streamed {
        tracing::warn!(signed, streamed, "thinking without a signature");
        return Vec::new();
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

/// Takes all thinking out of a request whose thinking blocks were rejected;
/// `false` if sending it again would not help. Anthropic ties the blocks to
/// everything before them. The docs say to recognize this by the message; a
/// signature that is invalid for another reason is handled alike.
pub(crate) fn remove_rejected(failure: &ProviderError, messages: &mut [ChatMessage]) -> bool {
    let message = failure.provider_message.as_deref().unwrap_or_default();
    failure.status == Some(400)
        && (message.contains("bound to a different conversation")
            || message.contains("Invalid `signature` in `thinking` block"))
        && remove(messages)
}

/// `false` if there was none.
fn remove(messages: &mut [ChatMessage]) -> bool {
    let is_thinking = |part: &ContentPart| match part {
        ContentPart::ThoughtSignature(_) | ContentPart::ReasoningContent(_) => true,
        ContentPart::Custom(part) => is_redacted(&part.data),
        _ => false,
    };
    let mut removed = false;
    for message in messages {
        if message.content.parts().iter().any(is_thinking) {
            let parts = std::mem::take(&mut message.content).into_iter();
            message.content = parts.filter(|part| !is_thinking(part)).collect();
            removed = true;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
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
        assert_eq!(blocks(MessageContent::from_parts(parts), 3), all);
    }

    #[test]
    fn unsigned_thinking_is_not_sent_back() {
        let parts = parts(block("one", "s1"));
        assert_eq!(blocks(MessageContent::from_parts(parts), 6), []);
        assert_eq!(blocks(MessageContent::default(), 3), []);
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

    #[test]
    fn thinking_is_removed() {
        let mut content = parts(block("one", "s1"));
        content.extend(parts(redacted()));
        content.push(ContentPart::Text("Hi".into()));
        let mut messages = [
            ChatMessage::user("a"),
            ChatMessage::assistant(MessageContent::from_parts(content)),
        ];
        assert!(remove(&mut messages));
        assert_eq!(messages[1].content.parts().len(), 1);
        assert_eq!(messages[1].content.first_text(), Some("Hi"));
        assert!(!remove(&mut messages));
    }
}
