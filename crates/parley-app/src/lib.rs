//! Parley desktop app: startup, lifecycle and UI.

pub mod app;
pub mod background;
pub mod chat;
pub mod downloads;
pub mod geometry;
pub mod logging;
pub mod models;
mod new_chats;
mod providers;
mod requests;
mod reveal;
mod servers;
pub mod services;
pub mod shortcut;
pub mod sidebar;
#[cfg(test)]
mod testing;
pub mod theme;
pub mod tray;
pub mod ui;
pub mod updates;
mod window_icon;

use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use iced::Task;
use parley_core::dirs::{APP_ID, AppDirs, downloads_dir};
use parley_core::launch::LaunchOptions;
use parley_core::os::Os;
use parley_core::settings::SettingsStore;
use parley_platform::single_instance::{self, Instance, InstanceKey, Request};

use crate::app::{App, Deps, Message};
use crate::background::ShutdownHooks;
use crate::services::Services;
use crate::updates::releases::Releases;

pub fn run() -> ExitCode {
    let launch = LaunchOptions::from_env();
    let (dirs, key) = if let Some(profile) = &launch.profile_dir {
        if let Err(e) = std::fs::create_dir_all(profile) {
            eprintln!("cannot create profile dir {}: {e}", profile.display());
            return ExitCode::FAILURE;
        }
        (
            AppDirs::in_profile(profile),
            InstanceKey::in_profile(APP_ID, profile),
        )
    } else {
        let Some(dirs) = AppDirs::system() else {
            eprintln!("cannot determine the home directory");
            return ExitCode::FAILURE;
        };
        // Socket fallback location on Linux without `XDG_RUNTIME_DIR`.
        let _ = std::fs::create_dir_all(&dirs.data_dir);
        let key = InstanceKey::for_app(APP_ID, &dirs.data_dir);
        (dirs, key)
    };

    let (primary, instance_error) = match single_instance::acquire(&key) {
        Ok(Instance::Secondary) => return ExitCode::SUCCESS,
        Ok(Instance::Primary(primary)) => (Some(primary), None),
        Err(e) => (None, Some(e)),
    };

    if let Err(e) = logging::init(&dirs.log_dir()) {
        eprintln!("file logging disabled: {e}");
    }
    tracing::info!(version = ui::about::VERSION, ?launch, "starting");
    // Logged only now: there is no console on Windows.
    if let Some(e) = instance_error {
        eprintln!("single-instance check failed, continuing: {e}");
        tracing::warn!(error = %e, "single-instance check failed, continuing");
    }

    let store = SettingsStore::new(dirs.settings_file());
    let settings = store.load();

    // OS events (second launch, tray, macOS Dock/Quit) arrive on other threads.
    let (tx, rx) = futures::channel::mpsc::unbounded();
    let instance = primary.and_then(|primary| {
        let tx = tx.clone();
        primary
            .serve(move |request| {
                let message = match request {
                    Request::Activate => Message::Activate,
                    Request::CloseWindow => Message::CloseWindow(app::WindowKind::Main),
                };
                let _ = tx.unbounded_send(message);
            })
            .inspect_err(|e| tracing::warn!(error = %e, "single-instance listener failed"))
            .ok()
    });
    let updater = updater(&dirs, &launch, instance.is_some());
    let services = Services::system();
    let shutdown_hooks = shutdown_hooks(&services);
    let os_events = Arc::new(Mutex::new(Some(rx)));

    ui::fonts::apply(&settings.fonts);
    let result = iced::daemon(
        move || {
            #[cfg(target_os = "macos")]
            install_macos_hooks(tx.clone());
            let defaults = Deps::new(&dirs);
            let (mut app, effects) = App::boot(Deps {
                store: store.clone(),
                settings: settings.clone(),
                background: launch.background,
                services: services.clone(),
                updater: Some(updater.clone()),
                shutdown_hooks: shutdown_hooks.clone(),
                instance: instance.clone(),
                tray: tray_factory(tx.clone()),
                downloads_dir: downloads_dir().unwrap_or_else(|| defaults.downloads_dir.clone()),
                ..defaults
            });
            let events = os_events.lock().ok().and_then(|mut rx| rx.take());
            let task = Task::batch([
                separate_windows(),
                app.perform(effects),
                events.map_or_else(Task::none, Task::stream),
            ]);
            (app, task)
        },
        |app: &mut App, message| {
            #[cfg(target_os = "macos")]
            parley_platform::macos::add_settings_menu_item();
            let effects = app.update(message);
            app.perform(effects)
        },
        App::view,
    )
    .title(App::title)
    .theme(|app: &App, _| app.theme())
    .subscription(App::subscription)
    .run();

    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "UI failed");
            eprintln!("UI failed: {e}");
            ExitCode::FAILURE
        }
    };
    logging::flush();
    code
}

/// Removes what an earlier update left, unless another instance may be updating.
fn updater(dirs: &AppDirs, launch: &LaunchOptions, is_primary: bool) -> Arc<Releases> {
    let updater = Releases::new(dirs, launch.update_url.clone());
    if is_primary && launch.profile_dir.is_none() {
        updater.clean();
    }
    Arc::new(updater)
}

/// What Quit waits for.
fn shutdown_hooks(services: &Services) -> ShutdownHooks {
    let mut hooks = ShutdownHooks::default();
    let changes = services.clone();
    hooks.register(move || changes.clone().changes_finished().boxed());
    let mcp = services.mcp.clone();
    hooks.register(move || {
        let mcp = mcp.clone();
        async move { mcp.shutdown().await }.boxed()
    });
    hooks
}

/// macOS: a full-screen window would otherwise take in new ones as tabs.
fn separate_windows() -> Task<Message> {
    iced::window::allow_automatic_tabbing(false)
}

#[cfg(target_os = "macos")]
fn install_macos_hooks(tx: futures::channel::mpsc::UnboundedSender<Message>) {
    use parley_platform::macos::{AppEvent, install_app_hooks};
    install_app_hooks(ui::menu_name(), move |event| {
        let message = match event {
            AppEvent::Reopen => Message::Reopen,
            AppEvent::TerminateRequested => Message::TerminateRequested,
            AppEvent::About => Message::ShowWindow(app::WindowKind::About),
            AppEvent::Settings => Message::ShowWindow(app::WindowKind::Settings),
        };
        let _ = tx.unbounded_send(message);
    });
}

/// The platform tray, with its events sent into the OS event channel.
fn tray_factory(tx: futures::channel::mpsc::UnboundedSender<Message>) -> app::TrayFactory {
    Box::new(move || {
        let config = parley_platform::tray::Config {
            id: ui::SHORT_NAME.to_owned(),
            tooltip: ui::APP_NAME.to_owned(),
            icon: tray::icon(Os::current()),
        };
        parley_platform::tray::create(&config, move |event| {
            let _ = tx.unbounded_send(Message::Tray(event));
        })
    })
}
