//! The search field and its results.

use parley_core::domain::MessageId;
use parley_core::search::{Query, Span};
use parley_core::store::SearchHit;

use super::*;
use crate::testing::first_message;

fn input(text: &str) -> Action {
    Action::SearchInput(text.into())
}

fn spans(parts: &[(&str, bool)]) -> Vec<Span> {
    let spans = parts.iter().map(|&(text, is_match)| Span {
        text: text.into(),
        is_match,
    });
    spans.collect()
}

fn title_hit(title: &str) -> SearchHit {
    SearchHit {
        session: summary(title, NOW),
        title: spans(&[(title, true)]),
        message: None,
    }
}

fn message_hit(title: &str) -> SearchHit {
    let excerpt = spans(&[("with a ", false), ("match", true)]);
    SearchHit {
        title: spans(&[(title, false)]),
        message: Some((MessageId::generate(), excerpt)),
        ..title_hit(title)
    }
}

/// Types the text and returns the number it is known by.
fn type_text(sidebar: &mut Sidebar, text: &str) -> u64 {
    match sidebar.act(&input(text))[..] {
        [Effect::SearchLater(generation)] => generation,
        ref effects => panic!("{effects:?}"),
    }
}

/// With these results shown.
fn found(sidebar: &mut Sidebar, hits: Vec<SearchHit>) {
    let generation = type_text(sidebar, "match");
    let effects = sidebar.on_event(Event::Found(generation, Ok(hits)));
    assert_eq!(effects, [Effect::RevealResult]);
}

fn result_titles(sidebar: &Sidebar) -> Vec<&str> {
    let results = sidebar.search().results().unwrap();
    results.hits.iter().map(|hit| title(&hit.session)).collect()
}

#[tokio::test(start_paused = true)]
async fn search_starts_after_a_pause() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let task = perform(Effect::SearchLater(7), &store, &Settings::default());
    let (message, time) = first_message(task).await;
    assert_eq!(time.as_millis(), 200);
    assert!(matches!(
        message,
        Message::SidebarEvent(Event::SearchDue(7))
    ));
}

#[test]
fn only_the_latest_text_counts() {
    let (mut sidebar, _) = with_rows(1);
    let first = type_text(&mut sidebar, "one");
    let second = type_text(&mut sidebar, "two");
    assert_eq!(sidebar.on_event(Event::SearchDue(first)), []);
    let query = Query::new("two").unwrap();
    assert_eq!(
        sidebar.on_event(Event::SearchDue(second)),
        [Effect::Search(second, query)]
    );
    // The answers are out of order.
    sidebar.on_event(Event::Found(second, Ok(vec![title_hit("two")])));
    sidebar.on_event(Event::Found(first, Ok(vec![title_hit("one")])));
    sidebar.on_event(Event::Found(first, Err("late".into())));
    assert_eq!(result_titles(&sidebar), ["two"]);
    assert_eq!(sidebar.error(), None);

    // The old results stay until there are new ones.
    let third = type_text(&mut sidebar, "three");
    assert_eq!(result_titles(&sidebar), ["two"]);
    sidebar.on_event(Event::Found(third, Err("busy".into())));
    assert_eq!(sidebar.error(), Some("Could not search the chats: busy"));
    type_text(&mut sidebar, "thre");
    assert_eq!(sidebar.error(), None);

    // An answer after the search was left.
    let last = type_text(&mut sidebar, "four");
    sidebar.act(&Action::ClearSearch);
    assert_eq!(sidebar.on_event(Event::SearchDue(last)), []);
    sidebar.on_event(Event::Found(last, Ok(vec![title_hit("four")])));
    assert!(sidebar.search().results().is_none());
}

#[test]
fn blank_text_shows_the_list() {
    let (mut sidebar, ids) = with_rows(2);
    assert_eq!(sidebar.act(&input("  ")), []);
    assert!(!sidebar.search().is_active());
    found(&mut sidebar, vec![title_hit("x")]);
    assert_eq!(sidebar.act(&input(" ")), [Effect::ScrollTo(0.0)]);
    assert!(!sidebar.search().is_active() && sidebar.search().results().is_none());
    assert!(sidebar.is_selected(ids[0]));
}

#[test]
fn keys_choose_a_result() {
    let (mut sidebar, _) = with_rows(1);
    assert_eq!(sidebar.act(&Action::OpenHighlighted), []);
    let hits = vec![title_hit("x"), message_hit("y"), message_hit("z")];
    let ids: Vec<_> = hits.iter().map(|hit| hit.session.id).collect();
    let message = hits[1].message.as_ref().unwrap().0;
    found(&mut sidebar, hits);
    assert_eq!(
        sidebar.act(&Action::OpenHighlighted),
        [Effect::OpenMatch(ids[0], None), Effect::FocusSearch]
    );
    let highlighted = |sidebar: &Sidebar| sidebar.search().results().map(|r| r.highlighted);
    for (direction, expected) in [
        (Direction::Previous, 0),
        (Direction::Next, 1),
        (Direction::Next, 2),
        (Direction::Next, 2),
        (Direction::Previous, 1),
    ] {
        let effects = sidebar.act(&Action::StepResult(direction));
        assert_eq!(effects, [Effect::RevealResult]);
        assert_eq!(highlighted(&sidebar), Some(expected));
    }
    let open = [
        Effect::OpenMatch(ids[1], Some(message)),
        Effect::FocusSearch,
    ];
    assert_eq!(sidebar.act(&Action::OpenHighlighted), open);
    assert!(sidebar.is_selected(ids[1]));
    // Again, to go back to the match.
    assert_eq!(sidebar.act(&Action::OpenResult(ids[1])), open);
    sidebar.act(&Action::OpenResult(ids[2]));
    assert_eq!(highlighted(&sidebar), Some(2));
    assert_eq!(result_titles(&sidebar).len(), 3, "the search goes on");

    sidebar.on_event(Event::Deleted(ids[2]));
    assert_eq!(result_titles(&sidebar), ["x", "y"]);
    assert_eq!(highlighted(&sidebar), Some(1));
}

#[test]
fn the_list_comes_back_as_it_was() {
    let mut sidebar = sidebar();
    let rows = rows(100);
    let (first, last) = (rows[0].id, rows[99].clone());
    sidebar.on_event(loaded(rows, None));
    sidebar.on_event(Event::Resized(300.0));
    sidebar.on_event(Event::Scrolled(600.0));
    let hit = SearchHit {
        session: last.clone(),
        ..title_hit("")
    };
    found(&mut sidebar, vec![hit.clone()]);
    assert_eq!(
        sidebar.act(&Action::ClearSearch),
        [Effect::ScrollTo(600.0), Effect::DeselectSearch],
        "although the selected chat is out of view"
    );
    assert!(sidebar.is_selected(first));
    assert_eq!(sidebar.act(&Action::ClearSearch), []);

    // Another chat is open now.
    found(&mut sidebar, vec![hit]);
    sidebar.act(&Action::OpenHighlighted);
    let end = items_height(&sidebar.items()) - 300.0;
    assert_eq!(
        sidebar.act(&Action::ClearSearch),
        [Effect::ScrollTo(end), Effect::DeselectSearch]
    );
    assert!(sidebar.is_selected(last.id));
}

#[test]
fn enter_opens_no_result_of_another_text() {
    let (mut sidebar, _) = with_rows(1);
    found(&mut sidebar, vec![title_hit("old")]);
    let generation = type_text(&mut sidebar, "new");
    // Searches at once.
    let search = [Effect::Search(generation, Query::new("new").unwrap())];
    assert_eq!(sidebar.act(&Action::OpenHighlighted), search);
    // Only once.
    assert_eq!(sidebar.on_event(Event::SearchDue(generation)), []);
    assert_eq!(sidebar.act(&Action::OpenHighlighted), []);
    sidebar.on_event(Event::Found(generation, Err("busy".into())));
    assert!(sidebar.error().is_some());
    assert_eq!(sidebar.on_event(Event::SearchDue(generation)), search);
    let hit = title_hit("new");
    let id = hit.session.id;
    sidebar.on_event(Event::Found(generation, Ok(vec![hit])));
    assert_eq!(sidebar.error(), None);
    let effects = sidebar.act(&Action::OpenHighlighted);
    assert_eq!(effects[0], Effect::OpenMatch(id, None));
    // Replaced by others meanwhile.
    let gone = Action::OpenResult(SessionId::generate());
    assert_eq!(sidebar.act(&gone), []);
}

#[test]
fn selected_row_stays_in_view_when_the_window_shrinks() {
    let (mut sidebar, ids) = with_rows(20);
    sidebar.on_event(Event::Resized(700.0));
    sidebar.act(&Action::Select(ids[19]));
    for height in [200.0, 100.0] {
        let effects = sidebar.on_event(Event::Resized(height));
        assert!(matches!(effects[..], [Effect::ScrollTo(y)] if y > 0.0));
    }
}

/// The rows between load, so the list has no gap.
#[test]
fn opened_result_is_listed_although_not_loaded_yet() {
    let mut sidebar = sidebar();
    sidebar.on_event(Event::Resized(300.0));
    let rows = rows(120);
    let next = |row: usize| Some(rows[row].cursor());
    sidebar.on_event(loaded(rows[..50].to_vec(), next(49)));
    let old = SearchHit {
        session: rows[90].clone(),
        ..title_hit("")
    };
    let id = old.session.id;
    found(&mut sidebar, vec![old]);
    let effects = sidebar.act(&Action::OpenHighlighted);
    assert!(effects.contains(&Effect::Load(SessionFilter::Active, next(49))));
    let effects = sidebar.act(&Action::ClearSearch);
    let [Effect::ScrollTo(before), ..] = effects[..] else {
        panic!("{effects:?}");
    };
    // It stays in view although rows come above it.
    let effects = sidebar.on_event(loaded(rows[50..100].to_vec(), next(99)));
    assert!(matches!(effects[..], [Effect::ScrollTo(y), ..] if y > before));
    assert_eq!(sidebar.active.rows[..100], rows[..100]);
    assert_eq!(
        sidebar.action_for(Shortcut::RenameChat),
        Some(Action::StartRename(id))
    );
}

#[test]
fn shortcuts_for_the_list_rest_while_searching() {
    let (mut sidebar, ids) = with_rows(2);
    found(&mut sidebar, vec![]);
    for shortcut in [
        Shortcut::PreviousChat,
        Shortcut::NextChat,
        Shortcut::RenameChat,
        Shortcut::ArchiveChat,
        Shortcut::DeleteChat,
    ] {
        assert_eq!(sidebar.action_for(shortcut), None, "{shortcut:?}");
    }
    sidebar.act(&Action::ClearSearch);
    assert_eq!(
        sidebar.action_for(Shortcut::RenameChat),
        Some(Action::StartRename(ids[0]))
    );
}

#[test]
fn new_chats_end_the_search() {
    let (mut sidebar, _) = with_rows(1);
    found(&mut sidebar, vec![title_hit("x")]);
    assert_eq!(sidebar.act(&Action::NewChat), [Effect::Create]);
    sidebar.on_event(Event::Created(summary("new", NOW)));
    assert!(!sidebar.search().is_active());
    assert_eq!(sidebar.search().text(), "");
}

/// Three chats, one of them archived; the texts of two contain "bread".
async fn chats() -> Fixture {
    let mut f = abc(Os::current()).await;
    let (b, c) = (f.id("b"), f.id("c"));
    for id in [b, c] {
        let message = NewMessage::text(Role::User, "Baking bread at home");
        f.store.append_message(id, message).await.unwrap();
        // A later time for the next one.
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    f.act(Action::Archive(c)).await;
    f
}

impl Fixture {
    /// The messages of keys pressed in the search field, and whether it used
    /// the last one.
    fn keys(&self, keys: &[Named]) -> (Vec<Message>, bool) {
        let mut ui = self.ui();
        ui.click(iced_test::selector::id(SEARCH_ID)).unwrap();
        let mut used = false;
        for &key in keys {
            used = ui.tap_key(key) == iced::event::Status::Captured;
        }
        (ui.into_messages().collect(), used)
    }
}

#[tokio::test]
async fn shortcut_focuses_the_field() {
    let mut f = abc(Os::current()).await;
    let shortcut = Message::Shortcut(f.window, Shortcut::Search);
    assert_eq!(
        f.app.update(shortcut.clone()),
        [app::Effect::Sidebar(Effect::SelectSearch)]
    );
    f.act(Action::Delete(f.id("a"))).await;
    assert_eq!(f.app.update(shortcut), [], "not under a dialog");
}

#[tokio::test]
async fn results_replace_the_list() {
    let mut f = chats().await;
    let mut ui = f.ui();
    ui.click(iced_test::selector::id(SEARCH_ID)).unwrap();
    ui.typewrite("b");
    let typed: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(&typed[..], [Message::Sidebar(Action::SearchInput(text))] if text == "b"),
        "{typed:?}"
    );
    f.act(input("bread")).await;
    assert_eq!(result_titles(f.sidebar()), ["c", "b"]);
    for theme in [Theme::Light, Theme::Dark] {
        f.ui().snapshot(&theme).unwrap();
    }
    for text in ["b", "c", "Archived", "Today", "⚙ Settings"] {
        assert!(f.finds(text), "{text}");
    }
    for text in ["a", "+ New chat", "Archived (1)"] {
        assert!(!f.finds(text), "{text}");
    }
    let hint = "Searching titles only — type 3 or more characters to search messages";
    assert!(!f.finds(hint));

    let opened = f.opened.len();
    f.click("b").await;
    assert!(f.sidebar().is_selected(f.id("b")));
    assert_eq!(f.opened.len(), opened, "not as a chat of the list");
    let open = f.app.chat().open_chat().unwrap();
    assert_eq!(open.id, f.id("b"));

    f.act(input("br")).await;
    assert!(f.finds(hint) && f.finds("No chats match “br”"));
    f.act(input(" xyzzy ")).await;
    assert!(!f.finds(hint) && f.finds("No chats match “xyzzy”"));
    f.act(Action::ClearSearch).await;
    assert_eq!(f.titles(), ["a", "b"]);
    assert!(f.finds("+ New chat") && f.finds("a"));
}

#[tokio::test]
async fn keys_of_the_field() {
    let mut f = chats().await;
    // Leaves the field.
    let (messages, used) = f.keys(&[Named::Escape]);
    assert!(messages.is_empty() && used, "{messages:?}");
    f.act(input("bread")).await;
    let keys = [
        Named::ArrowDown,
        Named::ArrowUp,
        Named::Enter,
        Named::Escape,
    ];
    let (messages, used) = f.keys(&keys);
    assert!(used);
    assert!(
        matches!(
            messages[..],
            [
                Message::Sidebar(Action::StepResult(Direction::Next)),
                Message::Sidebar(Action::StepResult(Direction::Previous)),
                Message::Sidebar(Action::OpenHighlighted),
                Message::Sidebar(Action::ClearSearch),
            ]
        ),
        "{messages:?}"
    );
    // Without the focus they are for others.
    let mut ui = f.ui();
    ui.tap_key(Named::ArrowDown);
    assert_eq!(ui.into_messages().count(), 0);
}

#[tokio::test]
async fn escape_ends_the_search_last() {
    let mut f = chats().await;
    f.act(input("bread")).await;
    f.send(Message::OpenSettings).await;
    f.shortcut(Shortcut::Escape).await;
    assert!(!f.finds("Appearance"));
    assert!(f.sidebar().search().is_active());
    f.shortcut(Shortcut::Escape).await;
    assert!(!f.sidebar().search().is_active());
}

#[tokio::test]
async fn opening_a_result_leaves_settings() {
    let mut f = chats().await;
    f.send(Message::OpenSettings).await;
    f.act(input("xyzzy")).await;
    f.act(Action::OpenHighlighted).await;
    assert!(f.finds("Appearance"), "nothing to open");
    f.act(input("bread")).await;
    f.act(Action::OpenHighlighted).await;
    assert!(!f.finds("Appearance"));
}

#[tokio::test]
async fn cleared_field_can_be_typed_in() {
    use iced::advanced::widget::operation::{focusable, text_input};
    use iced::keyboard::Modifiers;
    use iced::mouse::Cursor;
    use iced_test::simulator::{press_key, typewrite};

    let mut f = chats().await;
    f.act(input("hel")).await;
    let mut screen = crate::testing::Screen::new().await;
    let mut focus = focusable::focus::<()>(SEARCH_ID.into());
    screen.show(&f.app, f.window, Some(&mut focus), Cursor::Unavailable, []);
    // Selected backwards.
    let mut end = text_input::move_cursor_to_end::<()>(SEARCH_ID.into());
    let mut home = press_key(Named::Home, None);
    if let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { modifiers, .. }) = &mut home {
        *modifiers = Modifiers::SHIFT;
    }
    screen.show(
        &f.app,
        f.window,
        Some(&mut end),
        Cursor::Unavailable,
        [home],
    );
    f.app.update(Message::Sidebar(Action::ClearSearch));
    let mut deselect = text_input::move_cursor_to::<()>(SEARCH_ID.into(), START);
    let typed = typewrite("x");
    let messages = screen.show(
        &f.app,
        f.window,
        Some(&mut deselect),
        Cursor::Unavailable,
        typed,
    );
    assert!(
        matches!(messages.last(), Some(Message::Sidebar(Action::SearchInput(text))) if text == "x"),
        "{messages:?}"
    );
}
