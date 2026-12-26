//! Saving from the pane, the sidebar and the settings, to the files.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::Point;
use iced_test::selector::id;
use iced_test::simulator;
use parley_core::domain::Attachment;
use parley_core::export::PdfDocument;
use parley_core::samples::png;
use parley_core::settings::SaveMode;
use parley_pdf::{Pdf, PdfError, Progress};

use super::pane::with_messages;
use super::*;
use crate::downloads::{JobId, Message as Download, SessionFormat, Status, Subject};
use crate::services::PdfRenderer;
use crate::ui::style::STYLE;

/// Makes a "PDF" of the texts. Never reports progress, as while the real one searches for fonts.
#[derive(Default)]
pub struct FakeRenderer {
    /// Runs until it is cancelled or this is unset.
    is_slow: AtomicBool,
    fails: AtomicBool,
    misses_characters: AtomicBool,
}

impl PdfRenderer for FakeRenderer {
    fn render(
        &self,
        document: PdfDocument,
        _read: &(dyn Fn(&Attachment) -> Option<Vec<u8>> + Sync),
        cancelled: &AtomicBool,
        _progress: &(dyn Fn(Progress) + Sync),
    ) -> Result<Pdf, PdfError> {
        while self.is_slow.load(Ordering::Relaxed) {
            if cancelled.load(Ordering::Relaxed) {
                return Err(PdfError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if self.fails.load(Ordering::Relaxed) {
            return Err(PdfError::Failed);
        }
        Ok(Pdf {
            bytes: format!("{document:?}").into_bytes(),
            has_missing_characters: self.misses_characters.load(Ordering::Relaxed),
        })
    }
}

impl Fixture {
    /// Answers the save dialog.
    fn save_in(&self, name: &str) -> PathBuf {
        let folder = self.dir.path().join(name);
        fs::create_dir_all(&folder).unwrap();
        *self.dialogs.folder.lock().unwrap() = Some(folder.clone());
        folder
    }

    /// Clicks an entry of a menu.
    fn pick_entry(&mut self, menu: &'static str, index: u8) {
        let mut ui = self.ui();
        let button = ui.click(id(menu)).unwrap().visible_bounds().unwrap();
        let line = STYLE.small_text_size * 1.3 + 4.0;
        let y = button.y + button.height + line * (f32::from(index) + 0.5);
        let position = Point::new(button.center_x(), y);
        ui.point_at(position);
        let moved = iced::mouse::Event::CursorMoved { position };
        ui.simulate([iced::Event::Mouse(moved)]);
        ui.simulate(simulator::click());
        let messages: Vec<_> = ui.into_messages().collect();
        assert_eq!(messages.len(), 1, "{messages:?}");
        for message in messages {
            self.send(message);
        }
    }

    fn save(&mut self, subject: Subject) {
        self.send(Message::Downloads(Download::Save(subject)));
    }

    fn job(&self, is_wanted: impl Fn(&Status) -> bool) -> Option<(JobId, &Status)> {
        let mut jobs = self.app.downloads().jobs();
        jobs.find(|(_, status)| is_wanted(status))
    }

    /// Waits for the file.
    async fn saved(&mut self) -> PathBuf {
        let is_done = |status: &Status| !matches!(status, Status::Running { .. });
        self.until(|f| f.job(is_done).is_some()).await;
        let (job, status) = self.job(is_done).unwrap();
        let Status::Saved(saved) = status else {
            panic!("{status:?}");
        };
        let path = saved.path.clone();
        self.send(Message::Downloads(Download::Hide(job)));
        path
    }

    async fn failed(&mut self) -> String {
        let is_failed = |status: &Status| matches!(status, Status::Failed(_));
        self.until(|f| f.job(is_failed).is_some()).await;
        match self.job(is_failed) {
            Some((_, Status::Failed(error))) => error.clone(),
            _ => unreachable!(),
        }
    }

    fn is_idle(&self) -> bool {
        self.app.downloads().jobs().next().is_none()
    }

    fn shows_progress(&self) -> bool {
        self.finds("Exporting PDF… 0 / 1")
    }

    fn suggested(&self) -> (PathBuf, String) {
        self.dialogs.asked.lock().unwrap().clone().unwrap()
    }

    fn save_pdf(&mut self) {
        let session = self.open().id;
        self.save(Subject::Session(session, SessionFormat::Pdf));
    }
}

fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let name = |entry: fs::DirEntry| entry.file_name().into_string().unwrap();
    let mut names: Vec<_> = entries.map(|entry| name(entry.unwrap())).collect();
    names.sort();
    names
}

async fn titled(title: &str, messages: Vec<NewMessage>) -> Fixture {
    Fixture::new(with_endpoints(&["a"]), async |store| {
        let id = add_session(store, messages).await;
        store.rename_session(id, title.into()).await.unwrap();
    })
    .await
}

#[tokio::test]
async fn code_block() {
    let text = format!("Look:\n\n```python\n{CODE}\n```");
    let mut f = titled("Parser ideas", vec![reply(&text)]).await;
    let folder = f.save_in("a");
    f.press_button("Save");
    let path = f.saved().await;
    assert_eq!(f.suggested().1, "Parser ideas.py");
    assert_eq!(path, folder.join("Parser ideas.py"));
    assert_eq!(fs::read_to_string(path).unwrap(), format!("{CODE}\n"));
}

const CODE: &str = "def a():\n    pass";

#[tokio::test]
async fn attachment() {
    let mut f = Fixture::chat().await;
    f.accept(true, false);
    f.attach("a.txt", "text").await;
    f.attach("b.png", png(4, 4)).await;
    f.ask("Look").await;
    let folder = f.save_in("out");
    f.press_button("Save");
    let path = f.saved().await;
    assert_eq!(path, folder.join("a.txt"));
    assert_eq!(fs::read_to_string(path).unwrap(), "text");

    // From the preview.
    let files = f.open().files.values();
    let mut images = files.filter(|file| file.attachment.file_name == "b.png");
    let image = images.next().unwrap().attachment.clone();
    let stored = fs::read(f.store.attachment_path(&image)).unwrap();
    f.save(Subject::Attachment(Box::new(image)));
    let path = f.saved().await;
    assert_eq!(path, folder.join("b.png"));
    assert_eq!(fs::read(path).unwrap(), stored);
}

#[tokio::test]
async fn messages() {
    let mut f = titled("Two", vec![user("*Question*"), reply("**Answer**")]).await;
    f.save_in("out");
    f.press_button("Save as Markdown");
    let path = f.saved().await;
    assert_eq!(fs::read_to_string(&path).unwrap(), "*Question*\n");
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("Two - message "), "{name}");

    f.pick_entry(REPLY_MENU_ID, 0);
    let path = f.saved().await;
    assert_eq!(fs::read_to_string(&path).unwrap(), "**Answer**\n");
    assert_eq!(path.extension().unwrap(), "md");
}

#[tokio::test]
async fn reply_as_pdf() {
    let messages = vec![user("Before"), reply("Old"), user("Question"), reply("New")];
    let mut f = titled("Two", messages).await;
    f.save_in("out");
    let id = f.last().message.id;
    f.save(Subject::Reply(f.open().id, id));
    let pdf = fs::read_to_string(f.saved().await).unwrap();
    for (text, is_in) in [("Question", true), ("New", true), ("Old", false)] {
        assert_eq!(pdf.contains(text), is_in, "{text}");
    }
    f.pick_entry(REPLY_MENU_ID, 1);
    assert_eq!(f.saved().await.extension().unwrap(), "pdf");
}

#[tokio::test]
async fn a_streaming_reply_has_no_menu() {
    let mut f = Fixture::chat().await;
    f.ask("Hi").await;
    f.answer_text("Hello");
    f.until(|f| f.last().message.text() == "Hello").await;
    assert!(f.ui().find(id(REPLY_MENU_ID)).is_err());
    f.answer_done();
    f.until(|f| f.status() == &MessageStatus::Complete).await;
    assert!(f.ui().find(id(REPLY_MENU_ID)).is_ok());
}

#[tokio::test]
async fn session_from_the_header_and_the_sidebar() {
    let mut f = titled("Fix a/b: tests", vec![user("Question"), reply("Answer")]).await;
    let session = f.open().id;
    let labels = ["Export as Markdown", "Export as JSON", "Export as PDF"];
    for (index, label) in (0..).zip(labels) {
        let header = f.save_in(&format!("header{index}"));
        f.pick_entry(EXPORT_MENU_ID, index);
        f.saved().await;
        let sidebar = f.save_in(&format!("sidebar{index}"));
        f.send(Message::Sidebar(sidebar::Action::OpenMenu(session)));
        f.press_button(label);
        f.saved().await;

        let extension = ["md", "json", "pdf"][usize::from(index)];
        let name = format!("Fix a-b- tests.{extension}");
        for folder in [header, sidebar] {
            assert_eq!(names(&folder), [name.as_str()]);
            let text = fs::read_to_string(folder.join(&name)).unwrap();
            assert!(text.contains("Question") && text.contains("Answer"));
        }
    }
}

#[tokio::test]
async fn session_with_attachments() {
    let mut f = Fixture::chat().await;
    f.accept(true, false);
    f.attach("b.png", png(4, 4)).await;
    f.ask("Look").await;
    f.answer_done();
    let session = f.open().id;
    f.until(|f| !f.app.chat().is_replying(session)).await;
    f.store.rename_session(session, "T".into()).await.unwrap();
    let folder = f.save_in("out");
    f.save(Subject::Session(session, SessionFormat::Markdown));
    f.saved().await;
    assert_eq!(names(&folder), ["T.md", "T_files"]);
    let text = fs::read_to_string(folder.join("T.md")).unwrap();
    assert!(text.contains("![b.png](<T_files/b.png>)"), "{text}");
}

#[tokio::test]
async fn ask_mode_remembers_the_folder() {
    let mut f = with_messages(vec![user("Hi")]).await;
    let default = f.app.downloads().folder(f.app.settings()).to_owned();
    let first = f.save_in("projects");
    f.press_button("Save as Markdown");
    f.saved().await;
    // The Downloads folder at first.
    assert_eq!(f.suggested().0, default);
    f.press_button("Save as Markdown");
    f.saved().await;
    assert_eq!(f.suggested().0, first);
    // It is gone.
    fs::remove_dir_all(&first).unwrap();
    f.save_in("other");
    f.press_button("Save as Markdown");
    f.saved().await;
    assert_eq!(f.suggested().0, default);
}

#[tokio::test]
async fn a_cancelled_dialog_saves_nothing() {
    let mut f = with_messages(vec![user("Hi")]).await;
    f.press_button("Save as Markdown");
    f.until(Fixture::is_idle).await;
    assert!(f.dialogs.asked.lock().unwrap().is_some());
}

#[tokio::test]
async fn folder_mode_does_not_ask() {
    let mut f = titled("Main", vec![reply("```rust\nfn main() {}\n```")]).await;
    let folder = f.save_in("chosen");
    f.send(Message::OpenSettings);
    f.send(Message::Downloads(Download::ModeChanged(SaveMode::Folder)));
    f.press_button("Choose folder…");
    f.until(|f| f.app.settings().downloads.folder.is_some())
        .await;
    assert!(f.finds(&folder.to_string_lossy()));
    f.send(Message::CloseSettings);
    *f.dialogs.asked.lock().unwrap() = None;
    for name in ["Main.rs", "Main (1).rs"] {
        f.press_button("Save");
        assert_eq!(f.saved().await, folder.join(name));
    }
    assert!(f.dialogs.asked.lock().unwrap().is_none());
    assert_eq!(f.app.settings().downloads.last_folder, None);
}

#[tokio::test]
async fn saved_file_is_revealed() {
    let mut f = titled("A", vec![user("Hi")]).await;
    f.pdf.misses_characters.store(true, Ordering::Relaxed);
    let folder = f.save_in("out");
    f.save_pdf();
    f.until(|f| f.finds("Saved A.pdf")).await;
    assert!(f.finds("Some characters could not be shown; install a font for them."));
    let label = parley_platform::opener::reveal_label(parley_core::os::Os::current());
    f.press_button(label);
    let opener = f.opener.clone();
    f.until(|_| !opener.revealed.lock().unwrap().is_empty())
        .await;
    assert_eq!(*opener.revealed.lock().unwrap(), [folder.join("A.pdf")]);

    // The next one takes its place, whatever happens to the first.
    let first = f.app.downloads().jobs().next().unwrap().0;
    f.press_button("Save as Markdown");
    f.until(|f| !f.finds("Saved A.pdf")).await;
    f.send(Message::Downloads(Download::Hide(first)));
    assert_eq!(f.app.downloads().jobs().count(), 1);
    f.press_button("×");
    assert!(f.is_idle());
}

/// At the smallest size of the window.
#[tokio::test]
async fn export_leaves_room_for_the_model() {
    let f = titled("A", vec![user("Hi")]).await;
    let mut ui = iced_test::Simulator::with_size(
        iced::Settings::default(),
        crate::geometry::MIN_SIZE,
        f.app.view(f.window),
    );
    let mut bounds = |target: &str| ui.find(target).unwrap().visible_bounds().unwrap();
    let (parameters, refresh) = (bounds("Parameters"), bounds("Refresh"));
    assert!(parameters.x + parameters.width < crate::geometry::MIN_SIZE.width);
    assert!(parameters.height < 30.0 && refresh.height < 30.0);
    let menu = ui
        .find(id(EXPORT_MENU_ID))
        .unwrap()
        .visible_bounds()
        .unwrap();
    assert!(menu.y > parameters.y + parameters.height);
}

#[tokio::test]
async fn failed_reveal_stays_until_it_is_dismissed() {
    let mut f = titled("A", vec![user("Hi")]).await;
    f.save_in("out");
    f.save_pdf();
    f.until(|f| f.finds("Saved A.pdf")).await;
    let job = f.app.downloads().jobs().next().unwrap().0;
    f.send(Message::Downloads(Download::NotRevealed(job)));
    f.send(Message::Downloads(Download::Expired(job)));
    assert!(f.finds("Cannot show the file."));

    f.press_button("Save as Markdown");
    let is_saved = |status: &Status| matches!(status, Status::Saved(_));
    f.until(|f| f.job(is_saved).is_some()).await;
    let (saved, _) = f.job(is_saved).unwrap();
    f.send(Message::Downloads(Download::Expired(saved)));
    assert_eq!(f.app.downloads().jobs().count(), 1);
}

#[tokio::test]
async fn failure_stays_until_it_is_dismissed() {
    let mut f = titled("A", vec![user("Hi")]).await;
    // Not a folder.
    let file = f.dir.path().join("file");
    fs::write(&file, "").unwrap();
    *f.dialogs.folder.lock().unwrap() = Some(file);
    f.press_button("Save as Markdown");
    let error = f.failed().await;
    assert!(error.starts_with("Could not save the file: "), "{error}");
    assert_eq!(f.app.settings().downloads.last_folder, None);

    f.save_in("out");
    f.save_pdf();
    f.until(|f| f.finds("Saved A.pdf")).await;
    assert!(f.finds(&error));
    // The failure is the first.
    f.press_button("×");
    assert!(!f.finds(&error) && f.finds("Saved A.pdf"));
}

#[tokio::test]
async fn failed_pdf_leaves_no_file() {
    let mut f = titled("A", vec![user("Hi")]).await;
    f.pdf.fails.store(true, Ordering::Relaxed);
    let folder = f.save_in("out");
    f.save_pdf();
    assert_eq!(f.failed().await, "The PDF could not be typeset.");
    assert_eq!(names(&folder), [""; 0]);
}

#[tokio::test]
async fn slow_pdf_shows_progress() {
    let mut f = titled("A", vec![user("Hi")]).await;
    f.pdf.is_slow.store(true, Ordering::Relaxed);
    f.save_in("out");
    let start = std::time::Instant::now();
    f.save_pdf();
    f.until(Fixture::shows_progress).await;
    assert!(start.elapsed() >= Duration::from_millis(300));
    f.pdf.is_slow.store(false, Ordering::Relaxed);
    f.saved().await;
    assert!(f.is_idle());
}

#[tokio::test]
async fn cancelled_pdf_leaves_no_file() {
    for quits in [false, true] {
        let mut f = titled("A", vec![user("Hi")]).await;
        f.pdf.is_slow.store(true, Ordering::Relaxed);
        let folder = f.save_in("out");
        f.save_pdf();
        f.until(Fixture::shows_progress).await;
        if quits {
            f.send(Message::Quit);
        } else {
            f.press_button("Cancel");
            assert!(!f.shows_progress());
        }
        f.until(Fixture::is_idle).await;
        assert_eq!(names(&folder), [""; 0]);
    }
}

#[tokio::test]
async fn quit_waits_for_a_file_being_written() {
    let services = crate::services::Services::in_memory();
    let writer = services.clone();
    let (started, has_started) = tokio::sync::oneshot::channel();
    let (finish, wait) = std::sync::mpsc::channel::<()>();
    let write = tokio::task::spawn_blocking(move || {
        let _writing = writer.writing();
        let _ = started.send(());
        let _ = wait.recv();
    });
    has_started.await.unwrap();
    let early = services.clone().changes_finished();
    let early = tokio::time::timeout(Duration::from_millis(50), early).await;
    assert!(early.is_err());
    finish.send(()).unwrap();
    services.changes_finished().await;
    write.await.unwrap();
}
