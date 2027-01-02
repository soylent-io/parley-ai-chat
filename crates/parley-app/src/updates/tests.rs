//! The state machine alone; `chat::tests::updates` has the app's part.

use futures::{FutureExt, StreamExt};
use iced_test::runtime::{Action, task};
use parley_core::clock::FakeClock;
use parley_update::Artifact;

use super::*;
use crate::testing::first_message;

/// Downloads `installer` and finds nothing newer.
#[derive(Default)]
pub(crate) struct FakeUpdater {
    percents: Vec<u8>,
}

impl Updater for FakeUpdater {
    fn check(&self) -> BoxFuture<'static, Result<Checked, String>> {
        std::future::ready(Ok(Checked::UpToDate)).boxed()
    }

    fn download(
        &self,
        _: Update,
        mut progress: Box<dyn FnMut(u8) + Send>,
    ) -> BoxFuture<'static, Result<PathBuf, String>> {
        for percent in &self.percents {
            progress(*percent);
        }
        std::future::ready(Ok("installer".into())).boxed()
    }

    fn install(&self, _: InstallKind, _: PathBuf) -> BoxFuture<'static, Result<Installed, String>> {
        std::future::ready(Ok(Installed::OpenedImage)).boxed()
    }
}

pub(crate) fn update(version: &str, kind: InstallKind) -> Update {
    Update {
        offer: Offer {
            version: version.parse().unwrap(),
            notes_url: "https://example.com/notes".into(),
            artifact: Artifact {
                url: "https://example.com/installer".into(),
                size: 1,
                signature: String::new(),
            },
        },
        kind,
    }
}

pub(crate) fn checked(version: &str) -> Message {
    let newer = Checked::Newer(update(version, InstallKind::Msi));
    Message::Checked(Box::new(Ok(newer)))
}

pub(crate) fn after_quit() -> AfterQuit {
    AfterQuit {
        program: "installer".into(),
        args: vec![],
    }
}

struct Fixture {
    updates: Updates,
    settings: Settings,
    clock: Arc<FakeClock>,
}

impl Fixture {
    fn new() -> Self {
        let clock = Arc::new(FakeClock::new(1_000_000_000_000));
        Self {
            updates: Updates::new(Some(Arc::new(FakeUpdater::default())), clock.clone()),
            settings: Settings::default(),
            clock,
        }
    }

    fn send(&mut self, message: Message) -> Vec<Effect> {
        self.updates.update(message, &mut self.settings)
    }

    fn answer(&mut self, result: Result<Checked, String>) {
        assert_eq!(self.send(Message::Checked(Box::new(result))), []);
    }

    /// Past "Install and restart"; the download's number.
    fn downloading(&mut self) -> JobId {
        self.send(checked("99.1.0"));
        let effects = self.send(Message::Install);
        let [Effect::Download(job, _)] = effects[..] else {
            panic!("{effects:?}")
        };
        job
    }

    fn ready(&mut self) {
        let job = self.downloading();
        self.send(Message::Downloaded(job, Ok("file".into())));
        assert!(matches!(self.updates.phase, Phase::Ready(..)));
    }

    fn offered(&self) -> Option<String> {
        match &self.updates.phase {
            Phase::Offer(update) => Some(update.offer.version.to_string()),
            _ => None,
        }
    }
}

#[test]
fn first_automatic_check_then_one_a_day() {
    let mut f = Fixture::new();
    assert_eq!(f.send(Message::Tick), [Effect::Check]);
    assert_eq!(f.send(Message::Tick), [], "one at a time");
    f.answer(Err("offline".into()));
    assert_eq!(f.updates.phase, Phase::Idle, "nothing is shown");
    assert_eq!(f.send(Message::Tick), [Effect::Check], "repeated");
    f.answer(Ok(Checked::UpToDate));
    assert_eq!(f.updates.phase, Phase::Idle);
    assert_eq!(f.send(Message::Tick), [], "not due");
    // The tick after 24 hours, with an answer that took a minute.
    f.clock.advance((24 * 60 - 1) * 60 * 1000);
    assert_eq!(f.send(Message::Tick), [Effect::Check]);
}

#[test]
fn a_clock_set_back_does_not_delay_the_check() {
    let mut f = Fixture::new();
    f.updates.checked = Some(f.clock.now() + 1_000_000);
    assert_eq!(f.send(Message::Tick), [Effect::Check]);
}

#[test]
fn no_automatic_checks_when_off_or_without_updates() {
    let mut f = Fixture::new();
    f.send(Message::AutoCheckChanged(false));
    assert!(!f.settings.auto_update_check);
    assert_eq!(f.send(Message::Tick), []);
    assert_eq!(f.send(Message::Check), [Effect::Check], "by hand");

    let mut without = Fixture::new();
    without.updates.updater = None;
    assert_eq!(without.send(Message::Tick), []);
    assert_eq!(without.send(Message::Check), []);
}

#[test]
fn a_check_by_hand_shows_every_result() {
    for (result, phase) in [
        (Ok(Checked::UpToDate), Phase::UpToDate),
        (Ok(Checked::Unavailable), Phase::Unavailable),
        (Ok(Checked::Replaced), Phase::Replaced),
        (Err("offline".into()), Phase::CheckFailed("offline".into())),
    ] {
        let mut f = Fixture::new();
        // Also with an automatic one on the way.
        f.send(Message::Tick);
        assert_eq!(f.send(Message::Check), []);
        assert_eq!(f.updates.phase, Phase::Checking);
        f.answer(result);
        assert_eq!(f.updates.phase, phase);
        assert!(!f.updates.has_banner(), "only in Settings");
        f.updates.settings_closed();
        assert_eq!(f.updates.phase, Phase::Idle);
    }
}

#[test]
fn an_answer_after_closing_settings_counts_as_automatic() {
    let mut f = Fixture::new();
    f.send(Message::Check);
    f.updates.settings_closed();
    f.answer(Ok(Checked::UpToDate));
    assert_eq!(f.updates.phase, Phase::Idle);

    f.send(Message::Check);
    f.updates.settings_closed();
    assert_eq!(f.send(Message::Check), [], "still on its way");
    f.send(checked("99.1.0"));
    assert_eq!(f.offered().as_deref(), Some("99.1.0"));
}

#[test]
fn a_failed_check_by_hand_is_repeated() {
    let mut f = Fixture::new();
    f.send(Message::Tick);
    f.answer(Ok(Checked::UpToDate));
    f.send(Message::Check);
    f.answer(Err("offline".into()));
    assert_eq!(f.send(Message::Tick), [Effect::Check]);
}

#[test]
fn a_skipped_version_is_offered_only_by_hand() {
    let mut f = Fixture::new();
    f.send(checked("99.1.0"));
    assert_eq!(f.offered().as_deref(), Some("99.1.0"));
    f.send(Message::Skip);
    assert_eq!(f.settings.skipped_version, Some("99.1.0".parse().unwrap()));
    assert_eq!(f.updates.phase, Phase::Idle);
    f.send(checked("99.1.0"));
    assert_eq!(f.offered(), None);
    f.send(Message::Check);
    f.send(checked("99.1.0"));
    assert_eq!(f.offered().as_deref(), Some("99.1.0"));
    f.send(checked("99.1.0"));
    assert!(f.offered().is_some(), "stays while it is shown");
    f.send(Message::Later);
    f.send(checked("99.2.0"));
    assert_eq!(f.offered().as_deref(), Some("99.2.0"));
}

#[test]
fn later_hides_the_offer_until_the_next_check() {
    let mut f = Fixture::new();
    f.send(checked("99.1.0"));
    assert!(f.updates.has_banner());
    f.send(Message::Later);
    assert!(!f.updates.has_banner());
    f.send(checked("99.1.0"));
    assert!(f.updates.has_banner());
    f.answer(Ok(Checked::UpToDate));
    assert!(!f.updates.has_banner(), "withdrawn");
}

#[test]
fn packages_only_open_the_release_page() {
    let mut f = Fixture::new();
    f.answer(Ok(Checked::Newer(update("99.1.0", InstallKind::Deb))));
    assert_eq!(f.send(Message::Install), []);
    let page = Effect::OpenPage("https://example.com/notes".into());
    assert_eq!(f.send(Message::OpenPage), [page]);
    f.send(Message::PageNotOpened);
    assert!(f.updates.page_failed() && f.offered().is_some());
    f.send(Message::OpenPage);
    assert!(!f.updates.page_failed());
}

#[test]
fn an_update_under_way_is_not_disturbed() {
    let mut f = Fixture::new();
    let job = f.downloading();
    assert_eq!(f.send(Message::Tick), []);
    assert_eq!(f.send(Message::Check), []);
    f.send(checked("99.2.0"));
    f.send(Message::Later);
    f.send(Message::Progress(job, 42));
    assert!(matches!(f.updates.phase, Phase::Downloading(_, 42)));
}

#[test]
fn a_cancelled_download_is_forgotten() {
    let mut f = Fixture::new();
    let old = f.downloading();
    assert_eq!(f.send(Message::Cancel), [Effect::CancelDownload]);
    assert_eq!(f.offered().as_deref(), Some("99.1.0"));
    f.send(Message::Install);
    // Sent before it was cancelled.
    f.send(Message::Progress(old, 90));
    f.send(Message::Downloaded(old, Ok("file".into())));
    assert!(matches!(f.updates.phase, Phase::Downloading(_, 0)));
}

#[test]
fn a_failed_download_can_be_tried_again() {
    let mut f = Fixture::new();
    let job = f.downloading();
    f.send(Message::Downloaded(job, Err("cut off".into())));
    assert!(matches!(&f.updates.phase, Phase::Failed(_, e) if e == "cut off"));
    assert!(matches!(
        f.send(Message::Install)[..],
        [Effect::Download(..)]
    ));
}

#[test]
fn a_hold_delays_the_install_and_the_restart() {
    for hold in [Hold::Reply, Hold::Save, Hold::SignIn, Hold::Unsent] {
        let mut f = Fixture::new();
        f.ready();
        assert_eq!(f.updates.proceed(Some(hold)), None);
        assert_eq!(f.updates.hold(), Some(hold));
        let install = Next::Install(InstallKind::Msi, "file".into());
        assert_eq!(f.updates.proceed(None), Some(install));
        assert_eq!(f.updates.proceed(None), None, "once");

        f.send(Message::Installed(Ok(Installed::Quit(after_quit()))));
        assert_eq!(f.updates.proceed(Some(hold)), None);
        assert_eq!(f.send(Message::Cancel), [], "it is installed");
        let restart = Next::Restart(after_quit());
        assert_eq!(f.updates.proceed(None), Some(restart));
    }
}

#[test]
fn only_unsent_text_can_be_given_up() {
    let mut f = Fixture::new();
    f.ready();
    for hold in [Hold::Reply, Hold::Save, Hold::SignIn] {
        f.updates.proceed(Some(hold));
        f.send(Message::RestartNow);
        assert_eq!(f.updates.proceed(Some(hold)), None);
        assert_eq!(f.updates.proceed(Some(Hold::Unsent)), None);
    }
    f.send(Message::RestartNow);
    assert!(f.updates.proceed(Some(Hold::Unsent)).is_some());
    // Not asked again after the install, unless there was a reply meanwhile.
    f.send(Message::Installed(Ok(Installed::Quit(after_quit()))));
    assert_eq!(f.updates.proceed(Some(Hold::Reply)), None);
    assert_eq!(f.updates.proceed(Some(Hold::Unsent)), None);
    f.send(Message::RestartNow);
    assert!(f.updates.proceed(Some(Hold::Unsent)).is_some());
}

#[test]
fn a_waiting_update_can_be_cancelled() {
    let mut f = Fixture::new();
    f.ready();
    f.updates.proceed(Some(Hold::Reply));
    f.send(Message::Cancel);
    assert!(f.offered().is_some());
    assert_eq!(f.updates.proceed(None), None);
}

#[test]
fn problems_of_the_install_are_shown() {
    for (result, is_shown) in [
        (Err("no".to_owned()), "Failed"),
        (Ok(Installed::OpenedImage), "OpenedImage"),
    ] {
        let mut f = Fixture::new();
        f.ready();
        f.updates.proceed(None);
        f.send(Message::Installed(result));
        assert!(format!("{:?}", f.updates.phase).starts_with(is_shown));
        assert!(f.updates.has_banner());
        f.send(Message::Later);
        assert!(!f.updates.has_banner());
    }
}

#[test]
fn the_layout_ignores_progress() {
    let mut f = Fixture::new();
    let before = f.updates.layout();
    f.send(Message::Tick);
    assert!(f.updates.layout() == before);
    let job = f.downloading();
    let downloading = f.updates.layout();
    assert!(downloading != before);
    f.send(Message::Progress(job, 50));
    assert!(f.updates.layout() == downloading);
}

#[tokio::test]
async fn a_download_reports_progress_then_the_file() {
    let mut f = Fixture::new();
    f.updates.updater = Some(Arc::new(FakeUpdater {
        percents: vec![1, 50],
    }));
    let download = Effect::Download(7, update("99.1.0", InstallKind::Msi));
    let task = f.updates.perform(download, &Services::in_memory());
    let messages: Vec<_> = task::into_stream(task)
        .unwrap()
        .filter_map(async |action| match action {
            Action::Output(message) => Some(message),
            _ => None,
        })
        .collect()
        .await;
    assert!(
        matches!(
            &messages[..],
            [
                Message::Progress(7, 1),
                Message::Progress(7, 50),
                Message::Downloaded(7, Ok(file))
            ] if file.as_os_str() == "installer"
        ),
        "{messages:?}"
    );
}

#[tokio::test]
async fn cancelling_aborts_the_download() {
    let mut f = Fixture::new();
    let services = Services::in_memory();
    let download = Effect::Download(1, update("99.1.0", InstallKind::Msi));
    let task = f.updates.perform(download, &services);
    let _none = f.updates.perform(Effect::CancelDownload, &services);
    let messages = task::into_stream(task).unwrap().collect::<Vec<_>>().await;
    assert!(messages.is_empty());
}

#[tokio::test]
async fn checks_and_installs_send_their_result() {
    let mut f = Fixture::new();
    let services = Services::in_memory();
    let check = f.updates.perform(Effect::Check, &services);
    let (message, _) = first_message(check).await;
    assert!(matches!(message, Message::Checked(r) if *r == Ok(Checked::UpToDate)));
    let install = Effect::Install(InstallKind::Msi, "file".into());
    let (message, _) = first_message(f.updates.perform(install, &services)).await;
    assert!(matches!(message, Message::Installed(Ok(_))));
}

#[tokio::test(start_paused = true)]
async fn ticks_come_after_half_a_minute_and_then_hourly() {
    let start = tokio::time::Instant::now();
    let mut ticks = Box::pin(ticks());
    for due in [30, 30 + 3600, 30 + 2 * 3600] {
        assert!(matches!(ticks.next().await, Some(Message::Tick)));
        let passed = start.elapsed();
        let due = Duration::from_secs(due);
        assert!(passed >= due && passed < due + Duration::from_secs(1));
    }
}
