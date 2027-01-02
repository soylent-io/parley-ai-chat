mod search;

use futures::StreamExt;
use iced::keyboard::{Modifiers, key::Named};
use iced::mouse;
use iced::{Point, Theme, window};
use iced_test::runtime::{Action as RuntimeAction, task::into_stream};
use iced_test::simulator::Simulator;
use parley_core::clock::{FakeClock, UnixMillis};
use parley_core::dirs::AppDirs;
use parley_core::domain::{MessagePart, MessageStatus, Role};
use parley_core::os::Os;
use parley_core::session_list::Group;
use parley_core::store::NewMessage;

use parley_core::domain::SessionSettings;

use super::*;
use crate::app::{self, App, Deps, WindowKind};
use crate::testing::Screen;
use crate::ui::icons;

const HOUR: UnixMillis = 60 * 60 * 1000;
const DAY: UnixMillis = 24 * HOUR;
/// Noon.
const NOW: UnixMillis = 20_000 * DAY + 12 * HOUR;

/// The state without a store: effects are only looked at.
fn sidebar() -> Sidebar {
    let mut sidebar = Sidebar::new(Arc::new(FakeClock::new(NOW)), || TimeZone::UTC);
    assert_eq!(
        sidebar.start(),
        [
            Effect::Load(SessionFilter::Active, None),
            Effect::CountArchived
        ]
    );
    sidebar
}

fn summary(title: &str, updated_at: UnixMillis) -> SessionSummary {
    SessionSummary {
        id: SessionId::generate(),
        title: Some(title.into()),
        updated_at,
        archived_at: None,
        pinned: false,
        has_messages: true,
    }
}

/// `count` sessions of today, newest first.
fn rows(count: i64) -> Vec<SessionSummary> {
    (0..count).map(|i| summary("", NOW - i)).collect()
}

fn pinned(title: &str, updated_at: UnixMillis) -> SessionSummary {
    SessionSummary {
        pinned: true,
        ..summary(title, updated_at)
    }
}

fn ids(rows: &[SessionSummary]) -> Vec<SessionId> {
    rows.iter().map(|row| row.id).collect()
}

fn loaded(sessions: Vec<SessionSummary>, next: Option<Cursor>) -> Event {
    Event::PageLoaded(SessionFilter::Active, Ok(SessionPage { sessions, next }))
}

/// With these sessions, `a` (selected) to the last, one minute apart.
fn with_rows(count: u8) -> (Sidebar, Vec<SessionId>) {
    let mut sidebar = sidebar();
    let rows: Vec<_> = (0..count)
        .map(|i| {
            summary(
                &char::from(b'a' + i).to_string(),
                NOW - i64::from(i) * 60_000,
            )
        })
        .collect();
    let ids = ids(&rows);
    assert_eq!(
        sidebar.on_event(loaded(rows, None)),
        ids.first().map(|&id| Effect::Open(Some(id))).as_slice()
    );
    (sidebar, ids)
}

fn titles(sidebar: &Sidebar) -> Vec<&str> {
    sidebar.list().rows.iter().map(title).collect()
}

/// The app with a real store.
struct Fixture {
    app: App,
    store: Store,
    window: window::Id,
    opened: Vec<Option<SessionId>>,
    _dir: tempfile::TempDir,
}

impl Fixture {
    /// Opens a store in which `prepare` made the sessions.
    async fn new(os: Os, prepare: impl AsyncFnOnce(&Store)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        prepare(&store).await;
        let app = App::new(Deps {
            os,
            time_zone: || TimeZone::UTC,
            ..Deps::new(&AppDirs::in_profile(dir.path()))
        });
        let window = window::Id::unique();
        let mut fixture = Self {
            app,
            store: store.clone(),
            window,
            opened: vec![],
            _dir: dir,
        };
        fixture
            .send(Message::WindowOpened(WindowKind::Main, window))
            .await;
        fixture.send(Message::ChatsOpened(Ok(store))).await;
        fixture
    }

    async fn empty() -> Self {
        Self::new(Os::current(), async |_| {}).await
    }

    /// Updates the app and runs the sidebar's effects to the end.
    async fn send(&mut self, message: Message) {
        let mut messages = vec![message];
        while let Some(message) = messages.pop() {
            if let Message::SessionOpened(id) = message {
                self.opened.push(id);
            }
            let effects = self.app.update(message);
            for effect in effects {
                if !matches!(effect, app::Effect::Sidebar(_)) {
                    continue;
                }
                let Some(mut actions) = into_stream(self.app.perform(vec![effect])) else {
                    continue;
                };
                while let Some(action) = actions.next().await {
                    if let RuntimeAction::Output(message) = action {
                        messages.push(message);
                    }
                }
            }
        }
    }

    async fn act(&mut self, action: Action) {
        self.send(Message::Sidebar(action)).await;
    }

    async fn shortcut(&mut self, shortcut: Shortcut) {
        self.send(Message::Shortcut(self.window, shortcut)).await;
    }

    fn sidebar(&self) -> &Sidebar {
        self.app.sidebar()
    }

    fn titles(&self) -> Vec<&str> {
        titles(self.sidebar())
    }

    fn selected(&self) -> Option<&str> {
        self.sidebar().selected().map(title)
    }

    fn id(&self, title: &str) -> SessionId {
        let lists = [&self.sidebar().active, &self.sidebar().archived];
        lists
            .into_iter()
            .flat_map(|list| &list.rows)
            .find(|row| row.title.as_deref() == Some(title))
            .unwrap()
            .id
    }

    fn ui(&self) -> Simulator<'_, Message> {
        iced_test::simulator(self.app.view(self.window))
    }

    fn finds(&self, text: &str) -> bool {
        self.ui().find(text).is_ok()
    }

    /// Clicks `text` and handles the messages this sends.
    async fn click(&mut self, text: &str) {
        let mut ui = self.ui();
        ui.click(text).unwrap();
        self.send_all(ui.into_messages().collect()).await;
    }

    async fn send_all(&mut self, messages: Vec<Message>) {
        for message in messages {
            self.send(message).await;
        }
    }
}

async fn add_message(store: &Store, session: SessionId) {
    let message = NewMessage {
        role: Role::User,
        parts: vec![MessagePart::text("hi")],
        attachments: vec![],
        status: MessageStatus::Complete,
        model: None,
    };
    store.append_message(session, message).await.unwrap();
}

/// Sessions with a message, listed in the opposite order.
async fn add_sessions(store: &Store, titles: &[&str]) {
    for title in titles {
        let id = store
            .create_session(SessionSettings::default())
            .await
            .unwrap()
            .id;
        add_message(store, id).await;
        store.rename_session(id, (*title).into()).await.unwrap();
        // A later time for the next one.
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// `a` (selected), `b` and `c`.
async fn abc(os: Os) -> Fixture {
    let f = Fixture::new(os, async |store| {
        add_sessions(store, &["c", "b", "a"]).await;
    })
    .await;
    assert_eq!(f.titles(), ["a", "b", "c"]);
    f
}

#[test]
fn pages_load_near_the_end_without_duplicates() {
    let mut sidebar = sidebar();
    let rows = rows(70);
    let cursor = rows[49].cursor();
    let first = loaded(rows[..50].to_vec(), Some(cursor));
    assert_eq!(sidebar.on_event(first), [Effect::Open(Some(rows[0].id))]);
    sidebar.on_event(Event::Resized(300.0));
    assert_eq!(sidebar.on_event(Event::Scrolled(600.0)), []);
    let near_the_end = Event::Scrolled(1000.0);
    assert_eq!(
        sidebar.on_event(near_the_end.clone()),
        [Effect::Load(SessionFilter::Active, Some(cursor))]
    );
    assert_eq!(sidebar.on_event(near_the_end.clone()), [], "loading");

    // The last session moved to the top in the meantime.
    let mut moved = rows[69].clone();
    moved.updated_at = NOW + 1;
    sidebar.on_event(Event::Reread(moved.clone()));
    sidebar.on_event(loaded(rows[50..].to_vec(), None));
    let listed = ids(&sidebar.active.rows);
    let mut expected = ids(&rows);
    expected.rotate_right(1);
    assert_eq!(listed, expected);
    assert_eq!(sidebar.active.paging, Paging::End);
    assert_eq!(sidebar.on_event(Event::Scrolled(2000.0)), []);
}

#[test]
fn a_tall_window_loads_pages_without_scrolling() {
    let mut sidebar = sidebar();
    sidebar.on_event(Event::Resized(3000.0));
    let rows = rows(50);
    let cursor = rows[49].cursor();
    let effects = sidebar.on_event(loaded(rows, Some(cursor)));
    assert!(
        effects.contains(&Effect::Load(SessionFilter::Active, Some(cursor))),
        "{effects:?}"
    );
}

#[test]
fn failed_page_is_retried_only_on_the_next_scroll_or_action() {
    let mut sidebar = sidebar();
    let load = Effect::Load(SessionFilter::Active, None);
    let failed = || Event::PageLoaded(SessionFilter::Active, Err("busy".into()));
    assert_eq!(sidebar.on_event(failed()), []);
    assert_eq!(sidebar.error(), Some("Could not load the chats: busy"));
    assert_eq!(
        sidebar.on_event(Event::Scrolled(0.0)),
        std::slice::from_ref(&load)
    );
    sidebar.on_event(failed());
    let effects = sidebar.act(&Action::Step(Direction::Next));
    assert_eq!(effects, [load]);
    assert_eq!(sidebar.error(), None);
}

#[test]
fn a_page_that_failed_while_the_other_list_was_shown_is_retried() {
    let mut sidebar = sidebar();
    sidebar.act(&Action::Show(SessionFilter::Archived));
    sidebar.on_event(Event::PageLoaded(SessionFilter::Active, Err("busy".into())));
    let effects = sidebar.act(&Action::Show(SessionFilter::Active));
    let load = Effect::Load(SessionFilter::Active, None);
    assert!(effects.contains(&load), "{effects:?}");
}

#[test]
fn only_rows_near_the_viewport_are_built() {
    let mut sidebar = sidebar();
    let rows = rows(5000);
    let last = rows[4999].id;
    sidebar.on_event(loaded(rows, None));
    sidebar.on_event(Event::Resized(600.0));
    let items = sidebar.items();
    for (scroll, expected) in [
        (0.0, 0..31),
        // Half of the item below is visible at both ends.
        (HEADER_HEIGHT + 99.5 * ROW_HEIGHT, 90..131),
        // The list became shorter, or scrolling overshot.
        (1e9, 4971..5001),
    ] {
        sidebar.on_event(Event::Scrolled(scroll));
        assert_eq!(sidebar.built(&items), expected, "{scroll}");
    }

    sidebar.on_event(Event::Scrolled(0.0));
    sidebar.select(last);
    let effects = sidebar.act(&Action::StartRename(last));
    let end = items_height(&items) - 600.0;
    assert_eq!(effects, [Effect::ScrollTo(end), Effect::FocusRename]);
    // Out of sight the field is gone: that is leaving it.
    sidebar.act(&Action::RenameInput("x".into()));
    let effects = sidebar.on_event(Event::Scrolled(0.0));
    assert!(
        matches!(&effects[..], [Effect::Rename { .. }]),
        "{effects:?}"
    );
}

#[test]
fn selection_scrolls_into_view_with_its_header() {
    let mut sidebar = sidebar();
    let rows = rows(100);
    let ids = ids(&rows);
    sidebar.on_event(loaded(rows, None));
    sidebar.on_event(Event::Resized(300.0));
    assert_eq!(
        sidebar.act(&Action::Step(Direction::Next)),
        [Effect::Open(Some(ids[1]))],
        "already visible"
    );
    sidebar.select(ids[8]);
    let below = HEADER_HEIGHT + 10.0 * ROW_HEIGHT - 300.0;
    assert_eq!(
        sidebar.act(&Action::Step(Direction::Next)),
        [Effect::Open(Some(ids[9])), Effect::ScrollTo(below)]
    );
    sidebar.select(ids[1]);
    assert_eq!(
        sidebar.act(&Action::Step(Direction::Previous)),
        [Effect::Open(Some(ids[0])), Effect::ScrollTo(0.0)]
    );
}

#[test]
fn next_at_the_end_waits_for_the_page() {
    let mut sidebar = sidebar();
    let rows = rows(3);
    let cursor = rows[1].cursor();
    let ids = ids(&rows);
    let effects = sidebar.on_event(loaded(rows[..2].to_vec(), Some(cursor)));
    let load = Effect::Load(SessionFilter::Active, Some(cursor));
    assert_eq!(effects, [Effect::Open(Some(ids[0])), load]);
    let next = Action::Step(Direction::Next);
    assert_eq!(sidebar.act(&next), [Effect::Open(Some(ids[1]))]);
    assert_eq!(sidebar.act(&next), []);
    assert_eq!(
        sidebar.on_event(loaded(rows[2..].to_vec(), None)),
        [Effect::Open(Some(ids[2]))]
    );
    assert_eq!(sidebar.act(&next), [], "stops at the end");
    assert!(!sidebar.step_on_load);
}

#[test]
fn next_before_the_first_page_is_forgotten() {
    let mut sidebar = sidebar();
    let rows = rows(3);
    let cursor = rows[1].cursor();
    assert_eq!(sidebar.act(&Action::Step(Direction::Next)), []);
    sidebar.on_event(loaded(rows[..2].to_vec(), Some(cursor)));
    assert_eq!(sidebar.on_event(loaded(rows[2..].to_vec(), None)), []);
    assert!(sidebar.is_selected(rows[0].id));
}

#[test]
fn next_after_the_last_loaded_row_scrolls_there_to_load() {
    let mut sidebar = sidebar();
    sidebar.on_event(Event::Resized(300.0));
    let rows = rows(50);
    let (last, cursor) = (rows[49].id, rows[49].cursor());
    assert_eq!(
        sidebar.on_event(loaded(rows, Some(cursor))).len(),
        1,
        "opened, nothing loads"
    );
    sidebar.select(last);
    let effects = sidebar.act(&Action::Step(Direction::Next));
    let load = Effect::Load(SessionFilter::Active, Some(cursor));
    assert!(
        matches!(&effects[..], [Effect::ScrollTo(_), l] if *l == load),
        "{effects:?}"
    );
}

#[test]
fn steps_stop_at_the_ends() {
    let (mut sidebar, ids) = with_rows(2);
    let (previous, next) = (
        Action::Step(Direction::Previous),
        Action::Step(Direction::Next),
    );
    assert_eq!(sidebar.act(&previous), []);
    assert_eq!(sidebar.act(&next), [Effect::Open(Some(ids[1]))]);
    assert_eq!(sidebar.act(&next), []);
    assert_eq!(sidebar.act(&previous), [Effect::Open(Some(ids[0]))]);
}

#[test]
fn clicking_opens_once() {
    let (mut sidebar, ids) = with_rows(2);
    assert_eq!(sidebar.act(&Action::Select(ids[0])), []);
    assert_eq!(
        sidebar.act(&Action::Select(ids[1])),
        [Effect::Open(Some(ids[1]))]
    );
    assert!(sidebar.is_selected(ids[1]));
}

#[test]
fn nothing_happens_before_the_store_is_open() {
    let mut sidebar = Sidebar::new(Arc::new(FakeClock::new(NOW)), || TimeZone::UTC);
    assert_eq!(sidebar.act(&Action::NewChat), []);
    assert_eq!(sidebar.on_event(Event::Resized(500.0)), []);
    assert!(!sidebar.is_empty(), "not known yet");
}

#[tokio::test]
async fn activity_moves_a_session_to_the_top() {
    let mut f = abc(Os::current()).await;
    let c = f.id("c");
    add_message(&f.store, c).await;
    f.send(Message::SessionChanged(c)).await;
    assert_eq!(f.titles(), ["c", "a", "b"]);
    assert_eq!(f.selected(), Some("a"));
}

#[test]
fn moved_session_goes_from_older_to_today() {
    let mut sidebar = sidebar();
    let (new, old) = (summary("new", NOW - HOUR), summary("old", NOW - 30 * DAY));
    sidebar.on_event(loaded(vec![new, old.clone()], None));
    sidebar.on_event(Event::Reread(SessionSummary {
        updated_at: NOW,
        ..old
    }));
    assert_eq!(titles(&sidebar), ["old", "new"]);
    assert_eq!(
        sidebar.items(),
        [
            Item::Header(Group::Today),
            Item::Session(0),
            Item::Session(1)
        ]
    );
}

#[tokio::test]
async fn most_recent_session_opens_at_startup() {
    let f = abc(Os::current()).await;
    assert_eq!(f.selected(), Some("a"));
    assert_eq!(f.opened, [Some(f.id("a"))]);
}

#[tokio::test]
async fn first_launch_shows_the_empty_state() {
    let mut f = Fixture::empty().await;
    for text in [
        "No chats yet",
        "+ New chat",
        "Archived (0)",
        "No chat selected",
    ] {
        assert!(f.finds(text), "{text}");
    }
    f.click("+ New chat").await;
    assert!(!f.finds("No chats yet"));
    assert_eq!(f.titles(), ["New chat"]);
    assert_eq!(f.selected(), Some("New chat"));
    assert_eq!(f.opened.len(), 1);
}

#[tokio::test]
async fn new_chat_reuses_the_empty_session() {
    let mut f = Fixture::new(Os::current(), async |store| {
        store
            .create_session(SessionSettings::default())
            .await
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        add_sessions(store, &["b", "a"]).await;
    })
    .await;
    assert_eq!(f.titles(), ["a", "b", "New chat"]);
    let empty = f.sidebar().active.rows[2].id;
    f.shortcut(Shortcut::NewChat).await;
    assert_eq!(f.titles(), ["New chat", "a", "b"]);
    assert_eq!(f.sidebar().selected().unwrap().id, empty);
    // Renaming it keeps the place it has only in the sidebar.
    f.act(Action::StartRename(empty)).await;
    f.act(Action::RenameInput("Plan".into())).await;
    f.act(Action::RenameSubmit).await;
    assert_eq!(f.titles(), ["Plan", "a", "b"]);

    // So does pinning it, and it keeps the pin when it is used again.
    f.act(Action::SetPinned(f.id("b"), true)).await;
    f.act(Action::SetPinned(empty, true)).await;
    f.shortcut(Shortcut::NewChat).await;
    assert_eq!(f.sidebar().selected().unwrap().id, empty);
    assert_eq!(f.titles(), ["Plan", "b", "a"]);
    f.act(Action::SetPinned(empty, false)).await;
    f.act(Action::SetPinned(f.id("b"), false)).await;
    assert_eq!(f.titles(), ["Plan", "a", "b"]);

    add_message(&f.store, empty).await;
    f.shortcut(Shortcut::NewChat).await;
    assert_eq!(f.titles(), ["New chat", "Plan", "a", "b"]);
}

#[tokio::test]
async fn new_chat_leaves_the_archived_view() {
    let mut f = abc(Os::current()).await;
    f.act(Action::Show(SessionFilter::Archived)).await;
    f.shortcut(Shortcut::NewChat).await;
    assert_eq!(f.titles(), ["New chat", "a", "b", "c"]);
}

#[tokio::test]
async fn rename_saves_in_place() {
    let mut f = abc(Os::current()).await;
    let b = f.id("b");
    f.act(Action::Select(b)).await;
    f.shortcut(Shortcut::RenameChat).await;
    f.act(Action::RenameInput("  Trip plan ".into())).await;
    f.act(Action::RenameSubmit).await;
    assert_eq!(f.titles(), ["a", "Trip plan", "c"]);
    let stored = f.store.session(b).await.unwrap();
    assert_eq!(stored.title.as_deref(), Some("Trip plan"));
}

#[test]
fn rename_is_cancelled_or_unchanged() {
    let (mut sidebar, ids) = with_rows(2);
    for (input, end) in [
        ("", Action::RenameSubmit),
        ("  ", Action::RenameSubmit),
        ("a", Action::RenameSubmit),
        ("x", Action::Dismiss),
    ] {
        assert_eq!(
            sidebar.act(&Action::StartRename(ids[0])),
            [Effect::FocusRename]
        );
        sidebar.act(&Action::RenameInput(input.into()));
        assert_eq!(sidebar.act(&end), [], "{input:?}");
        assert!(sidebar.renaming().is_none());
        assert_eq!(titles(&sidebar), ["a", "b"]);
    }
}

#[test]
fn leaving_the_title_field_saves() {
    for leave in [
        None,
        Some(Action::RenameSubmit),
        Some(Action::NewChat),
        Some(Action::Step(Direction::Next)),
        Some(Action::Show(SessionFilter::Archived)),
    ] {
        let (mut sidebar, ids) = with_rows(2);
        sidebar.act(&Action::StartRename(ids[0]));
        sidebar.act(&Action::RenameInput("x".into()));
        assert_eq!(
            sidebar.act(&Action::RenameClick),
            [Effect::CheckRenameFocus]
        );
        let effects = match &leave {
            Some(action) => sidebar.act(action),
            None => sidebar.window_closed(),
        };
        assert_eq!(
            effects.first(),
            Some(&Effect::Rename {
                id: ids[0],
                title: "x".into(),
            })
        );
        assert!(sidebar.renaming().is_none());
    }
}

#[test]
fn title_length_is_limited() {
    let (mut sidebar, ids) = with_rows(1);
    sidebar.act(&Action::StartRename(ids[0]));
    sidebar.act(&Action::RenameInput("ü".repeat(300)));
    assert_eq!(sidebar.renaming().unwrap().text.chars().count(), 200);
}

#[test]
fn long_input_is_shortened_where_it_was_inserted() {
    let full = "a".repeat(MAX_TITLE_LENGTH);
    assert_eq!(limited(&full, &format!("My {full}")), full);
    assert_eq!(limited(&full, &format!("{full}a")), full);
    assert_eq!(limited(&full, &full.repeat(2)), full);
    let old = format!("{}z", "a".repeat(MAX_TITLE_LENGTH - 2));
    let new = format!("bcd{old}");
    assert_eq!(limited(&old, &new), format!("b{old}"));
    assert_eq!(limited("x", &"é".repeat(300)), "é".repeat(MAX_TITLE_LENGTH));
    assert_eq!(limited("Trip", "Tri"), "Tri");
    assert_eq!(limited("aa", "aaa"), "aaa");
}

#[test]
fn unarchived_session_is_listed_although_loading_failed() {
    let mut sidebar = sidebar();
    let failed = Err("busy".into());
    sidebar.on_event(Event::PageLoaded(SessionFilter::Active, failed));
    sidebar.act(&Action::Show(SessionFilter::Archived));
    let session = summary("old", NOW);
    let id = session.id;
    sidebar.act(&Action::Select(id));
    sidebar.on_event(Event::Moved(session));
    assert_eq!(sidebar.selected().map(|session| session.id), Some(id));
}

#[test]
fn pages_load_up_to_an_old_unarchived_session() {
    let mut sidebar = sidebar();
    sidebar.on_event(Event::Resized(300.0));
    let rows = rows(120);
    let old = summary("old", NOW - 90);
    sidebar.on_event(loaded(rows[..50].to_vec(), Some(rows[49].cursor())));
    let load = |row: usize| Effect::Load(SessionFilter::Active, Some(rows[row].cursor()));
    let effects = sidebar.on_event(Event::Moved(old.clone()));
    assert!(effects.contains(&load(49)), "{effects:?}");
    let page = loaded(rows[50..80].to_vec(), Some(rows[79].cursor()));
    assert_eq!(sidebar.on_event(page), [load(79)]);
    let page = loaded(rows[80..110].to_vec(), Some(rows[109].cursor()));
    assert_eq!(sidebar.on_event(page), [], "no gap any more");
    assert!(sidebar.active.position(old.id).unwrap() < 100);
}

#[test]
fn late_answers_do_not_bring_sessions_back() {
    let (mut sidebar, ids) = with_rows(3);
    let stale = sidebar.active.rows.clone();
    sidebar.on_event(Event::Deleted(ids[0]));
    sidebar.on_event(Event::Moved(SessionSummary {
        archived_at: Some(NOW),
        ..stale[1].clone()
    }));
    sidebar.on_event(Event::Reread(stale[0].clone()));
    sidebar.on_event(loaded(stale, None));
    assert_eq!(sidebar.active.rows.len(), 1);
    assert_eq!(sidebar.active.rows[0].id, ids[2]);
}

#[test]
fn loading_clears_only_its_own_error() {
    let mut sidebar = sidebar();
    let failed = Err("busy".into());
    sidebar.on_event(Event::PageLoaded(SessionFilter::Active, failed));
    assert!(sidebar.error().is_some());
    sidebar.on_event(loaded(rows(1), None));
    assert_eq!(sidebar.error(), None);
    sidebar.on_event(Event::Failed("delete the chat", "busy".into()));
    sidebar.on_event(loaded(rows(1), None));
    assert!(sidebar.error().is_some());
}

#[test]
fn late_focus_check_keeps_the_menu_open() {
    let (mut sidebar, ids) = with_rows(2);
    sidebar.act(&Action::StartRename(ids[0]));
    sidebar.act(&Action::OpenMenu(ids[1]));
    sidebar.act(&Action::RenameSubmit);
    assert!(sidebar.is_menu_open(ids[1]));
}

#[test]
fn title_becomes_the_stored_one() {
    let (mut sidebar, ids) = with_rows(1);
    sidebar.act(&Action::StartRename(ids[0]));
    sidebar.act(&Action::RenameInput("x".into()));
    sidebar.act(&Action::RenameSubmit);
    assert_eq!(titles(&sidebar), ["x"]);
    let stored = SessionSummary {
        id: ids[0],
        ..summary("a", NOW)
    };
    sidebar.on_event(Event::Renamed(Some(stored), Some("disk full".into())));
    assert_eq!(titles(&sidebar), ["a"]);
    assert_eq!(
        sidebar.error(),
        Some("Could not rename the chat: disk full")
    );
}

#[tokio::test]
async fn quit_saves_an_open_rename_first() {
    let mut f = abc(Os::current()).await;
    let a = f.id("a");
    f.act(Action::StartRename(a)).await;
    f.act(Action::RenameInput("x".into())).await;
    let effects = f.app.update(Message::Quit);
    let position = |wanted: fn(&app::Effect) -> bool| effects.iter().position(wanted).unwrap();
    let rename = position(|e| matches!(e, app::Effect::Sidebar(Effect::Rename { .. })));
    let hooks = position(|e| *e == app::Effect::RunShutdownHooks);
    assert!(rename < hooks, "{effects:?}");
}

#[tokio::test]
async fn archive_moves_the_selection_and_unarchive_restores_the_place() {
    let mut f = abc(Os::current()).await;
    let b = f.id("b");
    f.act(Action::Select(b)).await;
    f.shortcut(Shortcut::ArchiveChat).await;
    assert_eq!(f.titles(), ["a", "c"]);
    assert_eq!(f.selected(), Some("c"), "the one below");
    // Archived at another millisecond, or the order is by id.
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    f.shortcut(Shortcut::ArchiveChat).await;
    assert_eq!(f.selected(), Some("a"), "the one above");
    assert!(f.finds("Archived (2)"));

    f.click("Archived (2)").await;
    assert_eq!(f.titles(), ["c", "b"], "last archived first");
    assert_eq!(f.selected(), Some("a"), "still open");
    f.shortcut(Shortcut::ArchiveChat).await;
    assert_eq!(f.titles(), ["c", "b"], "a is not in this list");

    f.act(Action::Unarchive(b)).await;
    assert_eq!(f.titles(), ["c"]);
    f.click("← Back").await;
    assert_eq!(f.titles(), ["a", "b"]);
    assert!(f.finds("Archived (1)"));

    // The archived list is already loaded.
    f.act(Action::Archive(b)).await;
    f.act(Action::Show(SessionFilter::Archived)).await;
    assert_eq!(f.titles(), ["b", "c"]);
}

#[tokio::test]
async fn a_pinned_session_moves_up_and_back() {
    let mut f = abc(Os::current()).await;
    assert!(!f.finds(icons::PIN));
    let c = f.id("c");
    f.act(Action::OpenMenu(c)).await;
    assert!(!f.finds("Unpin"));
    f.click("Pin").await;
    assert_eq!(f.titles(), ["c", "a", "b"]);
    assert_eq!(f.selected(), Some("a"));
    assert!(f.store.session_summary(c).await.unwrap().pinned);
    let mut ui = f.ui();
    assert_in_order(&mut ui, &["c", "Today", "a", "b"]);
    let pin = ui.find(icons::PIN).unwrap().bounds();
    let row = ui.find("c").unwrap().bounds();
    assert!((pin.center_y() - row.center_y()).abs() < 2.0, "{pin:?}");
    drop(ui);

    f.act(Action::OpenMenu(c)).await;
    assert!(!f.finds("Pin"));
    f.click("Unpin").await;
    assert_eq!(f.titles(), ["a", "b", "c"]);
    assert!(!f.finds(icons::PIN));
    assert!(!f.store.session_summary(c).await.unwrap().pinned);
}

#[tokio::test]
async fn everything_works_on_pinned_sessions() {
    let mut f = abc(Os::current()).await;
    let (b, c) = (f.id("b"), f.id("c"));
    for id in [b, c] {
        f.act(Action::SetPinned(id, true)).await;
    }
    assert_eq!(f.titles(), ["b", "c", "a"]);
    add_message(&f.store, c).await;
    f.send(Message::SessionChanged(c)).await;
    assert_eq!(
        f.titles(),
        ["c", "b", "a"],
        "the most recently active first"
    );

    f.shortcut(Shortcut::PreviousChat).await;
    assert_eq!(f.selected(), Some("b"));
    f.shortcut(Shortcut::RenameChat).await;
    f.act(Action::RenameInput("plan".into())).await;
    f.act(Action::RenameSubmit).await;
    assert_eq!(f.titles(), ["c", "plan", "a"]);

    f.act(Action::SearchInput("plan".into())).await;
    f.act(Action::OpenHighlighted).await;
    assert!(f.finds("plan"));
    f.act(Action::ClearSearch).await;
    assert_eq!(f.titles(), ["c", "plan", "a"]);

    f.shortcut(Shortcut::ArchiveChat).await;
    assert_eq!(f.titles(), ["c", "a"]);
    assert_eq!(f.selected(), Some("a"), "the one below");
    f.act(Action::Show(SessionFilter::Archived)).await;
    f.act(Action::OpenMenu(b)).await;
    assert!(!f.finds("Pin") && !f.finds("Unpin"));
    f.act(Action::Unarchive(b)).await;
    f.act(Action::Show(SessionFilter::Active)).await;
    assert_eq!(f.titles(), ["c", "plan", "a"], "pinned as before");

    f.act(Action::Select(c)).await;
    f.shortcut(Shortcut::DeleteChat).await;
    f.click("Delete").await;
    assert_eq!(f.titles(), ["plan", "a"]);
    assert_eq!(f.selected(), Some("plan"));
}

#[tokio::test]
async fn the_most_recent_session_opens_although_others_are_pinned() {
    let mut f = Fixture::new(Os::current(), async |store| {
        add_sessions(store, &["c", "b", "a"]).await;
        let page = store.list_sessions(SessionFilter::Active, None, 3);
        let oldest = page.await.unwrap().sessions[2].id;
        store.set_pinned(oldest, true).await.unwrap();
    })
    .await;
    assert_eq!(f.titles(), ["c", "a", "b"]);
    assert_eq!(f.selected(), Some("a"));
    assert_eq!(f.opened, [Some(f.id("a"))]);
    f.shortcut(Shortcut::NewChat).await;
    assert_eq!(f.titles(), ["c", "New chat", "a", "b"]);
}

#[test]
fn pages_load_until_the_most_recent_session_is_known() {
    let mut sidebar = sidebar();
    sidebar.on_event(Event::Resized(300.0));
    let pins: Vec<_> = (0..50).map(|i| pinned("", NOW - DAY - i)).collect();
    let cursor = pins[49].cursor();
    let load = Effect::Load(SessionFilter::Active, Some(cursor));
    assert_eq!(sidebar.on_event(loaded(pins, Some(cursor))), [load]);
    let recent = summary("recent", NOW);
    let id = recent.id;
    let row_end = HEADER_HEIGHT + 51.0 * ROW_HEIGHT;
    assert_eq!(
        sidebar.on_event(loaded(vec![recent], None)),
        [Effect::Open(Some(id)), Effect::ScrollTo(row_end - 300.0)]
    );

    // A new chat, too, is shown below them.
    let new = summary("new", NOW);
    let id = new.id;
    assert_eq!(
        sidebar.on_event(Event::Created(new)),
        [Effect::Open(Some(id)), Effect::ScrollTo(row_end - 300.0)]
    );
    assert_eq!(titles(&sidebar)[50..], ["new", "recent"]);
}

#[test]
fn an_unpinned_session_is_not_taken_for_the_most_recent() {
    let mut sidebar = sidebar();
    let pins: Vec<_> = (0..120).map(|i| pinned("", NOW - DAY - i)).collect();
    let page = |from: usize| {
        loaded(
            pins[from..from + 50].to_vec(),
            Some(pins[from + 49].cursor()),
        )
    };
    sidebar.on_event(page(0));
    sidebar.on_event(Event::Pinned(pins[3].id, false));
    let load = Effect::Load(SessionFilter::Active, Some(pins[99].cursor()));
    assert_eq!(sidebar.on_event(page(50)), [load]);
    let recent = summary("recent", NOW);
    let id = recent.id;
    let mut rest = pins[100..].to_vec();
    rest.push(recent);
    let effects = sidebar.on_event(loaded(rest, None));
    assert_eq!(effects[0], Effect::Open(Some(id)));
}

#[test]
fn with_pinned_sessions_only_the_latest_opens() {
    let mut sidebar = sidebar();
    let pin = pinned("a", NOW);
    let id = pin.id;
    let effects = sidebar.on_event(loaded(vec![pin], None));
    assert_eq!(effects, [Effect::Open(Some(id))]);
}

#[test]
fn a_selected_session_stays_in_view_when_it_is_pinned() {
    let mut sidebar = sidebar();
    let rows = rows(100);
    let id = rows[60].id;
    sidebar.on_event(loaded(rows, None));
    sidebar.on_event(Event::Resized(300.0));
    sidebar.select_and_reveal(id);
    let back = sidebar.active.scroll;
    assert_eq!(
        sidebar.on_event(Event::Pinned(id, true)),
        [Effect::ScrollTo(0.0)]
    );
    assert_eq!(
        sidebar.on_event(Event::Pinned(id, false)),
        [Effect::ScrollTo(back)]
    );
}

#[test]
fn pages_load_up_to_an_old_unpinned_session() {
    let mut sidebar = sidebar();
    sidebar.on_event(Event::Resized(300.0));
    let old = pinned("old", NOW - 90);
    let mut rows = rows(120);
    rows.insert(0, old.clone());
    let cursor = rows[49].cursor();
    sidebar.on_event(loaded(rows[..50].to_vec(), Some(cursor)));
    let effects = sidebar.on_event(Event::Pinned(old.id, false));
    assert_eq!(effects, [Effect::Load(SessionFilter::Active, Some(cursor))]);
}

#[test]
fn archived_pins_do_not_load_more_pages() {
    let mut sidebar = sidebar();
    sidebar.on_event(Event::Resized(300.0));
    sidebar.act(&Action::Show(SessionFilter::Archived));
    let archived = |i| SessionSummary {
        archived_at: Some(NOW - i),
        ..pinned("", NOW)
    };
    let sessions: Vec<_> = (0..50).map(archived).collect();
    let next = Some(sessions[49].cursor());
    let page = Ok(SessionPage { sessions, next });
    let effects = sidebar.on_event(Event::PageLoaded(SessionFilter::Archived, page));
    assert_eq!(effects, []);
}

#[test]
fn neighbour_is_selected_after_the_view_changed() {
    let (mut sidebar, ids) = with_rows(3);
    assert_eq!(
        sidebar.act(&Action::Archive(ids[0])),
        [Effect::Archive(ids[0])]
    );
    sidebar.act(&Action::Show(SessionFilter::Archived));
    let effects = sidebar.on_event(Event::Moved(SessionSummary {
        id: ids[0],
        archived_at: Some(NOW),
        ..summary("a", NOW)
    }));
    assert!(effects.contains(&Effect::Open(Some(ids[1]))), "{effects:?}");
}

#[test]
fn deleting_the_last_archived_session_after_going_back_opens_an_active_one() {
    let (mut sidebar, ids) = with_rows(2);
    let archived = SessionSummary {
        archived_at: Some(NOW),
        ..summary("old", NOW)
    };
    let id = archived.id;
    sidebar.act(&Action::Show(SessionFilter::Archived));
    sidebar.on_event(Event::PageLoaded(
        SessionFilter::Archived,
        Ok(SessionPage {
            sessions: vec![archived],
            next: None,
        }),
    ));
    sidebar.act(&Action::Select(id));
    sidebar.act(&Action::ConfirmDelete(id));
    sidebar.act(&Action::Show(SessionFilter::Active));
    let effects = sidebar.on_event(Event::Deleted(id));
    assert!(effects.contains(&Effect::Open(Some(ids[0]))), "{effects:?}");
}

#[tokio::test]
async fn archiving_another_session_keeps_the_selection() {
    let mut f = abc(Os::current()).await;
    f.act(Action::Archive(f.id("b"))).await;
    assert_eq!(f.titles(), ["a", "c"]);
    assert_eq!(f.selected(), Some("a"));
    assert_eq!(f.opened.len(), 1);
}

#[tokio::test]
async fn archived_sessions_open_and_delete() {
    let mut f = abc(Os::current()).await;
    for title in ["b", "c"] {
        f.act(Action::Archive(f.id(title))).await;
    }
    f.act(Action::Show(SessionFilter::Archived)).await;
    f.click("c").await;
    assert_eq!(f.selected(), Some("c"));
    assert_eq!(f.opened.last(), Some(&Some(f.id("c"))));
    f.shortcut(Shortcut::RenameChat).await;
    assert!(f.sidebar().renaming().is_none(), "only active ones");

    f.shortcut(Shortcut::DeleteChat).await;
    f.click("Delete").await;
    assert_eq!(f.selected(), Some("b"));
    f.shortcut(Shortcut::DeleteChat).await;
    f.click("Delete").await;
    assert_eq!(f.selected(), None);
    assert_eq!(f.opened.last(), Some(&None));
    assert!(f.finds("No archived chats"));
    f.click("← Back").await;
    assert_eq!(f.selected(), Some("a"));
    assert!(f.finds("Archived (0)"));
}

#[tokio::test]
async fn delete_asks_and_cancel_is_the_default() {
    use crate::ui::confirm::DialogKey::{Press, Switch};
    for (keys, deletes) in [
        (&[Press][..], false),
        (&[Switch, Press], true),
        (&[Switch, Switch, Press], false),
    ] {
        let mut f = abc(Os::current()).await;
        let b = f.id("b");
        let effects = f.app.update(Message::Sidebar(Action::Delete(f.id("a"))));
        assert_eq!(effects, [app::Effect::Unfocus]);
        // Nothing else reacts.
        for ignored in [
            Message::Sidebar(Action::NewChat),
            Message::Sidebar(Action::Select(b)),
            Message::Sidebar(Action::Delete(b)),
            Message::Shortcut(f.window, Shortcut::NextChat),
        ] {
            assert_eq!(f.app.update(ignored.clone()), [], "{ignored:?}");
        }
        assert!(f.finds("Delete “a”?"));
        for &key in keys {
            f.send(Message::DialogKey(key)).await;
        }
        assert!(!f.finds("Delete “a”?"));
        let expected = if deletes {
            &["b", "c"][..]
        } else {
            &["a", "b", "c"]
        };
        assert_eq!(f.titles(), expected, "{keys:?}");
    }
}

#[tokio::test]
async fn confirmed_delete_removes_the_session() {
    let mut f = abc(Os::current()).await;
    let a = f.id("a");
    f.shortcut(Shortcut::DeleteChat).await;
    for text in [
        "Delete “a”?",
        "This permanently deletes the chat and its attachments.",
        "Cancel",
        "Delete",
    ] {
        assert!(f.finds(text), "{text}");
    }
    f.shortcut(Shortcut::Escape).await;
    assert_eq!(f.titles(), ["a", "b", "c"]);

    f.shortcut(Shortcut::DeleteChat).await;
    f.click("Delete").await;
    assert_eq!(f.titles(), ["b", "c"]);
    assert_eq!(f.selected(), Some("b"));
    assert!(f.store.session(a).await.is_err());
}

#[test]
fn delete_keys_edit_the_title_while_renaming() {
    let (mut sidebar, ids) = with_rows(1);
    assert_eq!(
        sidebar.action_for(Shortcut::DeleteChat),
        Some(Action::Delete(ids[0]))
    );
    sidebar.act(&Action::StartRename(ids[0]));
    assert_eq!(sidebar.action_for(Shortcut::DeleteChat), None);
}

#[tokio::test]
async fn escape_closes_one_thing_at_a_time() {
    let mut f = abc(Os::current()).await;
    let a = f.id("a");
    f.act(Action::SearchInput("a".into())).await;
    f.act(Action::OpenMenu(a)).await;
    f.shortcut(Shortcut::Escape).await;
    assert!(f.sidebar().menu().is_none());
    assert!(f.sidebar().search().is_active());
    f.shortcut(Shortcut::Escape).await;
    assert!(!f.sidebar().search().is_active());
}

/// From top to bottom.
fn assert_in_order(ui: &mut Simulator<'_, Message>, texts: &[&str]) {
    let mut last = 0.0;
    for text in texts {
        let y = ui.find(*text).expect(text).bounds().y;
        assert!(y > last, "{text}");
        last = y;
    }
}

/// Presses a mouse button on `text`.
fn press(ui: &mut Simulator<'_, Message>, text: &str, button: iced::mouse::Button) {
    let bounds = ui.find(text).unwrap().bounds();
    ui.point_at(bounds.center());
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        button,
    ))]);
}

#[tokio::test]
async fn right_click_opens_the_menu_of_the_view() {
    let mut f = abc(Os::current()).await;
    f.act(Action::Archive(f.id("c"))).await;
    for (filter, title, entries, others) in [
        (
            SessionFilter::Active,
            "b",
            &["Pin", "Rename", "Archive", "Delete"][..],
            &["Unarchive"][..],
        ),
        (
            SessionFilter::Archived,
            "c",
            &["Unarchive", "Delete"],
            &["Pin", "Rename", "Archive"],
        ),
    ] {
        f.act(Action::Show(filter)).await;
        let mut ui = f.ui();
        press(&mut ui, title, iced::mouse::Button::Right);
        let messages: Vec<_> = ui.into_messages().collect();
        assert!(
            matches!(&messages[..], [Message::Sidebar(Action::OpenMenu(id))] if *id == f.id(title)),
            "{messages:?}"
        );
        f.send_all(messages).await;
        for text in entries {
            assert!(f.finds(text), "{text}");
        }
        for text in others {
            assert!(!f.finds(text), "{text}");
        }
        // A click elsewhere only closes it.
        let mut ui = f.ui();
        ui.point_at(Point::new(600.0, 300.0));
        ui.simulate(iced_test::simulator::click());
        f.send_all(ui.into_messages().collect()).await;
        assert!(f.sidebar().menu().is_none());
    }
}

#[tokio::test]
async fn menu_entries_act_on_their_row() {
    let mut f = abc(Os::current()).await;
    f.act(Action::OpenMenu(f.id("b"))).await;
    f.click("Archive").await;
    assert_eq!(f.titles(), ["a", "c"]);
    f.act(Action::OpenMenu(f.id("c"))).await;
    f.click("Rename").await;
    assert_eq!(f.sidebar().renaming().unwrap().id, f.id("c"));
}

#[tokio::test]
async fn ctrl_click_opens_the_menu_only_on_macos() {
    let mut f = abc(Os::current()).await;
    let mut ui = f.ui();
    let ctrl = iced::keyboard::Event::ModifiersChanged(Modifiers::CTRL);
    ui.simulate([iced::Event::Keyboard(ctrl)]);
    ui.click("b").unwrap();
    f.send_all(ui.into_messages().collect()).await;
    let is_mac = Os::current() == Os::MacOs;
    assert_eq!(f.sidebar().menu().is_some(), is_mac);
    assert_eq!(f.selected(), Some(if is_mac { "a" } else { "b" }));
}

#[tokio::test]
async fn double_click_edits_the_title() {
    let mut f = abc(Os::current()).await;
    let mut ui = f.ui();
    ui.click("b").unwrap();
    ui.click("b").unwrap();
    f.send_all(ui.into_messages().collect()).await;
    assert_eq!(f.sidebar().renaming().unwrap().id, f.id("b"));
    let mut ui = f.ui();
    ui.click(iced_test::selector::id(RENAME_ID)).unwrap();
    ui.typewrite("x");
    ui.tap_key(Named::Enter);
    f.send_all(ui.into_messages().collect()).await;
    let title = &f.sidebar().active.rows[1].title;
    assert!(title.as_ref().unwrap().contains('x'), "{title:?}");
}

/// The button is always there for `find`, but drawn only on hover.
#[tokio::test]
async fn hover_shows_the_actions_button() {
    let f = abc(Os::current()).await;
    let dir = tempfile::tempdir().unwrap();
    let mut ui = f.ui();
    let image = dir.path().join("list");
    let same = |ui: &mut Simulator<'_, Message>| {
        let snapshot = ui.snapshot(&Theme::Light).unwrap();
        snapshot.matches_hash(&image).unwrap()
    };
    assert!(same(&mut ui), "creates the image");
    assert!(same(&mut ui));
    let row = ui.find("b").unwrap().bounds();
    ui.point_at(row.center());
    assert!(!same(&mut ui));

    // The first row's button.
    ui.click("⋯").unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(&messages[..], [.., Message::Sidebar(Action::OpenMenu(id))] if *id == f.id("a")),
        "{messages:?}"
    );
}

#[tokio::test]
async fn groups_and_rows_are_drawn_in_both_themes() {
    let mut f = Fixture::empty().await;
    let days_ago = |title, days| {
        // The app's clock is the system's here.
        let now = parley_core::clock::SystemClock.now();
        summary(title, now - days * DAY)
    };
    let rows = vec![
        days_ago("new", 0),
        days_ago("recent", 4),
        SessionSummary {
            title: None,
            ..days_ago("", 30)
        },
    ];
    f.app.update(Message::SidebarEvent(loaded(rows, None)));
    for theme in [Theme::Light, Theme::Dark] {
        let mut ui = f.ui();
        ui.snapshot(&theme).unwrap();
        let expected = [
            "Today",
            "new",
            "Previous 7 days",
            "recent",
            "Older",
            "New chat",
        ];
        assert_in_order(&mut ui, &expected);
        assert!(ui.find("Yesterday").is_err());
    }
}

#[tokio::test]
async fn keys_reach_the_list() {
    let mut f = abc(Os::current()).await;
    f.shortcut(Shortcut::NextChat).await;
    f.shortcut(Shortcut::NextChat).await;
    assert_eq!(f.selected(), Some("c"));
    assert_eq!(f.opened.len(), 3);
    f.shortcut(Shortcut::PreviousChat).await;
    assert_eq!(f.selected(), Some("b"));
    // Only from the main window.
    let about = window::Id::unique();
    f.send(Message::WindowOpened(WindowKind::About, about))
        .await;
    f.send(Message::Shortcut(about, Shortcut::NextChat)).await;
    assert_eq!(f.selected(), Some("b"));
}

/// Pages of a real store, scrolled to the end.
#[tokio::test]
async fn every_page_of_a_long_list_loads() {
    let mut f = Fixture::new(Os::current(), async |store| {
        for i in 0..120 {
            let session = store.create_session(SessionSettings::default());
            let id = session.await.unwrap().id;
            store.rename_session(id, i.to_string()).await.unwrap();
        }
    })
    .await;
    assert_eq!(f.titles().len(), 50);
    for _ in 0..3 {
        f.send(Message::SidebarEvent(Event::Scrolled(1e6))).await;
    }
    let expected: Vec<_> = (0..120).rev().map(|i| i.to_string()).collect();
    assert_eq!(f.titles(), expected);
}

#[tokio::test]
async fn a_click_that_ends_renaming_still_presses_its_button() {
    use iced::mouse::{
        Button,
        Event::{ButtonPressed, ButtonReleased},
    };
    let mut f = abc(Os::current()).await;
    let c = f.id("c");
    let y = f.ui().find("c").unwrap().bounds().center_y();
    // On its "⋯".
    let cursor = mouse::Cursor::Available(iced::Point::new(230.0, y));
    let mut screen = Screen::new().await;
    f.act(Action::StartRename(f.id("b"))).await;
    screen.show(&f.app, f.window, None, cursor, []);
    let press = iced::Event::Mouse(ButtonPressed(Button::Left));
    assert_eq!(
        screen.show(&f.app, f.window, None, cursor, [press]).len(),
        0
    );
    f.act(Action::RenameSubmit).await;
    let release = iced::Event::Mouse(ButtonReleased(Button::Left));
    let messages = screen.show(&f.app, f.window, None, cursor, [release]);
    assert!(
        matches!(&messages[..], [Message::Sidebar(Action::OpenMenu(id))] if *id == c),
        "{messages:?}"
    );
}

#[tokio::test]
async fn widgets_survive_every_change_of_the_list() {
    let mut f = Fixture::empty().await;
    let days_ago = |days| summary("chat", parley_core::clock::SystemClock.now() - days * DAY);
    let rows: Vec<_> = (0..60).map(days_ago).collect();
    let (first, last) = (rows[0].id, rows[59].id);
    let mut screen = Screen::new().await;
    screen.show(&f.app, f.window, None, mouse::Cursor::Unavailable, []);
    for step in [
        Message::SidebarEvent(loaded(rows, None)),
        Message::Sidebar(Action::StartRename(first)),
        Message::Sidebar(Action::RenameInput("x".into())),
        Message::Sidebar(Action::RenameSubmit),
        Message::Sidebar(Action::OpenMenu(first)),
        Message::Sidebar(Action::Delete(first)),
        Message::DialogChoice(crate::ui::confirm::Choice::Cancel),
        Message::SidebarEvent(Event::Scrolled(200.0)),
        Message::SidebarEvent(Event::Scrolled(400.0)),
        Message::SidebarEvent(Event::Scrolled(1e6)),
        Message::Sidebar(Action::StartRename(last)),
        Message::SidebarEvent(Event::Scrolled(0.0)),
        Message::SidebarEvent(Event::Deleted(first)),
        Message::Sidebar(Action::Show(SessionFilter::Archived)),
        Message::Sidebar(Action::Show(SessionFilter::Active)),
    ] {
        f.app.update(step);
        screen.show(&f.app, f.window, None, mouse::Cursor::Unavailable, []);
    }
}

#[tokio::test]
async fn title_field_keeps_the_focus_while_rows_move() {
    let mut f = Fixture::empty().await;
    let now = parley_core::clock::SystemClock.now();
    let rows: Vec<_> = (0..100).map(|i| summary("chat", now - i)).collect();
    let (edited, below) = (rows[30].id, rows[35].clone());
    let mut screen = Screen::new().await;
    f.app.update(Message::SidebarEvent(loaded(rows, None)));
    f.app
        .update(Message::SidebarEvent(Event::Scrolled(25.0 * ROW_HEIGHT)));
    f.app.update(Message::Sidebar(Action::StartRename(edited)));
    let mut focus = iced::advanced::widget::operation::focusable::focus::<()>(RENAME_ID.into());
    screen.show(
        &f.app,
        f.window,
        Some(&mut focus),
        mouse::Cursor::Unavailable,
        [],
    );
    let changes = [
        Event::Scrolled(27.0 * ROW_HEIGHT),
        Event::Scrolled(24.0 * ROW_HEIGHT),
        Event::Reread(SessionSummary {
            updated_at: now + 1,
            ..below
        }),
    ];
    // The app does not take the text over, but the cursor moves on.
    for (change, expected) in changes.into_iter().zip(["ychat", "cyhat", "chyat"]) {
        f.app.update(Message::SidebarEvent(change.clone()));
        let typed = iced_test::simulator::typewrite("y");
        let messages = screen.show(&f.app, f.window, None, mouse::Cursor::Unavailable, typed);
        assert!(
            messages.iter().any(
                |m| matches!(m, Message::Sidebar(Action::RenameInput(text)) if text == expected)
            ),
            "{change:?}: {messages:?}"
        );
    }
}
