//! What the pane shows, and what clicks and keys do.

use iced::keyboard::{self, Modifiers, key::Named};
use iced::{Size, Theme};
use iced_test::simulator::Simulator;
use parley_core::settings::ThemePreference;

use super::*;
use crate::geometry::DEFAULT_SIZE;
use crate::ui::style::STYLE;

const CODE: &str = "fn main() {\n    println!(\"hi\");\n\n}";

impl Fixture {
    pub fn ui(&self) -> Simulator<'_, Message> {
        Simulator::with_size(
            iced::Settings::default(),
            DEFAULT_SIZE,
            self.app.view(self.window),
        )
    }

    pub fn finds(&self, text: &str) -> bool {
        self.ui().find(text).is_ok()
    }

    /// The messages of a click.
    pub fn click(&self, text: &str) -> Vec<Message> {
        let mut ui = self.ui();
        ui.click(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        ui.into_messages().collect()
    }

    pub fn press_button(&mut self, text: &str) {
        for message in self.click(text) {
            self.send(message);
        }
    }

    pub fn press(
        &self,
        key: impl Into<keyboard::Key>,
        modifiers: Modifiers,
    ) -> (Vec<Message>, bool) {
        self.press_in(COMPOSER_ID, key, modifiers)
    }

    /// The messages of a key pressed in the field, and whether it used it.
    pub fn press_in(
        &self,
        field: &'static str,
        key: impl Into<keyboard::Key>,
        modifiers: Modifiers,
    ) -> (Vec<Message>, bool) {
        let mut ui = self.ui();
        ui.click(iced_test::selector::id(field)).unwrap();
        let mut event = iced_test::simulator::press_key(key, None);
        if let iced::Event::Keyboard(keyboard::Event::KeyPressed { modifiers: m, .. }) = &mut event
        {
            *m = modifiers;
        }
        let status = ui.simulate([event]);
        let used = status.contains(&iced::event::Status::Captured);
        // Without the click.
        (ui.into_messages().skip(1).collect(), used)
    }
}

pub async fn with_messages(messages: Vec<NewMessage>) -> Fixture {
    Fixture::new(with_endpoints(&["a"]), async |store| {
        add_session(store, messages).await;
    })
    .await
}

#[tokio::test]
async fn messages_show_their_text() {
    let markdown = format!("# Title\n\n- item\n\n```rust\n{CODE}\n```");
    let f = with_messages(vec![user("**as typed**"), reply(&markdown)]).await;
    // Formatted text is not found by the selectors: see the snapshots below.
    for text in ["**as typed**", "rust"] {
        assert!(f.finds(text), "{text}");
    }
    for text in ["# Title", "Retry", "Stopped", "Thought"] {
        assert!(!f.finds(text), "{text}");
    }
}

#[tokio::test]
async fn copy_buttons() {
    let text = format!("Look:\n\n```rust\n{CODE}\n```");
    let mut f = with_messages(vec![reply(&text)]).await;
    let mut ui = f.ui();
    // The block's button is above the message's.
    let copies = ui.find("Copy").unwrap();
    ui.point_at(copies.visible_bounds().unwrap().center());
    ui.simulate(iced_test::simulator::click());
    let messages: Vec<_> = ui.into_messages().collect();
    let [Message::Chat(Action::Copy(code))] = &messages[..] else {
        panic!("{messages:?}");
    };
    assert_eq!(code, CODE);
    f.take_effects();
    f.act(Action::Copy(code.clone()));
    assert_eq!(f.take_effects(), [Effect::Copy(CODE.into())]);

    let f = with_messages(vec![reply("*two*")]).await;
    let messages = f.click("Copy");
    assert!(matches!(&messages[..], [Message::Chat(Action::Copy(text))] if text == "*two*"));
}

#[tokio::test]
async fn reply_without_markdown_is_shown_as_it_is() {
    let html = "<div>\nHello\n</div>";
    let f = with_messages(vec![reply(html)]).await;
    assert!(f.finds(html));
    let messages = f.click("Copy");
    assert!(matches!(&messages[..], [Message::Chat(Action::Copy(text))] if text == html));
}

#[tokio::test]
async fn links_are_clickable() {
    let f = with_messages(vec![reply("[docs](https://a.example)")]).await;
    let mut ui = f.ui();
    // The line above the button.
    let copy = ui.find("Copy").unwrap().visible_bounds().unwrap();
    ui.point_at(copy.center() - iced::Vector::new(0.0, copy.height + STYLE.spacing));
    ui.simulate(iced_test::simulator::click());
    let clicked: Vec<_> = ui.into_messages().collect();
    let [Message::Chat(Action::OpenLink(url))] = &clicked[..] else {
        panic!("{clicked:?}");
    };
    assert_eq!(url, "https://a.example");
}

#[tokio::test]
async fn thinking_expands() {
    let mut thought = reply("answer");
    let thinking = MessagePart::Thinking {
        text: "a plan".into(),
        signature: None,
    };
    thought.parts.insert(0, thinking);
    let mut f = with_messages(vec![thought]).await;
    assert!(!f.finds("a plan"));
    f.press_button("▸ Thought");
    assert!(f.finds("a plan"));
    f.press_button("▾ Thought");
    assert!(!f.finds("a plan"));
}

#[tokio::test]
async fn failure_offers_retry() {
    let failed = || NewMessage {
        status: MessageStatus::Failed {
            error: "A rejected the API key.\ninvalid key".into(),
        },
        ..reply("")
    };
    let f = with_messages(vec![user("Hello"), failed()]).await;
    assert!(f.finds("A rejected the API key."));
    assert!(f.finds("invalid key"));
    let messages = f.click("Retry");
    assert!(matches!(messages[..], [Message::Chat(Action::Retry)]));
    // Only at the end of the conversation.
    let f = with_messages(vec![user("Hello"), failed(), user("Hello?")]).await;
    assert!(!f.finds("Retry"));
}

#[tokio::test]
async fn usage_and_status_lines() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    assert!(f.finds("…"));
    let stop = f.click("Stop");
    assert!(matches!(stop[..], [Message::Chat(Action::Stop)]));
    f.answer(Ok(ChatEvent::ThinkingDelta("Hm".into())));
    f.until(|f| !f.last().message.parts.is_empty()).await;
    assert!(f.finds("▸ Thinking…"));
    f.answer(Ok(ChatEvent::Usage(parley_core::llm::Usage {
        input_tokens: Some(1234),
        output_tokens: Some(340),
        reasoning_tokens: None,
    })));
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    for text in [
        "a-1 · 1.2k in · 340 out",
        "▸ Thought for 1 s",
        "The model sent no text.",
        "Send",
    ] {
        assert!(f.finds(text), "{text}");
    }
    f.ask("Again").await;
    f.act(Action::Stop);
    assert!(f.finds("Stopped"));
}

#[tokio::test]
async fn enter_sends_and_shift_enter_does_not() {
    let mut f = Fixture::chat().await;
    f.type_text("Hello");
    let (messages, used) = f.press(Named::Enter, Modifiers::empty());
    assert!(matches!(messages[..], [Message::Chat(Action::Send)]) && used);
    let (messages, _) = f.press(Named::Enter, Modifiers::SHIFT);
    let [Message::Chat(edit @ Action::Edit(_))] = &messages[..] else {
        panic!("{messages:?}");
    };
    f.act(edit.clone());
    f.type_text("you");
    assert_eq!(f.open().composer.text(), "Hello\nyou");
    assert!(!f.app.chat().is_replying(f.open().id));
}

#[tokio::test]
async fn blank_text_cannot_be_sent() {
    let mut f = Fixture::chat().await;
    f.type_text(" \n ");
    assert!(f.click("Send").is_empty());
    f.type_text("x");
    assert!(matches!(f.click("Send")[..], [Message::Chat(Action::Send)]));
}

#[tokio::test]
async fn esc_stops_only_a_reply() {
    let mut f = Fixture::chat().await;
    let (messages, used) = f.press(Named::Escape, Modifiers::empty());
    assert!(messages.is_empty() && !used);
    f.ask("Hello").await;
    let (messages, used) = f.press(Named::Escape, Modifiers::empty());
    assert!(matches!(messages[..], [Message::Chat(Action::Stop)]) && used);
}

/// The app sees the delete shortcut only if the field does not use the key.
#[tokio::test]
async fn delete_shortcut_works_in_the_composer() {
    let mut f = Fixture::chat().await;
    f.type_text("Hello");
    let key = match parley_core::os::Os::current() {
        parley_core::os::Os::MacOs => Named::Backspace,
        _ => Named::Delete,
    };
    let (messages, used) = f.press(key, Modifiers::COMMAND);
    assert!(messages.is_empty() && !used, "{messages:?}");
    let (messages, used) = f.press(Named::Backspace, Modifiers::empty());
    assert!(matches!(messages[..], [Message::Chat(Action::Edit(_))]) && used);
}

#[tokio::test]
async fn missing_endpoint_offers_settings() {
    let mut f = Fixture::new(Settings::default(), async |_| {}).await;
    f.new_chat().await;
    f.type_text("Hello");
    assert!(f.finds("No provider set up"));
    let messages = f.click("Open Settings");
    assert!(matches!(messages[..], [Message::OpenSettings]));
    assert!(f.click("Send").is_empty());
    let mut ui = f.ui();
    ui.click(iced_test::selector::id(COMPOSER_ID)).unwrap();
    ui.typewrite("x");
    assert_eq!(ui.into_messages().count(), 0, "disabled");
}

#[tokio::test]
async fn long_text_stops_growing() {
    let mut f = Fixture::chat().await;
    let height = |f: &Fixture| {
        let mut ui = f.ui();
        let field = ui.find(iced_test::selector::id(COMPOSER_ID)).unwrap();
        field.bounds().height
    };
    let one = height(&f);
    f.type_text("1\n2\n3");
    let three = height(&f);
    assert!(three > one * 1.5, "{one} {three}");
    f.type_text(&"\n".repeat(30));
    assert!(height(&f) < one * 8.0 && height(&f) > three * 1.5);
}

#[tokio::test]
async fn jump_button_appears_when_scrolled_up() {
    let mut f = Fixture::chat().await;
    let label = "↓ Jump to latest";
    f.send(at(200.0, 300.0));
    assert!(!f.finds(label));
    f.send(at(100.0, 300.0));
    let messages = f.click(label);
    assert!(matches!(
        messages[..],
        [Message::Chat(Action::JumpToLatest)]
    ));
}

/// The list says how high it and the messages are.
#[tokio::test]
async fn sizes_are_reported() {
    for (lines, fits) in [(1, true), (200, false)] {
        let f = with_messages(vec![reply(&"line\n\n".repeat(lines))]).await;
        let mut ui = f.ui();
        ui.simulate([iced::Event::Window(iced::window::Event::RedrawRequested(
            iced::time::Instant::now(),
        ))]);
        let (mut list, mut content) = (None, None);
        for message in ui.into_messages() {
            match message {
                Message::ChatEvent(Event::ListResized(height)) => list = Some(height),
                Message::ChatEvent(Event::ContentResized(height)) => content = Some(height),
                _ => {}
            }
        }
        assert_eq!(content.unwrap() <= list.unwrap(), fits);
    }
}

/// The list itself reports when the user scrolls.
#[tokio::test]
async fn wheel_reports_the_position() {
    let f = with_messages(vec![reply(&"line\n\n".repeat(200))]).await;
    let mut ui = f.ui();
    ui.point_at(iced::Point::new(600.0, 300.0));
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
        delta: iced::mouse::ScrollDelta::Pixels { x: 0.0, y: -50.0 },
    })]);
    let messages: Vec<_> = ui.into_messages().collect();
    let Some(Message::ChatEvent(Event::Scrolled(position))) = messages.last() else {
        panic!("{messages:?}");
    };
    assert!((position.offset - 50.0).abs() < 0.1);
    assert!(position.content_height > position.height);
}

/// Everything Markdown has is drawn in both themes; code changes its colours.
#[tokio::test]
async fn markdown_follows_the_theme() {
    #[cfg(target_os = "macos")]
    crate::ui::fonts::add_bold();
    let text = format!(
        "# Title\n\nUse `cargo`, **bold** *text* and [docs](https://a.example).\n\n> quoted\n\n\
         | col | b |\n|---|---|\n| cell | 2 |\n\n---\n\n![alt text](x.png)\n\n\
         - [x] task\n\n```rust\n{CODE}\n```"
    );
    let mut f = with_messages(vec![user("Show *everything*"), reply(&text)]).await;
    let dir = tempfile::tempdir().unwrap();
    let dark = dir.path().join("dark");
    for (preference, theme, is_dark) in [
        // The first image is stored, the others are compared with it.
        (ThemePreference::Dark, Theme::Dark, true),
        (ThemePreference::Light, Theme::Light, false),
        (ThemePreference::Dark, Theme::Dark, true),
    ] {
        f.send(Message::ThemeChanged(preference));
        let mut ui = Simulator::<Message>::with_size(
            iced::Settings::default(),
            Size::new(1000.0, 900.0),
            f.app.view(f.window),
        );
        let image = ui.snapshot(&theme).unwrap();
        assert_eq!(image.matches_image(&dark).unwrap(), is_dark);
    }
}

#[tokio::test]
async fn blank_code_lines_have_a_height() {
    let mut below = Vec::new();
    for code in ["a\n\n\nb", "a\nx\ny\nb", "a\nb"] {
        let reply = reply(&format!("```rust\n{code}\n```"));
        let f = with_messages(vec![reply, user("below")]).await;
        let text = f.ui().find("below").unwrap();
        below.push(text.visible_bounds().unwrap().y);
    }
    assert!(
        (below[0] - below[1]).abs() < 0.1 && below[0] > below[2],
        "{below:?}"
    );
}
