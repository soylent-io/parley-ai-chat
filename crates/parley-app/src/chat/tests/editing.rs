//! Editing messages and asking for another reply.

use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use parley_core::domain::{AttachmentId, AttachmentKind};
use parley_core::store::{AttachmentInfo, AttachmentSource};

use super::pane::with_messages;
use super::*;
use crate::models::Pick;
use crate::ui::confirm::DialogKey;

/// With this many questions "q0", "q1"… and their answers "a0", "a1"…
async fn with_exchanges(count: usize) -> Fixture {
    let exchange = |i| [user(&format!("q{i}")), reply(&format!("a{i}"))];
    with_messages((0..count).flat_map(exchange).collect()).await
}

impl Fixture {
    fn id_at(&self, index: usize) -> MessageId {
        self.open().messages[index].message.id
    }

    fn editor(&self) -> Option<&Editor> {
        self.app.chat().editor(self.open())
    }

    fn edited_text(&self) -> Option<String> {
        self.editor().map(|editor| editor.text.text())
    }

    /// Opens the editor on the message and replaces the text.
    fn edit(&mut self, index: usize, text: &str) {
        self.act(Action::EditMessage(self.id_at(index)));
        self.act(Action::EditorInput(text_editor::Action::SelectAll));
        self.act(Action::EditorInput(text_editor::Action::Edit(
            text_editor::Edit::Paste(Arc::new(text.into())),
        )));
    }

    /// What the last request asked, as "role: text".
    fn asked(&self) -> Vec<String> {
        let count = self.provider.sent.lock().unwrap().len();
        let messages = self.request(count - 1).messages;
        messages
            .iter()
            .map(|m| {
                let [parley_core::llm::Part::Text(text)] = &m.parts[..] else {
                    panic!("{:?}", m.parts);
                };
                format!("{:?}: {text}", m.role)
            })
            .collect()
    }

    fn is_replying(&self) -> bool {
        self.app.chat().is_replying(self.open().id)
    }

    pub async fn finish_reply(&mut self, text: &str) {
        self.answer_text(text);
        self.answer_done();
        self.until(|f| *f.status() == MessageStatus::Complete).await;
    }
}

#[tokio::test]
async fn last_question_is_resent_without_asking() {
    let mut f = with_exchanges(2).await;
    let before = f.open().messages[2].message.clone();
    f.type_text("draft");
    f.edit(2, "new");
    f.act(Action::SaveEdit);
    assert!(f.editor().is_none());
    f.requested().await;
    assert_eq!(f.asked(), ["User: q0", "Assistant: a0", "User: new"]);
    assert_eq!(f.texts(), ["q0", "a0", "new", ""]);
    let after = &f.open().messages[2].message;
    assert_eq!((after.id, after.created_at), (before.id, before.created_at));
    assert_eq!(f.open().composer.text(), "draft");
    f.finish_reply("a").await;
    f.assert_stored().await;
    let session = f.store.session(f.open().id).await.unwrap();
    assert_eq!(session.title, None);
}

#[tokio::test]
async fn earlier_question_asks_first() {
    let mut f = with_exchanges(3).await;
    f.edit(0, "new");
    f.act(Action::SaveEdit);
    assert!(f.finds("Delete 5 later messages and resend?"));
    // Nothing reaches the pane.
    f.act(Action::CancelEdit);
    f.take_effects();
    f.send(Message::DialogChoice(Choice::Cancel));
    assert_eq!(f.take_effects(), [Effect::FocusEditor]);
    assert_eq!(f.edited_text().as_deref(), Some("new"));
    assert_eq!(f.texts().len(), 6);
    assert!(!f.is_replying());
    f.assert_stored().await;

    f.act(Action::SaveEdit);
    f.send(Message::DialogKey(DialogKey::Switch));
    f.send(Message::DialogKey(DialogKey::Press));
    f.requested().await;
    assert_eq!(f.asked(), ["User: new"]);
    assert_eq!(f.texts(), ["new", ""]);
    f.finish_reply("a").await;
    f.assert_stored().await;
}

#[tokio::test]
async fn dialog_counts_a_single_message() {
    let mut f = with_messages(vec![user("one"), user("two")]).await;
    f.edit(0, "new");
    f.act(Action::SaveEdit);
    assert!(f.finds("Delete 1 later message and resend?"));
}

/// The dialog was about another message.
#[tokio::test]
async fn confirmation_is_only_for_its_message() {
    let mut f = with_exchanges(2).await;
    f.edit(0, "new");
    f.act(Action::ConfirmEdit(f.id_at(2)));
    assert!(!f.is_replying());
    assert!(f.editor().is_some());
}

#[tokio::test]
async fn unchanged_question_gets_another_reply() {
    let mut f = with_exchanges(1).await;
    f.act(Action::EditMessage(f.id_at(0)));
    f.act(Action::SaveEdit);
    f.requested().await;
    assert_eq!(f.asked(), ["User: q0"]);
    assert_eq!(f.texts(), ["q0", ""]);
}

#[tokio::test]
async fn blank_text_is_not_saved() {
    let mut f = with_exchanges(1).await;
    f.edit(0, " \n");
    f.act(Action::SaveEdit);
    assert!(!f.is_replying());
    assert_eq!(f.edited_text().as_deref(), Some(" \n"));
    assert!(f.click("Save & send").is_empty());
}

#[tokio::test]
async fn one_message_is_edited_at_a_time() {
    let mut f = with_exchanges(2).await;
    for (index, text) in [(0, "q0"), (2, "q1")] {
        let id = f.id_at(index);
        f.act(Action::EditMessage(id));
        let editor = f.editor().unwrap();
        assert_eq!((editor.message, editor.text.text()), (id, text.into()));
        f.edit(index, "changed");
    }
    // Replies cannot be edited.
    f.act(Action::EditMessage(f.id_at(1)));
    assert_eq!(f.edited_text().as_deref(), Some("changed"));
    f.act(Action::CancelEdit);
    assert!(f.editor().is_none());
    assert_eq!(f.texts(), ["q0", "a0", "q1", "a1"]);
    f.assert_stored().await;
}

#[tokio::test]
async fn edit_stays_with_its_chat() {
    let mut f = with_exchanges(1).await;
    let first = f.open().id;
    f.edit(0, "changed");
    f.new_chat().await;
    assert!(f.editor().is_none());
    f.take_effects();
    f.show(first).await;
    assert_eq!(f.edited_text().as_deref(), Some("changed"));
    // The editor is not drawn yet.
    assert!(f.take_effects().contains(&Effect::FocusComposer));
    f.reopen_window();
    assert!(f.take_effects().contains(&Effect::FocusEditor));
    let main = f.open_settings();
    let settings = std::mem::replace(&mut f.window, main);
    f.send(Message::CloseRequested(settings));
    assert_eq!(f.take_effects(), []);
    f.send(Message::MainUnused);
    assert_eq!(f.take_effects(), [Effect::FocusEditor]);
    f.send(Message::Sidebar(sidebar::Action::ConfirmDelete(first)));
    f.until(|f| f.app.chat().open_chat().is_none_or(|o| o.id != first))
        .await;
    assert!(f.app.chat().editors.is_empty());
}

#[tokio::test]
async fn nothing_is_edited_during_a_reply() {
    let mut f = with_exchanges(1).await;
    assert!(f.finds(icons::EDIT) && f.finds(icons::REGENERATE));
    // Opened before.
    f.edit(0, "changed");
    f.ask("next").await;
    assert!(!f.finds(icons::EDIT) && !f.finds(icons::REGENERATE));
    assert!(f.click("Save & send").is_empty());
    f.act(Action::SaveEdit);
    f.act(Action::EditMessage(f.id_at(2)));
    assert_eq!(f.edited_text().as_deref(), Some("changed"));
    f.act(Action::Retry);
    assert_eq!(f.texts(), ["q0", "a0", "next", ""]);
    f.finish_reply("a").await;
    assert!(f.finds(icons::EDIT) && f.finds(icons::REGENERATE));
}

#[tokio::test]
async fn unsaved_edit_comes_back() {
    for is_open in [true, false] {
        let mut f = with_exchanges(1).await;
        f.type_text("draft");
        f.edit(0, "new");
        // Of the message as the store has it.
        let (session, message) = (f.open().id, f.open().messages[0].message.clone());
        let settings = f.app.settings().clone();
        // Not performed: the store fails.
        let effects = f.app.update(Message::Chat(Action::SaveEdit));
        assert!(!effects.is_empty() && f.is_replying());
        assert_eq!(f.texts(), ["new"]);
        if !is_open {
            f.send(Message::SessionOpened(None));
        }
        let not_started = Event::NotStarted(session, "disk full".into());
        f.send(Message::ChatEvent(not_started));
        if !is_open {
            f.send(Message::SessionOpened(Some(session)));
        }
        f.loaded().await;
        assert_eq!(f.edited_text().as_deref(), Some("new"));
        assert_eq!(f.editor().unwrap().message, message.id);
        assert_eq!(f.texts(), ["q0", "a0"]);
        assert_eq!(f.open().composer.text(), "draft");
        assert!(f.app.chat().can_retry(f.open(), &settings));
    }
}

#[tokio::test]
async fn attachments_are_kept_unless_removed() {
    let mut f = Fixture::new(with_endpoints(&["a"]), async |store| {
        let mut message = user("look");
        for name in ["a.txt", "b.txt"] {
            let info = AttachmentInfo {
                file_name: name.into(),
                media_type: "text/plain".into(),
                kind: AttachmentKind::Text,
                source: None,
            };
            let source = AttachmentSource::Bytes(name.into());
            let attachment = store.add_attachment(source, info).await.unwrap();
            message.attachments.push(attachment.id);
        }
        add_session(store, vec![message, reply("nice")]).await;
    })
    .await;
    let attached = |f: &Fixture| f.open().messages[0].message.attachments.clone();
    let [a, b]: [AttachmentId; 2] = attached(&f).try_into().unwrap();
    f.edit(0, "new");
    f.take_effects();
    assert!(f.finds("a.txt") && f.finds("b.txt"));
    // The first one's.
    f.press_button("×");
    assert_eq!(f.take_effects(), [Effect::FocusEditor]);
    assert!(!f.finds("a.txt") && f.finds("b.txt"));
    assert_eq!(attached(&f), [a, b]);
    // An attachment is enough.
    f.act(Action::EditorInput(text_editor::Action::SelectAll));
    f.act(Action::EditorInput(text_editor::Action::Edit(
        text_editor::Edit::Delete,
    )));
    f.act(Action::SaveEdit);
    f.requested().await;
    assert_eq!(attached(&f), [b]);
    assert_eq!(f.open().messages[0].message.parts, []);
    f.finish_reply("a").await;
    f.assert_stored().await;
    let stored = f.store.list_attachments(f.open().id).await.unwrap();
    assert_eq!(stored.iter().map(|a| a.id).collect::<Vec<_>>(), [b]);
}

#[tokio::test]
async fn regenerate_replaces_the_reply() {
    let mut f = with_exchanges(2).await;
    for text in ["b", "c"] {
        let replaced = f.last().message.id;
        f.press_button(icons::REGENERATE);
        f.requested().await;
        assert_eq!(f.asked(), ["User: q0", "Assistant: a0", "User: q1"]);
        f.finish_reply(text).await;
        assert_ne!(f.last().message.id, replaced);
        assert_eq!(f.texts(), ["q0", "a0", "q1", text]);
        f.assert_stored().await;
    }
}

#[tokio::test]
async fn regenerate_uses_the_current_model() {
    let mut f = with_exchanges(1).await;
    f.act(Action::Pick(Pick::Model("a-2".into())));
    f.act(Action::Retry);
    f.requested().await;
    assert_eq!(f.request(0).model, "a-2");
}

#[tokio::test]
async fn regenerate_is_only_on_the_last_reply() {
    let stopped = || NewMessage {
        status: MessageStatus::Stopped,
        ..reply("par")
    };
    for (messages, expected) in [
        (vec![user("q"), reply("a")], true),
        (vec![user("q"), stopped()], true),
        (vec![user("q"), reply("a"), user("q")], false),
    ] {
        assert_eq!(
            with_messages(messages).await.finds(icons::REGENERATE),
            expected
        );
    }
    let f = with_exchanges(2).await;
    let mut ui = f.ui();
    let button = ui
        .find(icons::REGENERATE)
        .unwrap()
        .visible_bounds()
        .unwrap();
    let question = ui.find("q1").unwrap().visible_bounds().unwrap();
    assert!(button.y > question.y);
}

#[tokio::test]
async fn editor_opens_and_cancels() {
    let mut f = with_exchanges(1).await;
    f.take_effects();
    f.press_button(icons::EDIT);
    assert!(f.take_effects().contains(&Effect::FocusEditor));
    assert!(!f.finds(icons::EDIT));
    f.press_button("Cancel");
    assert_eq!(f.take_effects(), [Effect::FocusComposer]);
    assert!(f.finds(icons::EDIT));
    assert!(f.finds("q0"));
}

#[tokio::test]
async fn keys_in_the_editor() {
    let mut f = with_exchanges(1).await;
    f.act(Action::EditMessage(f.id_at(0)));
    let (messages, used) = f.press_in(EDITOR_ID, Named::Enter, Modifiers::empty());
    assert!(matches!(messages[..], [Message::Chat(Action::SaveEdit)]) && used);
    let (messages, _) = f.press_in(EDITOR_ID, Named::Enter, Modifiers::SHIFT);
    let [Message::Chat(input @ Action::EditorInput(_))] = &messages[..] else {
        panic!("{messages:?}");
    };
    f.act(input.clone());
    assert_eq!(f.edited_text().as_deref(), Some("q0\n"));
    let (messages, used) = f.press_in(EDITOR_ID, Named::Escape, Modifiers::empty());
    assert!(matches!(messages[..], [Message::Chat(Action::CancelEditByKey)]) && used);
}

#[tokio::test]
async fn editor_leaves_the_focus_to_titles() {
    let mut f = with_exchanges(1).await;
    let id = f.open().id;
    f.act(Action::EditMessage(f.id_at(0)));
    f.send(Message::Sidebar(sidebar::Action::StartRename(id)));
    f.take_effects();
    f.send(Message::SessionOpened(Some(id)));
    assert!(matches!(f.take_effects()[..], [Effect::Load(..)]));
}

/// Over a short editor the wheel scrolls the chat, over a long one its text.
#[tokio::test]
async fn wheel_over_the_editor() {
    for (text, scrolls_text) in [
        ("short".to_owned(), false),
        ("line\n".repeat(30), true),
        ("word ".repeat(400), true),
    ] {
        let mut f = with_messages(vec![user("q"), reply(&"line\n\n".repeat(200))]).await;
        f.edit(0, &text);
        let mut ui = f.ui();
        let field = ui.find(iced_test::selector::id(EDITOR_ID)).unwrap();
        ui.point_at(field.visible_bounds().unwrap().center());
        ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
            delta: iced::mouse::ScrollDelta::Pixels { x: 0.0, y: -50.0 },
        })]);
        let messages: Vec<_> = ui.into_messages().collect();
        let is_text = |m: &Message| {
            let Message::Chat(Action::EditorInput(action)) = m else {
                return false;
            };
            matches!(action, text_editor::Action::Scroll { .. })
        };
        assert_eq!(messages.iter().any(is_text), scrolls_text, "{messages:?}");
        let is_chat = |m: &Message| matches!(m, Message::ChatEvent(Event::Scrolled(_)));
        assert_eq!(messages.iter().any(is_chat), !scrolls_text);
    }
}

#[tokio::test]
async fn picking_a_model_keeps_the_focus_in_the_editor() {
    let mut f = with_exchanges(1).await;
    f.act(Action::EditMessage(f.id_at(0)));
    f.take_effects();
    f.act(Action::Pick(Pick::Model("a-2".into())));
    let effects = f.take_effects();
    assert!(effects.contains(&Effect::FocusEditor), "{effects:?}");
    assert!(!effects.contains(&Effect::FocusComposer), "{effects:?}");
}

#[test]
fn undo_with_a_backward_selection() {
    use text_editor::{Action, Edit, Motion};
    let mut content: text_editor::Content = text_editor::Content::new();
    for action in [
        Action::Edit(Edit::Insert('a')),
        Action::Edit(Edit::Insert('b')),
        Action::Select(Motion::Home),
        Action::Edit(Edit::Undo),
        Action::Edit(Edit::Insert('c')),
    ] {
        content.perform(action);
    }
    assert_eq!(content.text().trim_end(), "ac");
}
