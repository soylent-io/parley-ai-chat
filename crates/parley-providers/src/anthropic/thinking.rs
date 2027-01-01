//! Thinking blocks, which go back unchanged to the model that wrote them.

use genai::chat::{ChatMessage, ContentPart, CustomPart, MessageContent};
use parley_core::llm::ThinkingBlock;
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
            ContentPart::Custom(part) if part.data["type"] == "redacted_thinking" => {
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
pub(crate) fn parts(text: String, signature: String, redacted: bool) -> Vec<ContentPart> {
    if !redacted {
        return vec![
            ContentPart::ThoughtSignature(signature),
            ContentPart::ReasoningContent(text),
        ];
    }
    let block = serde_json::from_str::<Value>(&signature);
    let block = block.ok().filter(|b| b["type"] == "redacted_thinking");
    let part = block.map(|data| {
        ContentPart::Custom(CustomPart {
            model_iden: None,
            data,
        })
    });
    part.into_iter().collect()
}

/// Takes all thinking out of a request; `false` if there was none.
pub(crate) fn remove(messages: &mut [ChatMessage]) -> bool {
    let is_thinking = |part: &ContentPart| match part {
        ContentPart::ThoughtSignature(_) | ContentPart::ReasoningContent(_) => true,
        ContentPart::Custom(part) => part.data["type"] == "redacted_thinking",
        _ => false,
    };
    let mut removed = false;
    for message in messages {
        if message.content.parts().iter().any(is_thinking) {
            let parts = std::mem::take(&mut message.content).into_parts();
            let kept = parts.into_iter().filter(|part| !is_thinking(part));
            message.content = MessageContent::from_parts(kept.collect::<Vec<_>>());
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

    fn redacted() -> Value {
        json!({"type": "redacted_thinking", "data": "abc"})
    }

    #[test]
    fn stored_blocks_become_the_same_blocks_again() {
        let all = vec![
            block("one", "s1"),
            ThinkingBlock {
                text: String::new(),
                signature: redacted().to_string(),
                redacted: true,
            },
            block("", "s2"),
        ];
        let parts: Vec<_> = all
            .iter()
            .cloned()
            .flat_map(|b| parts(b.text, b.signature, b.redacted))
            .collect();
        assert_eq!(parts.len(), 5);
        assert_eq!(blocks(MessageContent::from_parts(parts), 3), all);
    }

    #[test]
    fn unsigned_thinking_is_not_sent_back() {
        let parts = parts("one".into(), "s1".into(), false);
        assert_eq!(blocks(MessageContent::from_parts(parts), 6), []);
        assert_eq!(blocks(MessageContent::default(), 3), []);
    }

    #[test]
    fn unreadable_redacted_block_is_left_out() {
        for stored in ["", "{}", "abc"] {
            assert!(parts(String::new(), stored.into(), true).is_empty());
        }
    }

    #[test]
    fn thinking_is_removed() {
        let mut content = parts("one".into(), "s1".into(), false);
        content.extend(parts(String::new(), redacted().to_string(), true));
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
