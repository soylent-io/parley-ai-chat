//! What the pane shows, and what clicks and keys do.

use iced::keyboard::{self, Modifiers, key::Named};
use iced::{Point, Size, Theme, mouse, window};
use iced_test::simulator::Simulator;
use parley_core::settings::ThemePreference;

use super::*;
use crate::geometry::DEFAULT_SIZE;
use crate::testing::SETTINGS_SIZE;
use crate::ui::style::STYLE;

const CODE: &str = "fn main() {\n    println!(\"hi\");\n\n}";

impl Fixture {
    pub fn ui(&self) -> Simulator<'_, Message> {
        let settings = self.app.window(WindowKind::Settings);
        let size = if settings == app::WindowState::Open(self.window) {
            SETTINGS_SIZE
        } else {
            DEFAULT_SIZE
        };
        Simulator::with_size(iced::Settings::default(), size, self.app.view(self.window))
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
    for text in ["**as typed**", "Title", "item", "rust"] {
        assert!(f.finds(text), "{text}");
    }
    for text in ["# Title", "Retry", "Stopped", "Thought"] {
        assert!(!f.finds(text), "{text}");
    }
}

#[tokio::test]
async fn focus_stays_in_its_window() {
    use iced_test::runtime::{Action as RuntimeAction, task};
    let mut f = Fixture::chat().await;
    let main = f.open_settings();
    for (window, focused) in [(main, true), (f.window, false)] {
        let mut screen = crate::testing::Screen::new().await;
        let outside = mouse::Cursor::Unavailable;
        screen.show(&f.app, window, None, outside, []);
        let mut actions = task::into_stream(crate::ui::focus::<Message>(COMPOSER_ID)).unwrap();
        let Some(RuntimeAction::Widget(mut focus)) = actions.next().await else {
            panic!("no operation");
        };
        screen.show(&f.app, window, Some(focus.as_mut()), outside, []);
        let key =
            iced_test::simulator::press_key(keyboard::Key::Character("a".into()), Some("a".into()));
        let messages = screen.show(&f.app, window, None, outside, [key]);
        assert_eq!(
            messages
                .iter()
                .any(|m| matches!(m, Message::Chat(Action::Edit(_)))),
            focused
        );
    }
}

#[tokio::test]
async fn in_use_with_a_focused_field_or_selected_text() {
    use iced_test::runtime::{Action as RuntimeAction, task};
    let f = with_messages(vec![user("bread")]).await;
    let bread = f.ui().find("bread").unwrap().bounds().center();
    let field = iced_test::selector::id(COMPOSER_ID);
    let field = f.ui().find(field).unwrap().bounds().center();
    let click = || iced_test::simulator::click();
    let double: Vec<_> = click().chain(click()).collect();
    for (at, events, expected) in [
        (bread, vec![], false),
        (field, click().collect(), true),
        (bread, click().collect(), false),
        (bread, double, true),
    ] {
        let cursor = mouse::Cursor::Available(at);
        let mut screen = crate::testing::Screen::new().await;
        screen.show(&f.app, f.window, None, cursor, events);
        let mut actions = task::into_stream(crate::ui::in_use()).unwrap();
        let Some(RuntimeAction::Widget(mut operation)) = actions.next().await else {
            panic!("no operation");
        };
        screen.show(&f.app, f.window, Some(operation.as_mut()), cursor, []);
        operation.finish();
        drop(operation);
        let Some(RuntimeAction::Output(is_used)) = actions.next().await else {
            panic!("no answer");
        };
        assert_eq!(is_used, expected, "{at:?}");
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
    let messages = f.click(icons::COPY);
    assert!(matches!(&messages[..], [Message::Chat(Action::Copy(text))] if text == "*two*"));
}

#[tokio::test]
async fn reply_without_markdown_is_shown_as_it_is() {
    let html = "<div>\nHello\n</div>";
    let f = with_messages(vec![reply(html)]).await;
    assert!(f.finds(html));
    let messages = f.click(icons::COPY);
    assert!(matches!(&messages[..], [Message::Chat(Action::Copy(text))] if text == html));
}

#[tokio::test]
async fn links_are_clickable() {
    let f = with_messages(vec![reply("[docs](https://a.example)")]).await;
    let mut ui = f.ui();
    ui.click("docs").unwrap();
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
        redacted: false,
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
    let stop = f.click(icons::STOP);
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
        icons::SEND,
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
    assert!(f.click(icons::SEND).is_empty());
    f.type_text("x");
    assert!(matches!(
        f.click(icons::SEND)[..],
        [Message::Chat(Action::Send)]
    ));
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
    assert!(matches!(
        messages[..],
        [Message::ShowWindow(WindowKind::Settings)]
    ));
    assert!(f.click(icons::SEND).is_empty());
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
    ui.point_at(Point::new(600.0, 300.0));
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

/// A notch of the wheel scrolls up from the end, also while a reply grows.
#[tokio::test]
async fn wheel_leaves_the_end_of_a_growing_reply() {
    use iced::advanced::widget::operation::scrollable::{RelativeOffset, snap_to};
    use iced::widget::operation::Animation;

    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    let mut text = "line\n\n".repeat(200);
    f.answer_text(&text);
    f.until(|f| f.texts()[1] == text).await;
    let mut screen = crate::testing::Screen::new().await;
    let pointer = mouse::Cursor::Available(Point::new(600.0, 300.0));
    let is_scroll = |m: &Message| matches!(m, Message::ChatEvent(_));
    let notch = iced::Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
    });
    let mut frame = |f: &mut Fixture, events: Vec<iced::Event>| {
        let snaps = f.take_effects().contains(&Effect::ScrollToEnd);
        let mut snap = snap_to::<()>(
            MESSAGES_ID.into(),
            RelativeOffset::END.into(),
            Animation::Instant,
        );
        let operation = snaps.then_some(&mut snap as &mut dyn iced::advanced::widget::Operation);
        let messages = screen.show(&f.app, f.window, operation, pointer, events);
        for message in messages.into_iter().filter(is_scroll) {
            f.send(message);
        }
    };
    for _ in 0..3 {
        frame(&mut f, vec![]);
    }
    assert!(f.open().scroll.is_following());
    frame(&mut f, vec![notch]);
    for _ in 0..20 {
        text.push_str("more\n\n");
        f.answer_text("more\n\n");
        f.until(|f| f.texts()[1] == text).await;
        frame(&mut f, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(f.open().scroll.is_away());
}

/// Holding the mouse beyond the edge scrolls to the end that way and selects on.
#[tokio::test]
async fn selecting_beyond_the_edge_scrolls() {
    use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_by, scroll_to};
    use iced::mouse::{Button, Event as Mouse};
    use iced::widget::operation::Animation;

    let lines: Vec<_> = (0..60).map(|line| format!("line{line}")).collect();
    let mut f = with_messages(vec![user("Hello"), reply(&lines.join("\n\n"))]).await;
    let mut screen = crate::testing::Screen::new().await;
    let mut scroll_to_start = true;
    let mut position = None;
    let mut frame = |f: &mut Fixture, y: f32, events: Vec<iced::Event>| {
        let mut by = 0.0;
        for effect in f.take_effects() {
            if let Effect::ScrollBy(step) = effect {
                by += step;
            }
        }
        let offset = AbsoluteOffset { x: 0.0, y: by };
        let mut step = scroll_by::<()>(MESSAGES_ID.into(), offset, Animation::Instant);
        let start = AbsoluteOffset { x: 0.0, y: 0.0 };
        let mut start = scroll_to::<()>(MESSAGES_ID.into(), start.into(), Animation::Instant);
        let operation: &mut dyn iced::advanced::widget::Operation =
            if std::mem::take(&mut scroll_to_start) {
                &mut start
            } else {
                &mut step
            };
        let pointer = mouse::Cursor::Available(Point::new(600.0, y));
        let messages = screen.show(&f.app, f.window, Some(operation), pointer, events);
        let mut copied = None;
        let mut steps = 0;
        for message in messages {
            match message {
                Message::Chat(Action::Copy(text)) => copied = Some(text),
                Message::ChatEvent(event) => {
                    steps += usize::from(matches!(event, Event::SelectedBeyond(_)));
                    if let Event::Scrolled(now) = event {
                        position = Some(now);
                    }
                    f.send(Message::ChatEvent(event));
                }
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        (steps, copied, position)
    };
    let to = |y| {
        iced::Event::Mouse(Mouse::CursorMoved {
            position: Point::new(600.0, y),
        })
    };
    let press = iced::Event::Mouse(Mouse::ButtonPressed(Button::Left));
    let release = iced::Event::Mouse(Mouse::ButtonReleased(Button::Left));
    let mut copy = iced_test::simulator::press_key(keyboard::Key::Character("c".into()), None);
    if let iced::Event::Keyboard(keyboard::Event::KeyPressed { modifiers, .. }) = &mut copy {
        *modifiers = Modifiers::COMMAND;
    }
    let height = DEFAULT_SIZE.height;
    for _ in 0..3 {
        frame(&mut f, 300.0, vec![]);
    }
    frame(&mut f, 300.0, vec![press.clone()]);
    for y in [height + 300.0, -300.0] {
        frame(&mut f, y, vec![to(y)]);
        let mut frames = 0;
        // No more moves of the mouse.
        let position = loop {
            let (steps, _, position) = frame(&mut f, y, vec![]);
            if steps == 0 && frames > 2 {
                break position.unwrap();
            }
            frames += 1;
            assert!(frames < 2000, "does not end");
        };
        assert!(frames > 10, "{frames}");
        let at_start = position.offset < 1.5;
        let at_end = position.offset + position.height > position.content_height - 1.5;
        assert_eq!((at_start, at_end), (y < 0.0, y > 0.0), "{position:?}");
        let copied = frame(&mut f, y, vec![copy.clone()]).1.unwrap();
        assert_eq!(copied.contains("line59"), y > 0.0, "{copied}");
        assert_eq!(copied.contains("line0\n"), y < 0.0, "{copied}");
    }
    frame(&mut f, -300.0, vec![release]);
    assert_eq!(frame(&mut f, -300.0, vec![]).0, 0);

    // The button may be released over another window.
    let below = height + 300.0;
    frame(&mut f, 300.0, vec![press]);
    frame(&mut f, below, vec![to(below)]);
    frame(&mut f, below, vec![]);
    assert_eq!(frame(&mut f, below, vec![]).0, 1);
    frame(
        &mut f,
        below,
        vec![iced::Event::Window(window::Event::Unfocused)],
    );
    assert_eq!(frame(&mut f, below, vec![]).0, 0);
}

/// Everything Markdown has is drawn in both themes; code changes its colours.
#[tokio::test]
async fn markdown_follows_the_theme() {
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

/// Presses, moves and releases the mouse, then presses Cmd-C or Ctrl-C.
pub fn drag_and_copy(ui: &mut Simulator<'_, Message>, from: Point, to: Point) {
    use iced::mouse::{Button, Event as Mouse};
    ui.point_at(from);
    ui.simulate([iced::Event::Mouse(Mouse::ButtonPressed(Button::Left))]);
    ui.point_at(to);
    let mut copy = iced_test::simulator::press_key(keyboard::Key::Character("c".into()), None);
    if let iced::Event::Keyboard(keyboard::Event::KeyPressed { modifiers, .. }) = &mut copy {
        *modifiers = Modifiers::COMMAND;
    }
    ui.simulate([
        iced::Event::Mouse(Mouse::CursorMoved { position: to }),
        iced::Event::Mouse(Mouse::ButtonReleased(Button::Left)),
        copy,
    ]);
}

pub fn copied(ui: Simulator<'_, Message>) -> Option<String> {
    ui.into_messages().find_map(|message| match message {
        Message::Chat(Action::Copy(text)) => Some(text),
        _ => None,
    })
}

#[tokio::test]
async fn selection_spans_blocks_and_messages() {
    let markdown = "# Title\nSome *formatted* text\n\n- one\n- [x] two\n\n\
                    | a | b | c |\n|---|---|---|\n| d | | ![e](x.png) f |\n\n```rust\nlet x;\n\nlet y;\n```";
    let f = with_messages(vec![user("Question\nin two lines"), reply(markdown)]).await;
    let mut ui = f.ui();
    let first = ui.find("Question\nin two lines").unwrap();
    let start = first.visible_bounds().unwrap().position();
    let last = ui.find("let y;").unwrap().visible_bounds().unwrap();
    let end = Point::new(last.x + last.width + 50.0, last.center_y());
    drag_and_copy(&mut ui, start, end);
    assert_eq!(
        copied(ui).unwrap(),
        "Question\nin two lines\n\nTitle\n\nSome formatted text\n\n• one\n[x] two\n\n\
         a\tb\tc\nd\t\te f\n\nlet x;\n\nlet y;"
    );
}

#[tokio::test]
async fn selection_starts_anywhere_and_goes_both_ways() {
    let f = with_messages(vec![reply("one two three")]).await;
    let bounds = |ui: &mut Simulator<'_, Message>| {
        let text = ui.find("one two three").unwrap();
        text.visible_bounds().unwrap()
    };
    let mut ui = f.ui();
    let text = bounds(&mut ui);
    let (start, end) = (
        Point::new(text.x, text.center_y()),
        Point::new(text.x + text.width, text.center_y()),
    );
    drag_and_copy(&mut ui, end, start);
    assert_eq!(copied(ui).unwrap(), "one two three");

    // A click selects nothing.
    let mut ui = f.ui();
    drag_and_copy(&mut ui, text.center(), text.center());
    assert_eq!(copied(ui), None);

    // The second click of a double click takes the word.
    let mut ui = f.ui();
    ui.point_at(text.center());
    ui.simulate(iced_test::simulator::click());
    drag_and_copy(&mut ui, text.center(), text.center());
    assert_eq!(copied(ui).unwrap(), "two");
}

/// Selecting a link's text does not open it.
#[tokio::test]
async fn dragging_over_a_link_selects() {
    let f = with_messages(vec![reply("[documentation](https://a.example)")]).await;
    let mut ui = f.ui();
    let link = ui.find("documentation").unwrap().visible_bounds().unwrap();
    let from = Point::new(link.x + 1.0, link.center_y());
    let to = Point::new(link.x + link.width - 1.0, link.center_y());
    drag_and_copy(&mut ui, from, to);
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(&messages[..], [Message::Chat(Action::Copy(text))] if text == "documentation"),
        "{messages:?}"
    );
}

/// A trackpad moves a little during a click.
#[tokio::test]
async fn shaky_click_opens_a_link() {
    let f = with_messages(vec![reply("[documentation](https://a.example)")]).await;
    let mut ui = f.ui();
    let link = ui.find("documentation").unwrap().visible_bounds().unwrap();
    let to = link.center() + iced::Vector::new(2.0, 0.0);
    drag_and_copy(&mut ui, link.center(), to);
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(&messages[..], [Message::Chat(Action::OpenLink(_))]),
        "{messages:?}"
    );
}

/// Else Cmd-C in a text field would copy it.
#[tokio::test]
async fn buttons_and_typing_end_the_selection() {
    let f = with_messages(vec![user("Hi"), reply("one two three")]).await;
    let select = |ui: &mut Simulator<'_, Message>| {
        let text = ui.find("one two three").unwrap().visible_bounds().unwrap();
        let end = Point::new(text.x + text.width, text.center_y());
        drag_and_copy(ui, Point::new(text.x, text.center_y()), end);
    };
    let copies = |ui: Simulator<'_, Message>| {
        let messages = ui.into_messages();
        let copied =
            |m: &Message| matches!(m, Message::Chat(Action::Copy(t)) if t == "one two three");
        messages.filter(copied).count()
    };
    let copy = || {
        let mut key = iced_test::simulator::press_key(keyboard::Key::Character("c".into()), None);
        if let iced::Event::Keyboard(keyboard::Event::KeyPressed { modifiers, .. }) = &mut key {
            *modifiers = Modifiers::COMMAND;
        }
        key
    };
    let mut ui = f.ui();
    select(&mut ui);
    ui.simulate([copy()]);
    assert_eq!(copies(ui), 2);

    let mut ui = f.ui();
    select(&mut ui);
    ui.click(icons::REGENERATE).unwrap();
    ui.simulate([copy()]);
    assert_eq!(copies(ui), 1);

    // The search field uses the key itself.
    let mut ui = f.ui();
    select(&mut ui);
    ui.click(iced_test::selector::id(crate::sidebar::SEARCH_ID))
        .unwrap();
    ui.simulate([copy()]);
    assert_eq!(copies(ui), 1);

    let mut ui = f.ui();
    select(&mut ui);
    ui.typewrite("x");
    ui.simulate([copy()]);
    assert_eq!(copies(ui), 1);
}

#[tokio::test]
async fn windows_line_breaks_are_one_line_break() {
    let f = with_messages(vec![user("é\r\nb")]).await;
    assert!(f.finds("é\nb"));
}

/// Scrolling with the bar, then Shift-click, selects long texts.
#[tokio::test]
async fn scroll_bar_keeps_the_selection() {
    let text = format!("first line\n\n{}", "line\n\n".repeat(200));
    let f = with_messages(vec![reply(&text)]).await;
    let mut ui = f.ui();
    let line = ui.find("first line").unwrap().visible_bounds().unwrap();
    let end = Point::new(line.x + line.width, line.center_y());
    drag_and_copy(&mut ui, Point::new(line.x, line.center_y()), end);
    let bar = Point::new(DEFAULT_SIZE.width - 3.0, DEFAULT_SIZE.height / 2.0);
    ui.point_at(bar);
    ui.simulate(iced_test::simulator::click());
    let mut copy = iced_test::simulator::press_key(keyboard::Key::Character("c".into()), None);
    if let iced::Event::Keyboard(keyboard::Event::KeyPressed { modifiers, .. }) = &mut copy {
        *modifiers = Modifiers::COMMAND;
    }
    ui.simulate([copy]);
    let copies = ui.into_messages();
    let copies = copies.filter(|m| matches!(m, Message::Chat(Action::Copy(_))));
    assert_eq!(copies.count(), 2);
}

#[tokio::test]
async fn code_scroll_bar_keeps_the_selection() {
    let code = format!("```text\nstart {}\n```", "long ".repeat(100));
    let f = with_messages(vec![reply(&format!("first line\n\n{code}"))]).await;
    let mut ui = f.ui();
    let line = ui.find("first line").unwrap().visible_bounds().unwrap();
    let end = Point::new(line.x + line.width, line.center_y());
    drag_and_copy(&mut ui, Point::new(line.x, line.center_y()), end);
    let long = ui.find(format!("start {}", "long ".repeat(100))).unwrap();
    let long = long.visible_bounds().unwrap();
    // Below the line are the padding and, in it, the bar.
    let bar = Point::new(
        long.x + 20.0,
        long.y + long.height + STYLE.chat_text_size * 0.92 - 3.0,
    );
    drag_and_copy(&mut ui, bar, bar);
    let copies = ui.into_messages();
    let copies =
        copies.filter(|m| matches!(m, Message::Chat(Action::Copy(t)) if t == "first line"));
    assert_eq!(copies.count(), 2);
}

/// Else Cmd-C in the message field copies the selection of the chat.
#[tokio::test]
async fn focusing_a_field_ends_the_selection() {
    let mut f = with_messages(vec![reply("one")]).await;
    let before = f.app.chat().focused;
    let open = f.open().id;
    f.send(Message::SessionOpened(Some(open)));
    assert!(f.app.chat().focused > before);
}
