//! The order of the blocks of a reply, which genai drops: it collects all
//! thinking, all text and all calls apart.

use std::sync::{Arc, Mutex, PoisonError};

use parley_core::llm::{Block, ThinkingBlock};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Slot {
    Thinking,
    /// Its bytes so far.
    Text(usize),
    ToolUse,
}

/// Filled from the raw frames of the stream.
#[derive(Clone, Default)]
pub(crate) struct Layout(Arc<Mutex<Vec<Slot>>>);

impl Layout {
    pub(crate) fn offer(&self, frame: &str) {
        // Parsed only if it may matter.
        if !frame.contains("content_block_start") && !frame.contains("text_delta") {
            return;
        }
        let Ok(frame) = serde_json::from_str::<Value>(frame) else {
            return;
        };
        let mut slots = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if frame["type"] == "content_block_start" {
            slots.push(match frame["content_block"]["type"].as_str() {
                Some("thinking" | "redacted_thinking") => Slot::Thinking,
                Some("tool_use") => Slot::ToolUse,
                _ => Slot::Text(0),
            });
        } else if let Some(Slot::Text(len)) = slots.last_mut() {
            *len += frame["delta"]["text"].as_str().map_or(0, str::len);
        }
    }

    /// Whether the model began to write, be it only thinking that is not shown.
    pub(crate) fn has_started(&self) -> bool {
        let slots = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        !slots.is_empty()
    }

    /// The blocks of a complete reply with its signed `thinking`. Empty if the order
    /// is the usual one (text, then calls), or if there was more thinking: a block
    /// without a signature cannot be sent back, and the others not without it.
    pub(crate) fn blocks(&self, thinking: Vec<ThinkingBlock>) -> Vec<Block> {
        let slots = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let thought = slots.iter().filter(|slot| **slot == Slot::Thinking).count();
        if thought != thinking.len() {
            tracing::warn!(
                thought,
                signed = thinking.len(),
                "thinking without a signature"
            );
            return Vec::new();
        }
        let first_call = slots.iter().position(|slot| *slot == Slot::ToolUse);
        let after_call = &slots[first_call.unwrap_or(slots.len())..];
        let is_usual = after_call.iter().all(|slot| *slot == Slot::ToolUse);
        if thinking.is_empty() && is_usual {
            return Vec::new();
        }
        let mut thinking = thinking.into_iter();
        let blocks = slots.iter().filter_map(|slot| match slot {
            Slot::Thinking => thinking.next().map(Block::Thinking),
            Slot::Text(0) => None,
            Slot::Text(len) => Some(Block::Text(*len)),
            Slot::ToolUse => Some(Block::ToolUse),
        });
        blocks.collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn layout(blocks: &[(&str, &[&str])]) -> Layout {
        let layout = Layout::default();
        for (kind, texts) in blocks {
            let start = json!({"type": "content_block_start", "content_block": {"type": kind}});
            layout.offer(&start.to_string());
            for text in *texts {
                let delta = json!({"type": "text_delta", "text": text});
                let delta = json!({"type": "content_block_delta", "delta": delta});
                layout.offer(&delta.to_string());
            }
        }
        layout
    }

    fn block(signature: &str) -> ThinkingBlock {
        ThinkingBlock {
            text: String::new(),
            signature: signature.into(),
            redacted: false,
        }
    }

    #[test]
    fn blocks_keep_their_order() {
        let layout = layout(&[
            ("thinking", &[]),
            ("text", &["ä", "b"]),
            ("redacted_thinking", &[]),
            ("tool_use", &[]),
            ("text", &[]),
            ("thinking", &[]),
            ("tool_use", &[]),
        ]);
        let thinking = |signature| Block::Thinking(block(signature));
        assert_eq!(
            layout.blocks(vec![block("1"), block("2"), block("3")]),
            [
                thinking("1"),
                Block::Text(3),
                thinking("2"),
                Block::ToolUse,
                thinking("3"),
                Block::ToolUse,
            ]
        );
        assert_eq!(layout.blocks(vec![block("1"), block("2")]), []);
    }

    #[test]
    fn only_an_unusual_order_matters_without_thinking() {
        let usual = layout(&[("text", &["a"]), ("tool_use", &[]), ("tool_use", &[])]);
        assert_eq!(usual.blocks(vec![]), []);
        let between = layout(&[("tool_use", &[]), ("text", &["a"]), ("tool_use", &[])]);
        let expected = [Block::ToolUse, Block::Text(1), Block::ToolUse];
        assert_eq!(between.blocks(vec![]), expected);
    }

    #[test]
    fn other_frames_are_ignored() {
        let layout = Layout::default();
        for frame in ["", r#"{"type":"ping"}"#, "text_delta", "{\"text_delta\":1}"] {
            layout.offer(frame);
        }
        assert!(!layout.has_started());
        assert_eq!(layout.blocks(vec![]), []);
    }
}
