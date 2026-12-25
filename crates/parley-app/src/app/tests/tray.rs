//! Tray lifecycle, menu and settings.

use super::*;

/// An app whose tray icon was requested; without `has_tray` creating it failed.
fn tray_app(os: Os, has_tray: bool) -> (App, Recorder, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let recorder = Recorder::default();
    let icon = recorder.clone();
    let mut app = App::new(Deps {
        os,
        tray: Box::new(move || {
            if has_tray {
                Ok(Box::new(icon))
            } else {
                Err(Unavailable::Failed("test".into()))
            }
        }),
        ..deps(&dir)
    });
    assert_eq!(app.update(Message::CreateTray), []);
    (app, recorder, dir)
}

/// The app still holds the icon.
fn is_held(icon: &Recorder) -> bool {
    Arc::strong_count(&icon.menus) > 1
}

fn pick(app: &mut App, id: &str) -> Vec<Effect> {
    app.update(Message::Tray(TrayEvent::Menu(id.into())))
}

fn host_changed(app: &mut App, present: bool) {
    assert_eq!(
        app.update(Message::Tray(TrayEvent::HostChanged(present))),
        []
    );
}

#[test]
fn icon_is_created_after_boot_with_the_menu() {
    let dir = tempfile::tempdir().unwrap();
    let recorder = Recorder::default();
    let icon = recorder.clone();
    let (mut app, _) = App::boot(Deps {
        tray: Box::new(move || Ok(Box::new(icon))),
        ..deps(&dir)
    });
    assert!(recorder.menus.lock().unwrap().is_empty());
    assert!(!app.has_tray());
    app.update(Message::CreateTray);
    assert_eq!(*recorder.menus.lock().unwrap(), [crate::tray::menu()]);
    assert!(app.has_tray());
}

#[test]
fn picks_and_clicks_with_a_closed_window() {
    let main = [Effect::OpenWindow(WindowKind::Main)];
    for os in Os::ALL {
        let app = || tray_app(os, true);
        assert_eq!(app().0.update(Message::Tray(TrayEvent::Activate)), main);
        assert_eq!(pick(&mut app().0, "open"), main);

        let (mut settings, ..) = app();
        assert_eq!(pick(&mut settings, "settings"), main);
        assert!(settings.settings_open);

        let (mut about, ..) = app();
        assert_eq!(
            pick(&mut about, "about"),
            [Effect::OpenWindow(WindowKind::About)]
        );
        assert_eq!(about.window(WindowKind::Main), WindowState::Closed);

        assert_eq!(pick(&mut app().0, "quit"), [Effect::StartQuitTimer]);
        assert_eq!(pick(&mut app().0, "unknown"), []);
    }
}

#[test]
fn picks_and_clicks_with_an_open_window() {
    let (mut app, _icon, _dir) = tray_app(Os::Windows, true);
    let id = open(&mut app);
    let focus = [Effect::FocusWindow(id)];
    assert_eq!(app.update(Message::Tray(TrayEvent::Activate)), focus);
    assert_eq!(pick(&mut app, "open"), focus);
    assert!(!app.settings_open);
    assert_eq!(pick(&mut app, "settings"), focus);
    assert!(app.settings_open);
    assert_eq!(
        pick(&mut app, "about"),
        [Effect::OpenWindow(WindowKind::About)]
    );
    assert_eq!(app.window(WindowKind::Main), WindowState::Open(id));
    assert_eq!(
        pick(&mut app, "quit"),
        [Effect::CloseWindow(id), Effect::StartQuitTimer]
    );
}

#[test]
fn settings_with_unusable_chats_shows_the_error() {
    let (mut app, _icon, _dir) = tray_app(Os::Windows, true);
    app.update(Message::ChatsOpened(Err("broken".into())));
    assert_eq!(
        pick(&mut app, "settings"),
        [Effect::OpenWindow(WindowKind::Main)]
    );
    let id = window::Id::unique();
    app.update(Message::WindowOpened(WindowKind::Main, id));
    assert!(finds(&app, id, "broken"));
    assert!(!finds(&app, id, "Settings"));
}

#[test]
fn closing_with_unusable_chats_quits() {
    for os in Os::ALL {
        let (mut app, _icon, _dir) = tray_app(os, true);
        app.update(Message::ChatsOpened(Err("broken".into())));
        let id = open(&mut app);
        assert_eq!(
            app.update(Message::CloseRequested(id)),
            [Effect::CloseWindow(id), Effect::StartQuitTimer],
            "{os:?}"
        );
    }
}

#[test]
fn settings_cancels_an_open_dialog() {
    let (mut app, _icon, _dir) = tray_app(Os::Windows, true);
    let id = open(&mut app);
    app.dialog = Some(Confirm {
        question: "Delete?".into(),
        details: "",
        confirm: "Delete",
        focused: Choice::Confirm,
        on_confirm: Message::Quit,
    });
    for (item, dialog) in [("open", true), ("settings", false)] {
        assert_eq!(pick(&mut app, item), [Effect::FocusWindow(id)]);
        assert_eq!(app.dialog.is_some(), dialog, "{item}");
    }
}

#[test]
fn quitting_removes_the_icon_before_the_exit() {
    let quits: [fn(window::Id) -> Message; 4] = [
        |_| Message::Quit,
        |_| Message::TerminateRequested,
        |_| Message::Tray(TrayEvent::Menu("quit".into())),
        Message::CloseRequested,
    ];
    for quit in quits {
        let (mut app, icon, _dir) = tray_app(Os::current(), true);
        app.update(Message::KeepRunningChanged(false));
        let id = open(&mut app);
        assert!(is_held(&icon));
        assert!(app.update(quit(id)).contains(&Effect::StartQuitTimer));
        assert!(!is_held(&icon));
        assert_eq!(pick(&mut app, "about"), [], "no window while quitting");
    }
}

#[test]
fn no_icon_is_created_while_quitting() {
    let (mut app, _dir) = app();
    app.update(Message::Quit);
    app.update(Message::CreateTray);
    assert!(!app.has_tray());
}

#[test]
fn closing_quits_after_the_tray_host_went_away() {
    let (mut app, _icon, _dir) = tray_app(Os::Linux, true);
    let id = open(&mut app);
    host_changed(&mut app, false);
    host_changed(&mut app, true);
    assert_eq!(
        app.update(Message::CloseRequested(id)),
        [Effect::CloseWindow(id)]
    );
    // Away while closed: keeps running, and a second launch reopens the window.
    host_changed(&mut app, false);
    assert_eq!(app.lifecycle, Lifecycle::Running);
    let id = open(&mut app);
    assert_eq!(
        app.update(Message::CloseRequested(id)),
        [Effect::CloseWindow(id), Effect::StartQuitTimer]
    );
}

#[test]
fn settings_offer_keep_running_or_explain_the_missing_tray() {
    use ui::settings::{KEEP_RUNNING_LABEL, NO_TRAY_HINT};
    let shows = |app: &mut App| {
        let id = open(app);
        app.update(Message::OpenSettings);
        let shown = [KEEP_RUNNING_LABEL, NO_TRAY_HINT].map(|text| finds(app, id, text));
        app.update(Message::CloseWindow(WindowKind::Main));
        shown
    };
    for (os, without_tray) in [
        (Os::MacOs, [true, false]),
        (Os::Windows, [false, false]),
        (Os::Linux, [false, true]),
    ] {
        let (mut app, _icon, _dir) = tray_app(os, true);
        assert_eq!(shows(&mut app), [true, false], "{os:?}");
        let (mut app, _icon, _dir) = tray_app(os, false);
        assert_eq!(shows(&mut app), without_tray, "{os:?}");
    }
    let (mut app, _icon, _dir) = tray_app(Os::Linux, true);
    host_changed(&mut app, false);
    assert_eq!(shows(&mut app), [false, true], "host went away");
}
