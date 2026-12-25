//! Redraw times with the tiny-skia renderer (headless,
//! scale factor 2, including pixel readback). Manual measurement for
//! `docs/footprint.md`:
//!
//! `cargo test --release -p parley-app --test render_bench -- --ignored --nocapture`

use std::time::{Duration, Instant};

use iced::advanced::renderer::Headless;
use iced::{Size, Theme};
use iced_test::runtime::user_interface::{self, UserInterface};
use parley_app::app::{App, Deps, Effect, Message, WindowKind};
use parley_app::{chat, geometry, sidebar};
use parley_core::dirs::AppDirs;
use parley_core::domain::SessionSettings;
use parley_core::samples::add_long_chat;
use parley_core::store::Store;

#[test]
#[ignore = "manual benchmark"]
fn main_window_redraw_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(Deps::new(&AppDirs::in_profile(dir.path())));
    let id = iced::window::Id::unique();
    app.update(Message::WindowOpened(WindowKind::Main, id));

    for (label, size) in [
        ("1000x700 @2x", geometry::DEFAULT_SIZE),
        ("1920x1080 @2x (4K)", Size::new(1920.0, 1080.0)),
    ] {
        let mut ui = iced_test::Simulator::with_size(iced::Settings::default(), size, app.view(id));
        let times: Vec<Duration> = (0..30)
            .map(|_| {
                let start = Instant::now();
                ui.snapshot(&Theme::Light).unwrap();
                start.elapsed()
            })
            .collect();
        report(label, times);
    }
}

/// Scrolls through 5,000 sessions, drawing a frame every 40 rows.
#[tokio::test]
#[ignore = "manual benchmark"]
async fn long_session_list() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    for i in 0..5000 {
        let id = store.create_session(SessionSettings::default());
        let title = format!("Chat number {i} about something");
        store
            .rename_session(id.await.unwrap().id, title)
            .await
            .unwrap();
    }
    let mut app = App::new(Deps::new(&AppDirs::in_profile(dir.path())));
    let id = iced::window::Id::unique();
    app.update(Message::WindowOpened(WindowKind::Main, id));
    let mut effects = app.update(Message::ChatsOpened(Ok(store.clone())));

    let mut frames: Vec<Duration> = Vec::new();
    let mut updates: Vec<Duration> = Vec::new();
    println!("RSS before scrolling: {}", rss());
    for step in 0..=125_u8 {
        while let Some(effect) = effects.pop() {
            if let Effect::Sidebar(sidebar::Effect::Load(filter, after)) = effect {
                let page = store.list_sessions(filter, after, 50).await.unwrap();
                let loaded = sidebar::Event::PageLoaded(filter, Ok(page));
                effects.extend(app.update(Message::SidebarEvent(loaded)));
            }
        }
        let y = f32::from(step) * 40.0 * sidebar::ROW_HEIGHT;
        let start = Instant::now();
        effects = app.update(Message::SidebarEvent(sidebar::Event::Scrolled(y)));
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            geometry::DEFAULT_SIZE,
            app.view(id),
        );
        updates.push(start.elapsed());
        ui.point_at(iced::Point::new(100.0, 300.0));
        ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
            delta: iced::mouse::ScrollDelta::Pixels { x: 0.0, y: -y },
        })]);
        let start = Instant::now();
        ui.snapshot(&Theme::Light).unwrap();
        frames.push(start.elapsed());
    }
    assert!(app.sidebar().items().len() >= 5000, "all pages loaded");
    println!("RSS after scrolling: {}", rss());
    report("update and layout", updates);
    report("frame @2x", frames);
}

/// Opens and draws a chat with 200 messages.
#[tokio::test]
#[ignore = "manual benchmark"]
async fn long_chat() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let session = add_long_chat(&store).await.unwrap();
    let messages = store.list_messages(session).await.unwrap();
    let session = store.session(session).await.unwrap();
    let mut app = App::new(Deps::new(&AppDirs::in_profile(dir.path())));
    let id = iced::window::Id::unique();
    app.update(Message::WindowOpened(WindowKind::Main, id));
    app.update(Message::ChatsOpened(Ok(store)));
    let effects = app.update(Message::SessionOpened(Some(session.id)));
    let load = effects.iter().find_map(|effect| match effect {
        Effect::Chat(chat::Effect::Load(load, _)) => Some(*load),
        _ => None,
    });
    let loaded = chat::Event::Loaded(load.unwrap(), Ok((session, messages, vec![])));
    println!("RSS before opening: {}", rss());
    let start = Instant::now();
    app.update(Message::ChatEvent(loaded));
    report("parse", vec![start.elapsed()]);

    let ui = |app| {
        iced_test::Simulator::<Message>::with_size(
            iced::Settings::default(),
            geometry::DEFAULT_SIZE,
            app,
        )
    };
    let start = Instant::now();
    ui(app.view(id)).snapshot(&Theme::Light).unwrap();
    report("first view, layout and frame @2x", vec![start.elapsed()]);
    // As after each message: the widgets keep their state.
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::default(),
        iced::Pixels(14.0),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut cache = user_interface::Cache::new();
    let mut times = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        let view = app.view(id);
        let ui = UserInterface::build(view, geometry::DEFAULT_SIZE, cache, &mut renderer);
        times.push(start.elapsed());
        cache = ui.into_cache();
    }
    report("first view and layout", vec![times.remove(0)]);
    report("view and layout", times);
    let mut ui = ui(app.view(id));
    let times = (0..20).map(|_| {
        let start = Instant::now();
        ui.snapshot(&Theme::Light).unwrap();
        start.elapsed()
    });
    report("frame @2x", times.collect());
    println!("RSS: {}", rss());
}

fn report(label: &str, mut times: Vec<Duration>) {
    times.sort();
    println!(
        "{label}: median {:.1} ms, max {:.1} ms",
        times[times.len() / 2].as_secs_f64() * 1e3,
        times[times.len() - 1].as_secs_f64() * 1e3
    );
}

/// Of this process, as `ps` reports it.
fn rss() -> String {
    let pid = std::process::id().to_string();
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output();
    let kib = output.ok().and_then(|output| {
        let text = String::from_utf8(output.stdout).ok()?;
        text.trim().parse::<u64>().ok()
    });
    kib.map_or("unknown".into(), |kib| format!("{} MB", kib / 1024))
}
