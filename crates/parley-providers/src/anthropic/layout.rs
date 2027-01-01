//! The order of the blocks of a reply, which genai drops: it collects all
//! thinking, all text and all calls apart.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use parley_core::llm::{Block, ThinkingBlock};
use serde_json::Value;

/// The blocks so far; thinking has no signature yet. Raw frames tell where a block
/// starts, genai's events what is in it.
#[derive(Clone, Default)]
pub(crate) struct Layout(Arc<Mutex<Vec<Block>>>);

impl Layout {
    fn blocks(&self) -> MutexGuard<'_, Vec<Block>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the data of each raw frame.
    pub(crate) fn offer(&self, frame: &str) {
        // Parsed only if it may matter.
        if !frame.contains("content_block_start") {
            return;
        }
        let Ok(frame) = serde_json::from_str::<Value>(frame) else {
            return;
        };
        if frame["type"] == "content_block_start" {
            self.blocks()
                .push(match frame["content_block"]["type"].as_str() {
                    Some("thinking" | "redacted_thinking") => Block::Thinking(ThinkingBlock {
                        text: String::new(),
                        signature: String::new(),
                        redacted: false,
                    }),
                    Some("tool_use") => Block::ToolUse,
                    _ => Block::Text(String::new()),
                });
        }
    }

    /// Takes the text and the thinking of the block that started last.
    pub(crate) fn add(&self, delta: &str) {
        if let Some(Block::Text(text) | Block::Thinking(ThinkingBlock { text, .. })) =
            self.blocks().last_mut()
        {
            text.push_str(delta);
        }
    }

    /// Whether the model began to write, be it only thinking that is not shown.
    pub(crate) fn has_started(&self) -> bool {
        !self.blocks().is_empty()
    }

    /// The blocks of a complete reply, with its `signed` thinking. Only the last block
    /// may lack a signature, if the reply was cut off there. Empty if the order is the
    /// usual one (text, then calls) or the signed blocks do not fit.
    pub(crate) fn finish(&self, signed: Vec<ThinkingBlock>) -> Vec<Block> {
        let mut blocks = std::mem::take(&mut *self.blocks());
        let is_usual = blocks.is_sorted_by_key(|block| *block == Block::ToolUse);
        let count = signed.len();
        let mut signed = signed.into_iter();
        let mut thought = 0;
        let last = blocks.len().saturating_sub(1);
        let mut is_cut = false;
        for (index, block) in blocks.iter_mut().enumerate() {
            if let Block::Thinking(block) = block {
                thought += 1;
                match signed.next() {
                    Some(signed) => *block = signed,
                    None => is_cut = index == last,
                }
            }
        }
        if thought != count + usize::from(is_cut) {
            tracing::warn!(thought, signed = count, "thinking without a signature");
            return Vec::new();
        }
        if thought == 0 && is_usual {
            return Vec::new();
        }
        blocks.retain(|block| !matches!(block, Block::Text(text) if text.is_empty()));
        blocks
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
                layout.add(text);
            }
        }
        layout
    }

    fn block(text: &str, signature: &str) -> ThinkingBlock {
        ThinkingBlock {
            text: text.into(),
            signature: signature.into(),
            redacted: false,
        }
    }

    #[test]
    fn blocks_keep_their_order() {
        let layout = || {
            layout(&[
                ("thinking", &["a"]),
                ("text", &["ä", "b"]),
                ("redacted_thinking", &[]),
                ("tool_use", &[]),
                ("text", &[]),
                ("thinking", &["c", "d"]),
            ])
        };
        let thinking = |text, signature| Block::Thinking(block(text, signature));
        let blocks = |last| {
            [
                thinking("a", "1"),
                Block::Text("äb".into()),
                thinking("", "2"),
                Block::ToolUse,
                last,
            ]
        };
        let mut signed = vec![block("a", "1"), block("", "2"), block("cd", "3")];
        let complete = layout().finish(signed.clone());
        assert_eq!(complete, blocks(thinking("cd", "3")));
        signed.pop();
        let cut = layout().finish(signed.clone());
        assert_eq!(cut, blocks(thinking("cd", "")));
        signed.pop();
        assert_eq!(layout().finish(signed), []);
    }

    #[test]
    fn only_an_unusual_order_matters_without_thinking() {
        let usual = layout(&[("text", &["a"]), ("tool_use", &[]), ("tool_use", &[])]);
        assert_eq!(usual.finish(vec![]), []);
        let between = layout(&[("tool_use", &[]), ("text", &["a"]), ("tool_use", &[])]);
        let expected = [Block::ToolUse, Block::Text("a".into()), Block::ToolUse];
        assert_eq!(between.finish(vec![]), expected);
    }

    #[test]
    fn other_frames_are_ignored() {
        let layout = Layout::default();
        for frame in [
            "",
            r#"{"type":"ping"}"#,
            "content_block_start",
            "{\"content_block_start\":1}",
        ] {
            layout.offer(frame);
        }
        layout.add("a");
        assert!(!layout.has_started());
    }
}
