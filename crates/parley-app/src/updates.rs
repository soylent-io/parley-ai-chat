//! App updates: when to check, what the user is told, and the steps from "Install and
//! restart" to quitting. The work is behind [`Updater`].
//!
//! [`Updates::update`] is pure and returns [`Effect`]s; [`Updates::perform`] runs them.

pub mod releases;
#[cfg(test)]
pub(crate) mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use futures::{SinkExt, Stream};
use iced::{Subscription, Task};
use parley_core::clock::{Clock, UnixMillis};
use parley_core::settings::Settings;
use parley_update::Offer;
use parley_update::install::{AfterQuit, InstallKind, Installed};

use crate::services::Services;

/// From the start of the app to the first automatic check.
const FIRST_CHECK: Duration = Duration::from_secs(30);
/// How often to look whether a check is due. Timers stand still while a laptop
/// sleeps, so this is not [`CHECK_EVERY`] itself.
const LOOK_EVERY: Duration = Duration::from_hours(1);
/// Between automatic checks: a day, less a little, as the tick after 24 hours comes
/// just before the last answer is a day old.
const CHECK_EVERY: Duration = Duration::from_mins(24 * 60 - 30);

/// A newer version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub offer: Offer,
    /// How this copy was installed.
    pub kind: InstallKind,
}

/// The answer to a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checked {
    Newer(Update),
    UpToDate,
    /// The package was upgraded; this is still the old program.
    Replaced,
    /// A development build, or one without an update key.
    Unavailable,
}

/// Errors are texts for the user.
pub trait Updater: Send + Sync {
    fn check(&self) -> BoxFuture<'static, Result<Checked, String>>;
    /// The verified installer; `progress` gets percents.
    fn download(
        &self,
        update: Update,
        progress: Box<dyn FnMut(u8) + Send>,
    ) -> BoxFuture<'static, Result<PathBuf, String>>;
    fn install(
        &self,
        kind: InstallKind,
        file: PathBuf,
    ) -> BoxFuture<'static, Result<Installed, String>>;
}

/// Why the app must not restart now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// A turn is under way in some chat, perhaps with a tool call.
    Reply,
    /// A file is being saved.
    Save,
    /// A sign-in waits for the browser, which could not bring the approval any more.
    SignIn,
    /// Something was written and not sent or saved. The user may decide to lose it.
    Unsent,
}

/// What the user is told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    // Of a check by hand:
    Checking,
    UpToDate,
    Replaced,
    Unavailable,
    CheckFailed(String),
    // Also in the chat pane:
    Offer(Update),
    /// With the percentage.
    Downloading(Update, u8),
    /// The installer is ready; [`Hold`] says what is in the way.
    Ready(Update, PathBuf),
    Installing(Update),
    /// Waits like [`Self::Ready`]: a reply may have started meanwhile.
    Installed(Update, AfterQuit),
    OpenedImage,
    Failed(Update, String),
}

impl Phase {
    /// An update is under way.
    fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Downloading(..) | Self::Ready(..) | Self::Installing(_) | Self::Installed(..)
        )
    }

    /// The answer to a check by hand, shown only where it was asked for.
    fn is_answer(&self) -> bool {
        matches!(
            self,
            Self::UpToDate | Self::Replaced | Self::Unavailable | Self::CheckFailed(_)
        )
    }
}

/// Identifies a download.
type JobId = u64;

#[derive(Debug, Clone)]
pub enum Message {
    /// Time to look whether a check is due.
    Tick,
    /// By hand.
    Check,
    Checked(Box<Result<Checked, String>>),
    Install,
    /// The release page.
    OpenPage,
    PageNotOpened,
    /// Also hides how an update went.
    Later,
    Skip,
    Cancel,
    /// Although something is not sent.
    RestartNow,
    Progress(JobId, u8),
    Downloaded(JobId, Result<PathBuf, String>),
    Installed(Result<Installed, String>),
    AutoCheckChanged(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Check,
    Download(JobId, Update),
    CancelDownload,
    Install(InstallKind, PathBuf),
    OpenPage(String),
}

/// What an update that waited goes on with.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    Install(InstallKind, PathBuf),
    /// Quit, then start this.
    Restart(AfterQuit),
}

pub struct Updates {
    /// `None`: this app does not update itself.
    updater: Option<Arc<dyn Updater>>,
    clock: Arc<dyn Clock>,
    phase: Phase,
    /// As of the last [`Self::proceed`].
    hold: Option<Hold>,
    /// The user decided to lose what is not sent.
    is_forced: bool,
    page_failed: bool,
    checking: bool,
    /// The last check that got an answer.
    checked: Option<UnixMillis>,
    last_job: JobId,
    download: Option<iced::task::Handle>,
}

impl Updates {
    pub fn new(updater: Option<Arc<dyn Updater>>, clock: Arc<dyn Clock>) -> Self {
        Self {
            updater,
            clock,
            phase: Phase::default(),
            hold: None,
            is_forced: false,
            page_failed: false,
            checking: false,
            checked: None,
            last_job: 0,
            download: None,
        }
    }

    pub fn is_offered(&self) -> bool {
        self.updater.is_some()
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn hold(&self) -> Option<Hold> {
        self.hold
    }

    /// The release page could not be opened.
    pub fn page_failed(&self) -> bool {
        self.page_failed
    }

    pub fn can_check(&self) -> bool {
        !self.phase.is_busy() && self.phase != Phase::Checking
    }

    /// The chat pane shows it.
    pub fn has_banner(&self) -> bool {
        !matches!(self.phase, Phase::Idle | Phase::Checking) && !self.phase.is_answer()
    }

    /// Changes whenever the banner comes, goes or may get another height.
    pub fn layout(&self) -> impl PartialEq + use<> {
        let phase = self
            .has_banner()
            .then(|| std::mem::discriminant(&self.phase));
        (phase, phase.and(self.hold), self.page_failed)
    }

    /// An automatic check is due. A clock set back does not delay it.
    fn is_due(&self) -> bool {
        self.checked.is_none_or(|last| {
            u64::try_from(self.clock.now() - last)
                .map_or(true, |passed| Duration::from_millis(passed) >= CHECK_EVERY)
        })
    }

    fn check(&mut self) -> Vec<Effect> {
        if std::mem::replace(&mut self.checking, true) {
            return vec![];
        }
        vec![Effect::Check]
    }

    /// May change `settings`; the caller saves them then.
    pub fn update(&mut self, message: Message, settings: &mut Settings) -> Vec<Effect> {
        if !self.is_offered() {
            return vec![];
        }
        if !matches!(message, Message::Tick | Message::Progress(..)) {
            self.page_failed = false;
        }
        match message {
            // A tick may be queued when checks are switched off.
            Message::Tick => {
                let is_busy = self.phase.is_busy();
                if settings.auto_update_check && !is_busy && self.is_due() {
                    return self.check();
                }
            }
            Message::Check => {
                if self.can_check() {
                    self.phase = Phase::Checking;
                    return self.check();
                }
            }
            Message::Checked(result) => self.on_checked(*result, settings),
            Message::Install => return self.install(),
            Message::OpenPage => {
                if let Phase::Offer(update) = &self.phase {
                    return vec![Effect::OpenPage(update.offer.notes_url.clone())];
                }
            }
            Message::PageNotOpened => self.page_failed = true,
            Message::Later => {
                if !self.phase.is_busy() {
                    self.phase = Phase::Idle;
                }
            }
            Message::Skip => {
                if let Phase::Offer(update) = &self.phase {
                    settings.skipped_version = Some(update.offer.version);
                    self.phase = Phase::Idle;
                }
            }
            Message::Cancel => return self.cancel(),
            Message::RestartNow => self.is_forced = self.hold == Some(Hold::Unsent),
            Message::Progress(job, percent) => {
                if let Phase::Downloading(_, shown) = &mut self.phase
                    && job == self.last_job
                {
                    *shown = percent;
                }
            }
            Message::Downloaded(job, file) => {
                if let Phase::Downloading(update, _) = &self.phase
                    && job == self.last_job
                {
                    let update = update.clone();
                    self.phase = match file {
                        Ok(file) => Phase::Ready(update, file),
                        Err(error) => Phase::Failed(update, error),
                    };
                }
            }
            Message::Installed(result) => {
                if let Phase::Installing(update) = &self.phase {
                    let update = update.clone();
                    self.phase = match result {
                        Ok(Installed::Quit(after_quit)) => Phase::Installed(update, after_quit),
                        Ok(Installed::OpenedImage) => Phase::OpenedImage,
                        Err(error) => Phase::Failed(update, error),
                    };
                }
            }
            Message::AutoCheckChanged(is_on) => settings.auto_update_check = is_on,
        }
        vec![]
    }

    /// The cause of an error was logged where it happened.
    fn on_checked(&mut self, result: Result<Checked, String>, settings: &Settings) {
        self.checking = false;
        let by_hand = self.phase == Phase::Checking;
        let checked = match result {
            Ok(checked) => checked,
            Err(error) => {
                if by_hand {
                    self.phase = Phase::CheckFailed(error);
                    // Automatic checks go on with the next tick.
                    self.checked = None;
                }
                return;
            }
        };
        self.checked = Some(self.clock.now());
        if self.phase.is_busy() {
            return;
        }
        let phase = match checked {
            Checked::Newer(update) => {
                let version = update.offer.version;
                tracing::info!(%version, "newer version");
                let is_shown =
                    matches!(&self.phase, Phase::Offer(shown) if shown.offer.version == version);
                if !by_hand && !is_shown && settings.skipped_version == Some(version) {
                    return;
                }
                self.phase = Phase::Offer(update);
                return;
            }
            Checked::UpToDate => Phase::UpToDate,
            Checked::Replaced => Phase::Replaced,
            Checked::Unavailable => Phase::Unavailable,
        };
        if by_hand {
            self.phase = phase;
        } else if matches!(self.phase, Phase::Offer(_)) {
            // The release was withdrawn, or the package manager was faster.
            self.phase = Phase::Idle;
        }
    }

    fn install(&mut self) -> Vec<Effect> {
        let (Phase::Offer(update) | Phase::Failed(update, _)) = &self.phase else {
            return vec![];
        };
        if update.kind.is_package() {
            return vec![];
        }
        let update = update.clone();
        self.last_job += 1;
        self.is_forced = false;
        self.phase = Phase::Downloading(update.clone(), 0);
        vec![Effect::Download(self.last_job, update)]
    }

    /// Nothing is installed yet.
    fn cancel(&mut self) -> Vec<Effect> {
        let (Phase::Downloading(update, _) | Phase::Ready(update, _)) = &self.phase else {
            return vec![];
        };
        self.phase = Phase::Offer(update.clone());
        vec![Effect::CancelDownload]
    }

    /// Only [`Hold`]s keep the update from going on.
    pub fn is_waiting(&self) -> bool {
        matches!(self.phase, Phase::Ready(..) | Phase::Installed(..))
    }

    /// Goes on with an update that waits for a good moment. `hold` is what speaks
    /// against a restart now; to be called after every message of the app.
    pub fn proceed(&mut self, hold: Option<Hold>) -> Option<Next> {
        if !self.is_waiting() {
            self.hold = None;
            return None;
        }
        // What is written during a reply was not what the user decided to lose.
        self.is_forced &= matches!(hold, None | Some(Hold::Unsent));
        self.hold = hold.filter(|hold| *hold != Hold::Unsent || !self.is_forced);
        if self.hold.is_some() {
            return None;
        }
        match &self.phase {
            Phase::Ready(update, file) => {
                let next = Next::Install(update.kind.clone(), file.clone());
                self.phase = Phase::Installing(update.clone());
                Some(next)
            }
            Phase::Installed(update, after_quit) => {
                tracing::info!(version = %update.offer.version, "restarting for the update");
                let next = Next::Restart(after_quit.clone());
                self.phase = Phase::Idle;
                Some(next)
            }
            _ => None,
        }
    }

    /// Answers are not kept for the next time Settings is opened; one still to come
    /// counts as that of an automatic check.
    pub fn settings_closed(&mut self) {
        if self.phase.is_answer() || self.phase == Phase::Checking {
            self.phase = Phase::Idle;
        }
    }

    /// Quit: a download ends. An install that already began goes on, and the new
    /// version waits for the next start.
    pub fn stop(&mut self) {
        self.download = None;
    }

    pub fn perform(&mut self, effect: Effect, services: &Services) -> Task<Message> {
        let Some(updater) = self.updater.clone() else {
            return Task::none();
        };
        match effect {
            Effect::Check => Task::perform(updater.check(), |checked| {
                Message::Checked(Box::new(checked))
            }),
            Effect::Download(job, update) => {
                let messages = iced::stream::channel(16, async move |mut messages| {
                    let mut sender = messages.clone();
                    // A full channel drops a percent, not the result.
                    let progress = move |percent| {
                        let _ = sender.try_send(Message::Progress(job, percent));
                    };
                    let file = updater.download(update, Box::new(progress)).await;
                    let _ = messages.send(Message::Downloaded(job, file)).await;
                });
                let (task, handle) = Task::stream(messages).abortable();
                self.download = Some(handle.abort_on_drop());
                task
            }
            Effect::CancelDownload => {
                self.stop();
                Task::none()
            }
            Effect::Install(kind, file) => {
                Task::perform(updater.install(kind, file), Message::Installed)
            }
            Effect::OpenPage(url) => {
                let services = services.clone();
                let open = async move { services.open_url(&url).await };
                Task::future(open).then(|is_open| {
                    if is_open {
                        Task::none()
                    } else {
                        Task::done(Message::PageNotOpened)
                    }
                })
            }
        }
    }

    pub fn subscription(&self, settings: &Settings) -> Subscription<Message> {
        if self.is_offered() && settings.auto_update_check {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }
}

/// The last step of quitting.
pub fn start(after_quit: &AfterQuit) {
    if let Err(error) = after_quit.spawn() {
        tracing::error!(%error, "the update cannot restart the app");
    }
}

/// Fires [`FIRST_CHECK`] after the start, then every [`LOOK_EVERY`].
fn ticks() -> impl Stream<Item = Message> {
    futures::stream::unfold(FIRST_CHECK, |wait| async move {
        tokio::time::sleep(wait).await;
        Some((Message::Tick, LOOK_EVERY))
    })
}
