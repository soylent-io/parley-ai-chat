//! Redraw times with the tiny-skia renderer (headless,
//! scale factor 2, including pixel readback). Manual measurement for
//! `docs/footprint.md`:
//!
//! `cargo test --release -p parley-app --test render_bench -- --ignored --nocapture`

use std::time::{Duration, Instant};

use iced::{Size, Theme};
use parley_app::app::{App, Deps, Effect, Message, WindowKind};
use parley_app::{geometry, sidebar};
use parley_core::dirs::AppDirs;
use parley_core::domain::SessionSettings;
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
