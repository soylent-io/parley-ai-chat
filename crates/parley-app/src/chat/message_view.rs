//! A message with what is needed to draw it.

use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Duration;

use iced::widget::markdown;
use parley_core::domain::{Message, MessageStatus, Role};

use super::{CardPart, HighlightCache};

pub struct MessageView {
    pub message: Message,
    /// The parsed Markdown of a reply; the user's text is shown as typed.
    pub content: markdown::Content,
    /// How much of the text `content` has.
    parsed: usize,
    /// Filled while drawing, so only for what is drawn.
    pub highlights: RefCell<HighlightCache>,
    pub thinking_open: bool,
    /// Known for replies of this run.
    pub thought_for: Option<Duration>,
    /// What of the cards is open, by the id of the call.
    open_cards: HashSet<(String, CardPart)>,
}

impl MessageView {
    pub fn new(message: Message) -> Self {
        let mut view = Self {
            message,
            content: markdown::Content::new(),
            parsed: 0,
            highlights: RefCell::default(),
            thinking_open: false,
            thought_for: None,
            open_cards: HashSet::new(),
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
        if self.is_streaming()
            && let Some(new) = text.get(self.parsed..)
        {
            self.content.push_str(new);
        } else {
            // iced loses some text when it arrives in pieces, for example a link
            // reference at the start.
            self.content = markdown::Content::parse(&text);
        }
        self.parsed = text.len();
    }

    pub fn toggle_card(&mut self, call: String, part: CardPart) {
        let card = (call, part);
        if !self.open_cards.remove(&card) {
            self.open_cards.insert(card);
        }
    }

    pub fn is_card_open(&self, call: &str, part: CardPart) -> bool {
        // There are only a few.
        self.open_cards
            .iter()
            .any(|(id, p)| id == call && *p == part)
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
