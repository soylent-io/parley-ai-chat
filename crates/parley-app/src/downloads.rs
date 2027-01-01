//! Saving parts of chats as files, and what the user is told about it.
//!
//! One [`Effect::Save`] does everything: it reads the chat, asks where to save or
//! takes the folder, and writes. Only a PDF that takes long reports in between.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::{fs, io};

use futures::StreamExt;
use futures::stream::BoxStream;
use iced::{Task, window};
use jiff::tz::TimeZone;
use parley_core::clock::{Clock, UnixMillis};
use parley_core::domain::{Attachment, Message as ChatMessage, MessageId, SessionId, shown_title};
use parley_core::endpoint::Endpoint;
use parley_core::export::{self, Format, Scope, SessionExport, Target};
use parley_core::settings::{SaveMode, Settings};
use parley_core::store::{Store, StoreError};
use parley_pdf::{PdfError, Progress};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::app;
use crate::services::Services;

/// Faster exports show no progress.
const PROGRESS_AFTER: Duration = Duration::from_millis(300);
/// Each one redraws the window.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// How long the user is told that a file was saved.
const NOTICE_TIME: Duration = Duration::from_secs(6);

/// What to save.
#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    Attachment(Box<Attachment>),
    Code {
        session: SessionId,
        language: Option<String>,
        code: String,
    },
    /// As Markdown.
    Message(SessionId, MessageId),
    /// With its prompt, as PDF.
    Reply(SessionId, MessageId),
    Session(SessionId, SessionFormat),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFormat {
    Markdown,
    Json,
    Pdf,
}

impl SessionFormat {
    pub const ALL: [Self; 3] = [Self::Markdown, Self::Json, Self::Pdf];

    fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Json => "json",
            Self::Pdf => "pdf",
        }
    }
}

impl SessionFormat {
    pub fn export_label(self) -> String {
        format!("Export as {self}")
    }
}

impl std::fmt::Display for SessionFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Markdown => "Markdown",
            Self::Json => "JSON",
            Self::Pdf => "PDF",
        })
    }
}

/// Saves it when clicked.
pub fn save_message(subject: Subject) -> app::Message {
    app::Message::Downloads(Message::Save(subject))
}

/// Identifies one save.
pub type JobId = u64;

#[derive(Debug, Clone)]
pub enum Message {
    Save(Subject),
    Progress(JobId, Progress),
    /// `None` if the user cancelled it; the error is for the user.
    Finished(JobId, Result<Option<Saved>, String>),
    Cancel(JobId),
    /// Show the saved file in the file manager.
    Reveal(JobId),
    NotRevealed(JobId),
    /// Stop telling how it went.
    Hide(JobId),
    /// It was shown long enough, if it is a success.
    Expired(JobId),
    ModeChanged(SaveMode),
    PickFolder,
    FolderPicked(Option<PathBuf>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Save(JobId, Subject),
    /// After [`NOTICE_TIME`].
    HideLater(JobId),
    Reveal(JobId, PathBuf),
    PickFolder,
}

/// Stops a save that is not writing its file yet.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub path: PathBuf,
    /// The user chose the place.
    pub was_asked: bool,
    /// Of a PDF.
    pub has_missing_characters: bool,
}

/// What the user is told about a save.
#[derive(Debug)]
pub enum Status {
    Running {
        cancel: CancelFlag,
        /// Of a PDF export that takes long.
        progress: Option<Progress>,
    },
    Saved(Saved),
    Failed(String),
}

pub struct Downloads {
    clock: Arc<dyn Clock>,
    time_zone: fn() -> TimeZone,
    /// Used until the user chooses one.
    default_folder: PathBuf,
    last_job: JobId,
    /// In the order they were started.
    jobs: BTreeMap<JobId, Status>,
}

impl Downloads {
    pub fn new(
        clock: Arc<dyn Clock>,
        time_zone: fn() -> TimeZone,
        default_folder: PathBuf,
    ) -> Self {
        Self {
            clock,
            time_zone,
            default_folder,
            last_job: 0,
            jobs: BTreeMap::new(),
        }
    }

    pub fn jobs(&self) -> impl Iterator<Item = (JobId, &Status)> {
        self.jobs.iter().map(|(&id, status)| (id, status))
    }

    pub fn folder<'a>(&'a self, settings: &'a Settings) -> &'a Path {
        let chosen = settings.downloads.folder.as_deref();
        chosen.unwrap_or(&self.default_folder)
    }

    /// The first progress of a save: its notice appears.
    pub fn adds_notice(&self, message: &Message) -> bool {
        let Message::Progress(job, _) = message else {
            return false;
        };
        let status = self.jobs.get(job);
        matches!(status, Some(Status::Running { progress: None, .. }))
    }

    pub fn update(&mut self, message: Message, settings: &mut Settings) -> Vec<Effect> {
        match message {
            Message::Save(subject) => {
                self.last_job += 1;
                let status = Status::Running {
                    cancel: CancelFlag::default(),
                    progress: None,
                };
                self.jobs.insert(self.last_job, status);
                vec![Effect::Save(self.last_job, subject)]
            }
            Message::Progress(job, now) => {
                if let Some(Status::Running { cancel, progress }) = self.jobs.get_mut(&job)
                    && !cancel.is_set()
                {
                    *progress = Some(now);
                }
                vec![]
            }
            Message::Finished(job, result) => self.finished(job, result, settings),
            Message::Cancel(job) => {
                if let Some(Status::Running { cancel, progress }) = self.jobs.get_mut(&job) {
                    cancel.set();
                    *progress = None;
                }
                vec![]
            }
            Message::Reveal(job) => match self.jobs.get(&job) {
                Some(Status::Saved(saved)) => vec![Effect::Reveal(job, saved.path.clone())],
                _ => vec![],
            },
            Message::NotRevealed(job) => self.fail(job, "Cannot show the file.".into()),
            Message::Hide(job) => {
                self.jobs.remove(&job);
                vec![]
            }
            Message::Expired(job) => {
                if let Some(Status::Saved(_)) = self.jobs.get(&job) {
                    self.jobs.remove(&job);
                }
                vec![]
            }
            Message::ModeChanged(mode) => {
                settings.downloads.mode = mode;
                vec![]
            }
            Message::PickFolder => vec![Effect::PickFolder],
            Message::FolderPicked(folder) => {
                if folder.is_some() {
                    settings.downloads.folder = folder;
                }
                vec![]
            }
        }
    }

    fn finished(
        &mut self,
        job: JobId,
        result: Result<Option<Saved>, String>,
        settings: &mut Settings,
    ) -> Vec<Effect> {
        self.jobs.remove(&job);
        match result {
            Ok(None) => vec![],
            Ok(Some(saved)) => {
                if saved.was_asked {
                    settings.downloads.last_folder = saved.path.parent().map(Path::to_owned);
                }
                // The latest is enough.
                self.jobs
                    .retain(|_, status| !matches!(status, Status::Saved(_)));
                self.jobs.insert(job, Status::Saved(saved));
                vec![Effect::HideLater(job)]
            }
            Err(error) => self.fail(job, error),
        }
    }

    /// Stays until the user has seen it, or another fails.
    fn fail(&mut self, job: JobId, error: String) -> Vec<Effect> {
        self.jobs
            .retain(|_, status| !matches!(status, Status::Failed(_)));
        self.jobs.insert(job, Status::Failed(error));
        vec![]
    }

    pub fn is_saving(&self) -> bool {
        let mut jobs = self.jobs.values();
        jobs.any(|status| matches!(status, Status::Running { .. }))
    }

    /// What is not being written yet is given up.
    pub fn cancel_all(&self) {
        for status in self.jobs.values() {
            if let Status::Running { cancel, .. } = status {
                cancel.set();
            }
        }
    }

    /// Without a window there are no dialogs.
    pub fn perform(
        &self,
        effect: Effect,
        store: &Store,
        services: &Services,
        settings: &Settings,
        window: Option<window::Id>,
    ) -> Task<Message> {
        match effect {
            Effect::Save(job, subject) => {
                let source = Source {
                    store: store.clone(),
                    endpoints: settings.endpoints.clone(),
                    exported_at: self.clock.now(),
                    time_zone: (self.time_zone)(),
                };
                let place = Place {
                    mode: settings.downloads.mode,
                    folder: self.folder(settings).to_owned(),
                    last_folder: settings.downloads.last_folder.clone(),
                    window,
                };
                let cancel = match self.jobs.get(&job) {
                    Some(Status::Running { cancel, .. }) => cancel.clone(),
                    _ => return Task::none(),
                };
                let job = Job { id: job, cancel };
                save(job, subject, source, place, services.clone())
            }
            Effect::HideLater(job) => Task::perform(tokio::time::sleep(NOTICE_TIME), move |()| {
                Message::Expired(job)
            }),
            Effect::Reveal(job, path) => {
                let services = services.clone();
                let reveal = async move { services.reveal(path).await };
                Task::future(reveal).then(move |is_shown| {
                    if is_shown {
                        Task::none()
                    } else {
                        Task::done(Message::NotRevealed(job))
                    }
                })
            }
            Effect::PickFolder => {
                let Some(window) = window else {
                    return Task::none();
                };
                let dialogs = services.dialogs.clone();
                let folder = self.folder(settings).to_owned();
                window::run(window, move |window| {
                    dialogs.pick_folder("Save files to", &folder, &window)
                })
                .then(Task::future)
                .map(Message::FolderPicked)
            }
        }
    }
}

#[derive(Clone)]
struct Job {
    id: JobId,
    cancel: CancelFlag,
}

/// Where files go.
struct Place {
    mode: SaveMode,
    folder: PathBuf,
    last_folder: Option<PathBuf>,
    window: Option<window::Id>,
}

/// Where the content comes from.
struct Source {
    store: Store,
    endpoints: Vec<Endpoint>,
    exported_at: UnixMillis,
    time_zone: TimeZone,
}

/// A file before it is known where it goes.
struct File {
    name: String,
    content: Content,
}

enum Content {
    Text(String),
    /// The same as this stored attachment.
    Attachment(Attachment),
    Session(Box<SessionExport>, Format),
    Pdf(Box<SessionExport>, Scope),
}

fn save(
    job: Job,
    subject: Subject,
    source: Source,
    place: Place,
    services: Services,
) -> Task<Message> {
    let store = source.store.clone();
    let mode = place.mode;
    let place = Arc::new(place);
    Task::future(source.file(subject)).then(move |file| {
        let file = match file {
            Ok(file) => file,
            Err(error) => {
                let error = format!("Could not read the chat: {error}");
                return Task::done(Message::Finished(job.id, Err(error)));
            }
        };
        let target = match mode {
            SaveMode::Ask => ask(file, &place, &services),
            SaveMode::Folder => {
                let target = Target::In(place.folder.clone(), file.name);
                Task::done((file.content, Some(target)))
            }
        };
        let (job, store, services) = (job.clone(), store.clone(), services.clone());
        target.then(move |(content, target)| match target {
            Some(target) => {
                let (job, store, services) = (job.clone(), store.clone(), services.clone());
                Task::stream(write(job, content, target, store, services))
            }
            None => Task::done(Message::Finished(job.id, Ok(None))),
        })
    })
}

/// Lets the user choose the place.
fn ask(file: File, place: &Arc<Place>, services: &Services) -> Task<(Content, Option<Target>)> {
    let Some(window) = place.window else {
        return Task::done((file.content, None));
    };
    let (place, dialogs) = (place.clone(), services.dialogs.clone());
    let start = tokio::task::spawn_blocking(move || {
        let last = place.last_folder.clone().filter(|folder| folder.is_dir());
        last.unwrap_or_else(|| place.folder.clone())
    });
    let start = async move { (start.await.unwrap_or_default(), file) };
    Task::future(start)
        .then(move |(folder, file)| {
            let dialogs = dialogs.clone();
            window::run(window, move |window| {
                let path = dialogs.save_file("Save as", &folder, &file.name, &window);
                async move { (file.content, path.await.map(Target::File)) }
            })
        })
        .then(Task::future)
}

impl Source {
    async fn file(self, subject: Subject) -> Result<File, StoreError> {
        Ok(match subject {
            Subject::Attachment(attachment) => File {
                name: export::attachment_name(&attachment),
                content: Content::Attachment(*attachment),
            },
            Subject::Code {
                session,
                language,
                code,
            } => {
                let session = self.store.session(session).await?;
                let title = shown_title(session.title.as_deref());
                File {
                    name: export::code_file_name(title, language.as_deref()),
                    content: Content::Text(code),
                }
            }
            Subject::Message(session, id) => {
                let export = self.export(session).await?;
                let message = find(&export, id)?;
                let attachments = export.attachments_of(message);
                File {
                    name: message_name(&export, message, "md"),
                    content: Content::Text(export::message_markdown(message, attachments)),
                }
            }
            Subject::Reply(session, id) => {
                let export = self.export(session).await?;
                File {
                    name: message_name(&export, find(&export, id)?, "pdf"),
                    content: Content::Pdf(Box::new(export), Scope::Reply(id)),
                }
            }
            Subject::Session(session, format) => {
                let export = self.export(session).await?;
                let name = export::file_name(export.title(), format.extension());
                let export = Box::new(export);
                let content = match format {
                    SessionFormat::Markdown => Content::Session(export, Format::Markdown),
                    SessionFormat::Json => Content::Session(export, Format::Json),
                    SessionFormat::Pdf => Content::Pdf(export, Scope::Session),
                };
                File { name, content }
            }
        })
    }

    async fn export(self, id: SessionId) -> Result<SessionExport, StoreError> {
        SessionExport::load(
            &self.store,
            id,
            &self.endpoints,
            self.exported_at,
            self.time_zone,
        )
        .await
    }
}

fn find(export: &SessionExport, id: MessageId) -> Result<&ChatMessage, StoreError> {
    let message = export.messages.iter().find(|message| message.id == id);
    message.ok_or(StoreError::NotFound)
}

fn message_name(export: &SessionExport, message: &ChatMessage, extension: &str) -> String {
    export::message_file_name(export.title(), message, &export.time_zone, extension)
}

/// Ends with [`Message::Finished`].
fn write(
    job: Job,
    content: Content,
    target: Target,
    store: Store,
    services: Services,
) -> BoxStream<'static, Message> {
    let was_asked = matches!(target, Target::File(_));
    let Job { id, cancel } = job;
    let (progress, mut progressed) = watch::channel(None);
    let work = tokio::task::spawn_blocking(move || {
        let mut has_missing_characters = false;
        let save = |write: &dyn Fn() -> io::Result<PathBuf>| {
            // Quit waits for this, but not for a PDF being made.
            let _writing = services.writing();
            (!cancel.is_set()).then(write)
        };
        let path = match content {
            Content::Text(text) => save(&|| export::write_file(&target, text.as_bytes())),
            Content::Attachment(file) => save(&|| {
                let file = fs::File::open(store.attachment_path(&file))?;
                export::write_file(&target, file)
            }),
            Content::Session(export, format) => save(&|| {
                let source = |file: &Attachment| store.attachment_path(file);
                export::write_session(&target, &export, format, source)
            }),
            Content::Pdf(export, scope) => {
                let locale = sys_locale::get_locale().unwrap_or_default();
                let paper = export::paper_for_locale(&locale);
                let document = export::pdf_document(&export, scope, paper);
                let read = |file: &Attachment| fs::read(store.attachment_path(file)).ok();
                let report = |now| _ = progress.send(Some(now));
                // The search for fonts and the images take time before the first.
                let total = document.entries.len();
                report(Progress::Messages { done: 0, total });
                let pdf = match services.pdf.render(document, &read, &cancel.0, &report) {
                    Ok(pdf) => pdf,
                    Err(PdfError::Cancelled) => return Ok(None),
                    Err(error) => return Err(error.to_string()),
                };
                has_missing_characters = pdf.has_missing_characters;
                save(&|| export::write_unless(&cancel.0, &target, pdf.bytes.as_slice()))
            }
        };
        match path {
            None => Ok(None),
            Some(Err(_)) if cancel.is_set() => Ok(None),
            Some(Ok(path)) => Ok(Some(Saved {
                path,
                was_asked,
                has_missing_characters,
            })),
            // Without the path: the user knows it, and it is long.
            Some(Err(error)) => Err(format!("Could not save the file: {error}")),
        }
    });
    let events = async_stream::stream! {
        let mut show_from = Instant::now() + PROGRESS_AFTER;
        tokio::pin!(work);
        loop {
            let next = async {
                tokio::time::sleep_until(show_from).await;
                if progressed.changed().await.is_err() {
                    // Only the end is left.
                    std::future::pending::<()>().await;
                }
                *progressed.borrow_and_update()
            };
            tokio::select! {
                result = &mut work => {
                    let result = result.unwrap_or_else(|error| Err(error.to_string()));
                    yield Message::Finished(id, result);
                    break;
                }
                Some(progress) = next => {
                    yield Message::Progress(id, progress);
                    show_from = Instant::now() + PROGRESS_INTERVAL;
                }
            }
        }
    };
    events.boxed()
}
