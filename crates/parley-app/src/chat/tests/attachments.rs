//! Files from the picker, the clipboard and dropped ones, to the request and the
//! history.

use std::fs;
use std::path::Path;

use iced::keyboard::{Key, Modifiers};
use parley_core::Redacted;
use parley_core::attachment::{Data, Item, MAX_COUNT};
use parley_core::domain::AttachmentKind;
use parley_core::llm::Part;
use parley_core::samples::png;
use parley_platform::clipboard::Clip;

use super::*;

impl Fixture {
    /// A file to attach.
    fn file(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::write(&path, contents).unwrap();
        path
    }

    fn drop_file(&mut self, path: &Path) {
        self.send(Message::Drag(self.window, Action::Drop(path.to_owned())));
    }

    async fn read(&mut self) {
        self.until(|f| all_stored(&f.open().chips)).await;
    }

    pub async fn attach(&mut self, name: &str, contents: impl AsRef<[u8]>) {
        let path = self.file(name, contents);
        self.drop_file(&path);
        self.read().await;
    }

    async fn paste(&mut self, clip: Option<Clip>) {
        *self.clipboard.clip.lock().unwrap() = clip;
        self.act(Action::Paste);
        self.until(|f| f.open().pastes == 0).await;
        self.read().await;
    }

    pub fn chips(&self) -> Vec<&str> {
        let chips = self.open().chips.iter();
        chips.map(|chip| chip.name.as_str()).collect()
    }

    pub fn accept(&self, images: bool, pdf: bool) {
        *self.provider.unlisted.lock().unwrap() = Capabilities {
            images,
            pdf,
            ..Capabilities::default()
        };
    }

    /// In the attachment directory, without temporary ones.
    fn stored_files(&self) -> usize {
        fs::read_dir(self.dir.path().join("attachments")).map_or(0, Iterator::count)
    }

    fn thumbnails(&self) -> usize {
        let files = self.open().files.values();
        files
            .filter(|file| matches!(file.thumbnail, Thumbnail::Ready(_)))
            .count()
    }
}

#[tokio::test]
async fn picked_files_become_chips() {
    let mut f = Fixture::chat().await;
    let files = vec![f.file("a.png", png(4, 4)), f.file("b.txt", "text")];
    *f.dialogs.files.lock().unwrap() = files;
    let clicked = f.click(icons::ATTACH);
    assert!(matches!(clicked[..], [Message::Chat(Action::PickFiles)]));
    f.act(Action::PickFiles);
    f.until(|f| f.open().chips.len() == 2).await;
    assert!(f.finds("Reading…"));
    f.read().await;
    for text in ["a.png", "IMG", "b.txt", "TXT", "4 B"] {
        assert!(f.finds(text), "{text}");
    }
    assert_eq!(f.stored_files(), 2);
}

#[tokio::test]
async fn cancelled_picker_changes_nothing() {
    let mut f = Fixture::chat().await;
    f.take_effects();
    f.act(Action::PickFiles);
    f.until(|f| f.effects.contains(&Effect::FocusComposer))
        .await;
    assert!(f.open().chips.is_empty() && f.open().error.is_none());
}

#[tokio::test]
async fn dragged_files() {
    use iced::window::Event as WindowEvent;
    let mut f = Fixture::chat().await;
    let path = f.file("a.txt", "text");
    let window = f.window;
    let send = |f: &mut Fixture, id, event| {
        let ignored = iced::event::Status::Ignored;
        f.send(app::on_event(iced::Event::Window(event), ignored, id).unwrap());
    };
    let overlay = "Drop files to attach";
    send(&mut f, window, WindowEvent::FileHovered(path.clone()));
    assert!(f.finds(overlay));
    send(&mut f, window, WindowEvent::FilesHoveredLeft);
    assert!(!f.finds(overlay));
    send(&mut f, window, WindowEvent::FileHovered(path.clone()));
    send(&mut f, window, WindowEvent::FileDropped(path.clone()));
    assert!(!f.finds(overlay));
    f.read().await;
    assert_eq!(f.chips(), ["a.txt"]);

    // Not over the chat.
    let other = window::Id::unique();
    send(&mut f, other, WindowEvent::FileHovered(path.clone()));
    assert!(!f.app.chat().is_drop_target);
    send(&mut f, other, WindowEvent::FileDropped(path.clone()));
    assert_eq!(f.chips(), ["a.txt"]);
    let delete = sidebar::Action::Delete(f.open().id);
    f.send(Message::Sidebar(delete));
    send(&mut f, window, WindowEvent::FileHovered(path.clone()));
    assert!(!f.app.chat().is_drop_target);
    send(&mut f, window, WindowEvent::FileDropped(path.clone()));
    f.send(Message::DialogChoice(Choice::Cancel));
    assert_eq!(f.chips(), ["a.txt"]);
    // No chat to attach to.
    f.send(Message::SessionOpened(None));
    send(&mut f, window, WindowEvent::FileHovered(path.clone()));
    send(&mut f, window, WindowEvent::FileDropped(path));
    assert!(f.app.chat().open_chat().is_none());
}

#[tokio::test]
async fn paste_prefers_files_then_images_then_text() {
    let mut f = Fixture::chat().await;
    f.copied_text = Some("copied".into());
    let path = f.file("a.txt", "text");
    f.paste(Some(Clip::Files(vec![path]))).await;
    f.paste(Some(Clip::Image(Redacted::new(png(4, 4))))).await;
    assert_eq!(f.open().composer.text(), "");
    let [file, image] = &f.chips()[..] else {
        panic!("{:?}", f.chips());
    };
    assert_eq!(*file, "a.txt");
    let time = image.strip_prefix("pasted-image-").unwrap();
    let time = time.strip_suffix(".png").unwrap();
    assert_eq!(time.len(), "20260131-235959".len(), "{time}");

    f.paste(None).await;
    assert_eq!(f.open().composer.text(), "copied");
    assert_eq!(f.chips().len(), 2);
}

#[tokio::test]
async fn empty_paste_keeps_the_selection() {
    let mut f = Fixture::chat().await;
    f.type_text("Hello");
    f.act(Action::Edit(text_editor::Action::SelectAll));
    f.paste(None).await;
    assert_eq!(f.open().composer.text(), "Hello");
}

#[tokio::test]
async fn enter_waits_for_pasted_text() {
    let mut f = Fixture::chat().await;
    f.copied_text = Some("copied".into());
    f.act(Action::Paste);
    f.act(Action::Send);
    f.requested().await;
    assert_eq!(f.texts(), ["copied", ""]);
}

#[test]
fn pasted_bytes_are_not_logged() {
    let bytes = vec![123, 45];
    // As a whole: a random session id may contain "123".
    let logged = format!("{bytes:?}");
    let image = Source::Item(Box::new(Item {
        file_name: "a.png".into(),
        media_type: None,
        data: Data::Bytes(bytes),
        source: None,
    }));
    let message = Message::ChatEvent(Event::Pasted(
        SessionId::generate(),
        Pasted::Attachments(vec![image]),
    ));
    assert!(!format!("{message:?}").contains(&logged));
}

#[tokio::test]
async fn unusable_files_are_explained() {
    let mut f = Fixture::chat().await;
    let zip = f.file("a.zip", b"PK\x03\x04\0\0");
    let missing = f.dir.path().join("missing.txt");
    f.drop_file(&zip);
    f.drop_file(&missing);
    f.read().await;
    assert_eq!(f.chips(), [""; 0]);
    let error = f.open().error.clone().unwrap();
    let mut lines: Vec<_> = error.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines[0],
        "a.zip: Parley can attach images, PDFs and text files."
    );
    assert!(lines[1].starts_with("missing.txt: "), "{error}");
    // The next try starts anew.
    f.attach("a.txt", "text").await;
    assert_eq!(f.open().error, None);
}

#[tokio::test]
async fn count_is_limited() {
    let mut f = Fixture::chat().await;
    let paths = (0..=MAX_COUNT).map(|i| f.file(&format!("{i}.txt"), format!("{i}")));
    let paths: Vec<_> = paths.collect();
    let id = f.open().id;
    f.send(Message::ChatEvent(Event::Picked(id, paths)));
    f.read().await;
    assert_eq!(f.chips().len(), MAX_COUNT);
    let error = f.open().error.as_deref();
    assert_eq!(error, Some("A message can have at most 20 attachments."));
}

#[tokio::test]
async fn total_size_is_limited() {
    let mut f = Fixture::chat().await;
    let pdf = |fill| {
        let mut bytes = vec![fill; 20_000_000];
        bytes[..5].copy_from_slice(b"%PDF-");
        bytes
    };
    f.attach("a.pdf", pdf(b'a')).await;
    f.attach("b.pdf", pdf(b'b')).await;
    assert_eq!(f.chips(), ["a.pdf"]);
    let error = f.open().error.clone().unwrap();
    assert_eq!(
        error,
        "b.pdf: The attachments of a message can have at most 30 MB together."
    );
    f.until(|f| f.stored_files() == 1).await;
}

#[tokio::test]
async fn removed_chips_are_not_sent_or_kept() {
    let mut f = Fixture::chat().await;
    f.attach("a.txt", "a").await;
    f.attach("b.txt", "b").await;
    let clicked = f.click("×");
    let [Message::Chat(Action::RemoveChip(chip))] = clicked[..] else {
        panic!("{clicked:?}");
    };
    f.act(Action::RemoveChip(chip));
    // One is removed while it is read.
    let path = f.file("c.txt", "c");
    f.drop_file(&path);
    let chip = f.open().chips[1].id;
    f.act(Action::RemoveChip(chip));
    f.ask("Hello").await;
    f.until(|f| {
        let discarded = |effect: &&Effect| matches!(effect, Effect::Discard(_));
        f.effects.iter().filter(discarded).count() == 2
    })
    .await;
    f.until(|f| f.stored_files() == 1).await;
    let stored = f.store.list_attachments(f.open().id).await.unwrap();
    let names: Vec<_> = stored.iter().map(|a| a.file_name.as_str()).collect();
    assert_eq!(names, ["b.txt"]);
}

#[tokio::test]
async fn attachments_are_sent_before_the_text() {
    let mut f = Fixture::chat().await;
    f.accept(true, false);
    f.attach("a.png", png(4, 4)).await;
    f.attach("b.txt", "text").await;
    f.ask("Look").await;
    assert_eq!(f.chips(), [""; 0]);
    let parts = &f.request(0).messages[0].parts;
    let [
        Part::Attachment(image),
        Part::Attachment(text),
        Part::Text(typed),
    ] = &parts[..]
    else {
        panic!("{} parts", parts.len());
    };
    assert_eq!(image.media_type, "image/png");
    assert_eq!(&text.data.expose()[..], b"text");
    assert_eq!(typed, "Look");
    f.until(|f| f.thumbnails() == 1).await;
    f.assert_stored().await;
    assert!(f.finds("b.txt"));
    assert_eq!(f.open().notice, None);
}

#[tokio::test]
async fn attachments_need_no_text() {
    let mut f = Fixture::chat().await;
    let path = f.file("notes.txt", "text");
    f.drop_file(&path);
    // Not yet stored.
    f.act(Action::Send);
    assert!(!f.app.chat().is_replying(f.open().id));
    assert!(f.click(icons::SEND).is_empty());
    f.read().await;
    assert!(matches!(
        f.click(icons::SEND)[..],
        [Message::Chat(Action::Send)]
    ));
    f.act(Action::Send);
    f.requested().await;
    let parts = &f.request(0).messages[0].parts;
    assert!(matches!(parts[..], [Part::Attachment(_)]));
    f.until(|f| f.title() == Some("notes.txt")).await;
}

#[tokio::test]
async fn unsupported_attachments_block_the_message() {
    let mut f = Fixture::chat().await;
    f.attach("a.png", png(4, 4)).await;
    f.attach("b.pdf", "%PDF-1.7").await;
    f.type_text("Look");
    f.act(Action::Send);
    f.until(|f| f.open().error.is_some()).await;
    let error = f.open().error.clone().unwrap();
    assert!(
        error.contains("a-1 does not accept images: a.png."),
        "{error}"
    );
    assert!(
        error.contains("a-1 does not accept PDFs: b.pdf."),
        "{error}"
    );
    assert!(f.finds(&error));
    assert_eq!(f.open().composer.text(), "Look");
    assert_eq!(f.chips(), ["a.png", "b.pdf"]);
    assert!(f.texts().is_empty() && f.provider.sent.lock().unwrap().is_empty());
    f.assert_stored().await;

    // Without them it works.
    for chip in f.open().chips.clone() {
        f.act(Action::RemoveChip(chip.id));
    }
    assert_eq!(f.open().error, None);
    f.loaded().await;
    f.act(Action::Send);
    f.requested().await;
    assert_eq!(f.texts(), ["Look", ""]);
}

#[tokio::test]
async fn earlier_attachments_are_left_out() {
    let mut f = Fixture::chat().await;
    f.accept(true, true);
    f.attach("a.png", png(4, 4)).await;
    f.ask("Look").await;
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    f.accept(false, false);
    f.ask("And?").await;
    let note = "[Attachment \"a.png\" omitted: model does not accept images]";
    let parts = &f.request(1).messages[0].parts;
    assert_eq!(parts[0], Part::Text(note.into()));
    let notice = "Earlier attachments were left out. a-1 does not accept images: a.png.";
    f.until(|f| f.open().notice.is_some()).await;
    assert!(f.finds(notice));
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    f.type_text("Next");
    f.act(Action::Send);
    assert_eq!(f.open().notice, None);
}

/// The provider may have to be asked before the message is stored.
#[tokio::test]
async fn chat_changes_while_the_model_is_checked() {
    let (mut f, session) = with_history().await;
    f.accept(true, false);
    let id = f.open().messages[0].message.id;
    f.act(Action::EditMessage(id));
    f.act(Action::EditorInput(text_editor::Action::SelectAll));
    f.act(Action::EditorInput(text_editor::Action::Edit(
        text_editor::Edit::Insert('x'),
    )));
    // Not performed: the check does not end.
    let effects = f.app.update(Message::Chat(Action::SaveEdit));
    let app::Effect::Chat(Effect::Start(_, turn, Some(_))) = &effects[0] else {
        panic!("{effects:?}");
    };
    f.send(Message::SessionOpened(Some(session)));
    f.loaded().await;
    assert_eq!(f.texts(), ["x"]);

    // Stored while the chat is loaded again.
    f.app.update(Message::SessionOpened(Some(session)));
    let begun = f.store.begin_turn(session, (**turn).clone()).await.unwrap();
    f.send(Message::ChatEvent(Event::Started(session, Box::new(begun))));
    f.loaded().await;
    assert_eq!(f.texts(), ["x", ""]);
}

/// The fake provider accepts no images.
#[tokio::test]
async fn refused_edit_comes_back() {
    let (mut f, _) = with_history().await;
    let id = f.open().messages[0].message.id;
    f.act(Action::EditMessage(id));
    f.act(Action::EditorInput(text_editor::Action::Edit(
        text_editor::Edit::Insert('!'),
    )));
    f.act(Action::SaveEdit);
    f.until(|f| f.open().error.is_some()).await;
    f.loaded().await;
    let editor = f.app.chat().editor(f.open()).unwrap();
    assert_eq!((editor.message, editor.text.text()), (id, "Look!".into()));
    assert_eq!(editor.attachments.len(), 2);
    assert_eq!(f.texts(), ["Look"]);
    f.assert_stored().await;
}

#[tokio::test]
async fn deleted_chat_leaves_no_files_being_sent() {
    let mut f = Fixture::chat().await;
    f.attach("a.pdf", "%PDF-1.7").await;
    let session = f.open().id;
    // Not performed: the check does not end.
    let effects = f.app.update(Message::Chat(Action::Send));
    assert!(matches!(
        effects[0],
        app::Effect::Chat(Effect::Start(_, _, Some(_)))
    ));
    f.send(Message::Sidebar(sidebar::Action::ConfirmDelete(session)));
    f.until(|f| f.stored_files() == 0).await;
}

#[tokio::test]
async fn reloading_clears_the_error() {
    let mut f = Fixture::chat().await;
    let session = f.open().id;
    f.send(Message::ChatEvent(Event::Failed(session, "failed".into())));
    f.send(Message::SessionOpened(Some(session)));
    f.loaded().await;
    assert_eq!(f.open().error, None);
}

#[tokio::test]
async fn unsent_attachments_come_back() {
    for is_open in [true, false] {
        let mut f = Fixture::chat().await;
        f.attach("a.txt", "a").await;
        f.act(Action::Send);
        let newer = f.file("b.txt", "b");
        f.drop_file(&newer);
        let session = f.open().id;
        if !is_open {
            f.send(Message::SessionOpened(None));
        }
        let not_started = Event::NotStarted(session, "disk full".into());
        f.send(Message::ChatEvent(not_started));
        if !is_open {
            f.send(Message::SessionOpened(Some(session)));
        }
        assert_eq!(f.chips(), ["a.txt", "b.txt"]);
        assert_eq!(f.open().error.as_deref(), Some("disk full"));
    }
}

#[tokio::test]
async fn chips_stay_with_their_session() {
    let mut f = Fixture::new(with_endpoints(&["a"]), async |store| {
        add_session(store, vec![user("one")]).await;
        add_session(store, vec![user("two")]).await;
    })
    .await;
    let latest = f.open().id;
    let path = f.file("a.txt", "a");
    f.drop_file(&path);
    // Stored while another session is open.
    f.next_session().await;
    assert_eq!(f.chips(), [""; 0]);
    f.until(|f| {
        let draft = f.app.chat().drafts.get(&latest);
        draft.is_some_and(|draft| all_stored(&draft.unsent.chips))
    })
    .await;
    f.show(latest).await;
    assert_eq!(f.chips(), ["a.txt"]);
    // Loaded again, for example for new settings.
    f.send(Message::SessionOpened(Some(latest)));
    f.loaded().await;
    assert_eq!(f.chips(), ["a.txt"]);

    f.send(Message::Sidebar(sidebar::Action::ConfirmDelete(latest)));
    f.until(|f| f.stored_files() == 0).await;
}

/// A session with an image and a text file.
async fn with_history() -> (Fixture, SessionId) {
    let mut session = None;
    let f = Fixture::new(with_endpoints(&["a"]), async |store| {
        add_session(store, vec![user("other")]).await;
        let mut message = user("Look");
        for (name, bytes) in [("a.png", png(640, 320)), ("b.txt", b"text".to_vec())] {
            let pending = attachment::ingest_bytes(store, bytes, name.into(), None);
            message.attachments.push(pending.await.unwrap().id);
        }
        session = Some(add_session(store, vec![message]).await);
    })
    .await;
    (f, session.unwrap())
}

#[tokio::test]
async fn history_shows_thumbnails_and_files() {
    let (mut f, session) = with_history().await;
    assert_eq!(f.open().id, session);
    f.until(|f| f.thumbnails() == 1).await;
    assert!(f.finds("b.txt") && !f.finds("a.png"));
    let files = f.open().files.values();
    let image = files
        .filter(|file| file.attachment.kind == AttachmentKind::Image)
        .find_map(|file| match &file.thumbnail {
            Thumbnail::Ready(Handle::Rgba { width, height, .. }) => Some((*width, *height)),
            _ => None,
        });
    assert_eq!(image, Some((320, 160)));

    // They are only kept for the open session.
    f.next_session().await;
    assert!(f.open().files.is_empty());
}

#[tokio::test]
async fn unreadable_image_is_shown_as_a_file() {
    let (mut f, _) = with_history().await;
    let id = *f
        .open()
        .files
        .iter()
        .find(|(_, file)| file.attachment.kind == AttachmentKind::Image)
        .unwrap()
        .0;
    let gone = Event::ImageLoaded(f.open().id, id, ImageSize::Thumbnail, None);
    f.send(Message::ChatEvent(gone));
    assert!(f.finds("a.png"));
}

#[tokio::test]
async fn preview_opens_and_closes() {
    let (mut f, _) = with_history().await;
    f.until(|f| f.thumbnails() == 1).await;
    // Beside the file.
    let mut ui = f.ui();
    let file = ui.find("b.txt").unwrap().visible_bounds().unwrap();
    ui.point_at(file.center() - iced::Vector::new(130.0, 0.0));
    ui.simulate(iced_test::simulator::click());
    let clicked: Vec<_> = ui.into_messages().collect();
    let [Message::Chat(open @ Action::OpenPreview(_))] = &clicked[..] else {
        panic!("{clicked:?}");
    };
    for by_key in [true, false] {
        f.act(open.clone());
        assert!(f.finds("a.png"));
        let width = |f: &Fixture| match preview_image(f) {
            Handle::Rgba { width, .. } => *width,
            _ => 0,
        };
        assert_eq!(width(&f), 320);
        f.until(|f| width(f) == 640).await;
        if by_key {
            f.send(Message::Shortcut(
                f.window,
                crate::shortcut::Shortcut::Escape,
            ));
        } else {
            for message in f.click("a.png") {
                f.send(message);
            }
        }
        assert!(f.open().preview.is_none());
    }
}

#[tokio::test]
async fn search_result_closes_the_preview() {
    let (mut f, session) = with_history().await;
    f.until(|f| f.thumbnails() == 1).await;
    let message = &f.open().messages[0].message;
    let (message, image) = (message.id, message.attachments[0]);
    f.act(Action::OpenPreview(image));
    assert!(f.open().preview.is_some());
    let search = sidebar::Action::SearchInput("bread".into());
    f.send(Message::Sidebar(search));
    assert_eq!(f.app.update(Message::MainUnused), [], "covered");
    f.send(Message::MatchOpened(session, Some(message)));
    assert!(f.open().preview.is_none() && f.open().is_highlighted(message));
}

#[tokio::test]
async fn paste_shortcut_reaches_the_chat() {
    let f = Fixture::chat().await;
    let key = Key::Character("v".into());
    let (messages, _) = f.press(key, Modifiers::COMMAND);
    assert!(
        matches!(messages[..], [Message::Chat(Action::Paste)]),
        "{messages:?}"
    );
}

#[tokio::test]
async fn field_keeps_the_focus_when_files_come_and_go() {
    use iced::mouse::Cursor;
    use iced_test::simulator::{click, typewrite};

    let mut f = Fixture::chat().await;
    let field = f.ui().find(iced_test::selector::id(COMPOSER_ID)).unwrap();
    let field = Cursor::Available(field.visible_bounds().unwrap().center());
    let mut screen = crate::testing::Screen::new().await;
    screen.show(&f.app, f.window, None, field, click());
    let mut types = |f: &Fixture| {
        let messages = screen.show(&f.app, f.window, None, Cursor::Unavailable, typewrite("a"));
        messages
            .iter()
            .any(|message| matches!(message, Message::Chat(Action::Edit(_))))
    };
    assert!(types(&f));
    f.attach("a.txt", "text").await;
    assert!(types(&f));
    let chip = f.open().chips[0].id;
    f.act(Action::RemoveChip(chip));
    assert!(types(&f));
    let failed = Event::Failed(f.open().id, "failed".into());
    f.send(Message::ChatEvent(failed));
    assert!(f.finds("failed") && types(&f));
}

fn preview_image(f: &Fixture) -> &Handle {
    match &f.open().preview.as_ref().unwrap().shown {
        Shown::Image(image) => image,
        other => panic!("{other:?}"),
    }
}
