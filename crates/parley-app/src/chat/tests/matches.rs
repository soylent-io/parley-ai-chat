//! Opening search results.

use super::*;
use crate::chat::tests::pane::with_messages;

/// Two chats; the first one, not open, has the message.
async fn two_chats() -> (Fixture, SessionId, MessageId) {
    let mut ids = None;
    let f = Fixture::new(with_endpoints(&["a"]), async |store| {
        let id = add_session(store, vec![user("bread"), reply("yes"), user("more")]).await;
        ids = Some((id, store.list_messages(id).await.unwrap()[0].id));
        std::thread::sleep(Duration::from_millis(2));
        add_session(store, vec![user("other")]).await;
    })
    .await;
    let (session, message) = ids.unwrap();
    (f, session, message)
}

fn highlight(f: &Fixture) -> Option<u64> {
    f.open().highlighted.map(|(_, number)| number)
}

#[tokio::test]
async fn search_leads_to_the_message() {
    let (mut f, session, message) = two_chats().await;
    f.take_effects();
    let action = sidebar::Action::SearchInput("BREAD".into());
    f.send(Message::Sidebar(action));
    f.until(|f| f.app.sidebar().search().results().is_some())
        .await;
    f.send(Message::Sidebar(sidebar::Action::OpenHighlighted));
    f.until(|f| f.open().id == session && f.open().settings.is_some())
        .await;
    assert!(f.open().is_highlighted(message));
    let [
        Effect::Load(..),
        Effect::ScrollToMatch,
        Effect::EndHighlightLater(number),
    ] = f.take_effects()[..]
    else {
        panic!("the focus stays in the search field");
    };
    assert!(!f.open().scroll.is_following(), "new text does not move it");
    let mut ui = f.ui();
    ui.find(iced_test::selector::id(MATCH_ID)).unwrap();
    drop(ui);

    f.send(Message::ChatEvent(Event::HighlightOver(number)));
    assert_eq!(highlight(&f), None);
    assert!(f.ui().find(iced_test::selector::id(MATCH_ID)).is_err());
}

#[tokio::test]
async fn title_match_opens_the_end() {
    let (mut f, session, _) = two_chats().await;
    let action = sidebar::Action::SearchInput("title".into());
    f.send(Message::Sidebar(action));
    f.take_effects();
    f.send(Message::MatchOpened(session, None));
    f.loaded().await;
    let effects = f.take_effects();
    assert!(matches!(
        effects[..],
        [Effect::Load(..), Effect::ScrollToEnd]
    ));
    assert_eq!(highlight(&f), None);
    f.send(Message::MatchOpened(session, None));
    assert_eq!(f.take_effects(), [], "it is open");
}

#[tokio::test]
async fn match_in_the_open_chat_is_shown_at_once() {
    let (mut f, session, message) = two_chats().await;
    f.show(session).await;
    f.send(at(200.0, 300.0));
    f.take_effects();
    f.send(Message::MatchOpened(session, Some(message)));
    let first = highlight(&f).unwrap();
    let shown = |number| [Effect::ScrollToMatch, Effect::EndHighlightLater(number)];
    assert_eq!(f.take_effects(), shown(first));
    f.send(Message::MatchOpened(session, Some(message)));
    let second = highlight(&f).unwrap();
    assert_eq!(f.take_effects(), shown(second));
    f.send(Message::ChatEvent(Event::HighlightOver(first)));
    assert_eq!(highlight(&f), Some(second), "of the first time");
    assert!(!f.open().scroll.is_following());
}

#[tokio::test]
async fn deleted_message_leads_to_the_end() {
    let (mut f, session, _) = two_chats().await;
    f.take_effects();
    let gone = Some(MessageId::generate());
    f.send(Message::MatchOpened(session, gone));
    f.loaded().await;
    assert!(f.take_effects().contains(&Effect::ScrollToEnd));
    assert!(f.open().scroll.is_following());
    f.send(at(200.0, 300.0));
    f.take_effects();
    f.send(Message::MatchOpened(session, gone));
    assert_eq!(f.take_effects(), [Effect::ScrollToEnd], "it is open");
}

#[tokio::test]
async fn failed_chat_is_loaded_again() {
    let (mut f, session, message) = two_chats().await;
    f.app.update(Message::MatchOpened(session, Some(message)));
    let load = f.open().load;
    let failed = Event::Loaded(load, Err("busy".into()));
    f.app.update(Message::ChatEvent(failed));
    assert!(f.open().error.is_some());
    f.send(Message::MatchOpened(session, Some(message)));
    f.loaded().await;
    assert!(f.open().error.is_none() && f.open().is_highlighted(message));
}

#[tokio::test]
async fn search_keeps_the_focus_when_settings_close() {
    let mut f = with_messages(vec![user("bread")]).await;
    let session = f.open().id;
    f.send(Message::Sidebar(sidebar::Action::SearchInput(
        "bread".into(),
    )));
    f.until(|f| f.app.sidebar().search().results().is_some())
        .await;
    f.send(Message::OpenSettings);
    f.take_effects();
    f.send(Message::Sidebar(sidebar::Action::OpenResult(session)));
    f.until(|f| f.open().highlighted.is_some()).await;
    let effects = f.take_effects();
    assert!(!effects.contains(&Effect::FocusComposer), "{effects:?}");
}

#[tokio::test(start_paused = true)]
async fn highlight_ends_after_two_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let effect = Effect::EndHighlightLater(3);
    let task = perform(effect, &store, &Services::in_memory(), &no_models());
    let (message, time) = first_message(task).await;
    assert_eq!(time.as_secs(), 2);
    assert!(matches!(
        message,
        Message::ChatEvent(Event::HighlightOver(3))
    ));
}

/// The frame of the highlight takes no space of its own.
#[tokio::test]
async fn nothing_moves_when_the_highlight_ends() {
    let mut f = with_messages(vec![user("bread"), user("below")]).await;
    let (session, message) = (f.open().id, f.open().messages[0].message.id);
    let place = |f: &Fixture| f.ui().find("below").unwrap().bounds();
    let before = place(&f);
    f.send(Message::MatchOpened(session, Some(message)));
    assert!(f.open().is_highlighted(message));
    assert_eq!(place(&f), before);
}
