//! Quit flushes settings saved just before it.

use futures::StreamExt;
use parley_app::app::{App, Deps, Effect, Message};
use parley_core::dirs::AppDirs;
use parley_core::settings::ThemePreference;
use parley_core::worker;

#[tokio::test]
async fn settings_saved_before_quit_persist() {
    let dir = tempfile::tempdir().unwrap();
    let deps = Deps::new(&AppDirs::in_profile(dir.path()));
    let store = deps.store.clone();
    let mut app = App::new(deps);
    let mut core = Box::pin(worker::run(store.clone()));
    app.update(Message::Core(core.next().await.unwrap()));

    app.update(Message::ThemeChanged(ThemePreference::Dark));
    assert_eq!(app.update(Message::Quit), [Effect::StartQuitTimer]);

    // Drain the worker until it stops, feeding events back like iced does.
    let mut last = Vec::new();
    while let Some(event) = core.next().await {
        last = app.update(Message::Core(event));
    }
    assert_eq!(last, [Effect::Exit]);
    assert_eq!(store.load().theme, ThemePreference::Dark);
}
