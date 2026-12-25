//! Parley desktop app: startup, lifecycle and UI.

pub mod app;
pub mod background;
pub mod geometry;
pub mod logging;
pub mod shortcut;
pub mod theme;
pub mod ui;

use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use iced::Task;
use parley_core::dirs::{APP_ID, AppDirs};
use parley_core::launch::LaunchOptions;
use parley_core::os::Os;
use parley_core::settings::SettingsStore;
use parley_platform::single_instance::{self, Instance, InstanceKey, Request};

use crate::app::{App, Deps, Message};
use crate::background::ShutdownHooks;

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

    // OS events (second launch, macOS Dock/Quit) arrive on other threads.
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
    let os_events = Arc::new(Mutex::new(Some(rx)));

    let result = iced::daemon(
        move || {
            #[cfg(target_os = "macos")]
            install_macos_hooks(tx.clone());
            let (mut app, effects) = App::boot(Deps {
                store: store.clone(),
                settings: settings.clone(),
                log_dir: dirs.log_dir(),
                background: launch.background,
                instance: instance.clone(),
                os: Os::current(),
                shutdown_hooks: ShutdownHooks::default(),
            });
            let events = os_events.lock().ok().and_then(|mut rx| rx.take());
            let task = Task::batch(
                [app.perform(effects)]
                    .into_iter()
                    .chain(events.map(Task::stream)),
            );
            (app, task)
        },
        |app: &mut App, message| {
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

#[cfg(target_os = "macos")]
fn install_macos_hooks(tx: futures::channel::mpsc::UnboundedSender<Message>) {
    use parley_platform::macos::{AppEvent, install_app_hooks};
    install_app_hooks(move |event| {
        let message = match event {
            AppEvent::Reopen => Message::Reopen,
            AppEvent::TerminateRequested => Message::TerminateRequested,
        };
        let _ = tx.unbounded_send(message);
    });
}
