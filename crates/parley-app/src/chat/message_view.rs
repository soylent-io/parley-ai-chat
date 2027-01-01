//! A message with what is needed to draw it.

use std::cell::RefCell;
use std::time::Duration;

use iced::widget::markdown;
use parley_core::domain::{Message, MessageStatus, Role};
use parley_core::math::{self, Converted};

use super::HighlightCache;
use super::math::Formula;

pub struct MessageView {
    pub message: Message,
    /// The parsed Markdown of a reply; the user's text is shown as typed.
    pub content: markdown::Content,
    /// While it streams: the Markdown `content` has.
    parsed: String,
    /// The displayed ones. In `content` they are images.
    pub formulas: Vec<Formula>,
    /// The source so far of one at the end.
    pub open_formula: Option<String>,
    /// Filled while drawing, so only for what is drawn.
    pub highlights: RefCell<HighlightCache>,
    pub thinking_open: bool,
    /// Known for replies of this run.
    pub thought_for: Option<Duration>,
}

impl MessageView {
    pub fn new(message: Message) -> Self {
        let mut view = Self {
            message,
            content: markdown::Content::new(),
            parsed: String::new(),
            formulas: Vec::new(),
            open_formula: None,
            highlights: RefCell::default(),
            thinking_open: false,
            thought_for: None,
        };
        view.parse();
        view
    }

    /// Takes over a newer state of the reply, whose text only grew.
    pub fn update(&mut self, message: &Message, thought_for: Option<Duration>) {
        self.message.clone_from(message);
        self.thought_for = thought_for;
        self.parse();
    }

    fn parse(&mut self) {
        if self.message.role != Role::Assistant {
            return;
        }
        let text = self.message.text();
        let is_streaming = self.is_streaming();
        let Converted {
            markdown,
            formulas,
            pending,
        } = math::to_markdown(&text, !is_streaming);
        if is_streaming && let Some(new) = markdown.strip_prefix(&self.parsed) {
            self.content.push_str(new);
            self.parsed.push_str(new);
        } else {
            // iced loses some text when it arrives in pieces, for example a link
            // reference at the start.
            self.content = markdown::Content::parse(&markdown);
            self.parsed = if is_streaming {
                markdown.into_owned()
            } else {
                String::new()
            };
        }
        let mut old = std::mem::take(&mut self.formulas).into_iter();
        let formulas = formulas.into_iter().map(|formula| {
            let same = old.next().filter(|old| old.is(&formula));
            same.unwrap_or_else(|| Formula::new(formula))
        });
        self.formulas = formulas.collect();
        self.open_formula = pending;
    }

    pub fn is_streaming(&self) -> bool {
        self.message.status == MessageStatus::Streaming
    }

    pub fn has_failed(&self) -> bool {
        matches!(self.message.status, MessageStatus::Failed { .. })
    }
}

#[cfg(test)]
mod tests {
    use parley_core::domain::{MessageId, MessagePart, SessionId, Usage};

    use super::*;

    fn reply(text: &str, status: MessageStatus) -> Message {
        Message {
            id: MessageId::generate(),
            session_id: SessionId::generate(),
            role: Role::Assistant,
            parts: vec![MessagePart::Text { text: text.into() }],
            attachments: vec![],
            created_at: 0,
            status,
            usage: Usage::default(),
            model: None,
        }
    }

    /// Whatever the pieces were, the finished reply is parsed as a whole.
    #[test]
    fn pieces_give_the_same_result() {
        let text = "[a]: https://example.com\n\n# Über [a]\n\n- one\n- two\n\n\
                    ```rust\nfn main() {}\n```\n\n| x | y |\n|---|---|\n| 1 | 2 |";
        let whole = MessageView::new(reply(text, MessageStatus::Complete));
        let mut view = MessageView::new(reply("", MessageStatus::Streaming));
        for (end, _) in text.char_indices().skip(1) {
            view.update(&reply(&text[..end], MessageStatus::Streaming), None);
        }
        view.update(&reply(text, MessageStatus::Complete), None);
        let items = |view: &MessageView| {
            let items = view.content.items().iter();
            items.map(|item| format!("{item:?}")).collect::<Vec<_>>()
        };
        assert_eq!(items(&view), items(&whole));
        assert_eq!(whole.content.items().len(), 4);
    }
}
