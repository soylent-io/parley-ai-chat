//! Application state and lifecycle (`iced::daemon`).
//!
//! `update` returns [`Effect`]s instead of iced tasks so lifecycle decisions are
//! unit-testable; [`App::perform`] turns them into tasks.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use iced::{
    Element, Point, Rectangle, Size, Subscription, Task, Theme, Widget as _, keyboard, window,
};
use jiff::tz::TimeZone;
use parley_core::clock::{Clock, SystemClock};
use parley_core::dirs::AppDirs;
use parley_core::domain::{MessageId, SessionId};
use parley_core::mcp::ServerId;
use parley_core::os::Os;
use parley_core::settings::{
    FontSettings, Settings, SettingsStore, ThemePreference, WindowGeometry,
};
use parley_core::store::{self, Store, StoreError};
use parley_core::worker::{self, AppState, Command, SaveScope};
use parley_platform::display;
use parley_platform::single_instance::InstanceHandle;
use parley_platform::tray::{Recorder, Tray, TrayEvent, Unavailable};
use parley_update::install::AfterQuit;
use tokio::sync::mpsc::UnboundedSender;

use crate::background::{InFlight, ShutdownHooks};
use crate::chat::{self, Chat, Errand, MathWorker};
use crate::downloads::{self, Downloads};
use crate::models::{self, Models, Pick, Place};
use crate::new_chats;
use crate::providers::{self, Providers};
use crate::requests::{self, Requests};
use crate::servers::{self, Servers};
use crate::services::Services;
use crate::shortcut::Shortcut;
use crate::sidebar::{self, Sidebar};
use crate::tray::{self, MenuAction};
use crate::ui::confirm::{Choice, Confirm, DialogKey};
use crate::ui::settings::WindowSection;
use crate::updates::{self, Hold, Next, Updater, Updates};
use crate::{geometry, theme, ui};

mod origins;

/// How long Quit waits for the core worker and the shutdown hooks before exiting anyway.
pub const QUIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Moving or resizing the main window is saved this long after its last change.
const GEOMETRY_SAVE_DELAY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub enum Message {
    Core(worker::Event),
    /// Answer to [`Effect::OpenChats`]; the error text is for the user.
    ChatsOpened(Result<Store, String>),
    /// Show and focus the main window (second launch).
    Activate,
    /// macOS: the Dock icon was clicked.
    Reopen,
    /// macOS: Quit from the app menu, Dock or logout; needs a terminate reply.
    TerminateRequested,
    WindowOpened(WindowKind, window::Id),
    /// The window's close button; may quit ([`on_close_requested`]).
    CloseRequested(window::Id),
    /// Close this kind of window if it is open (About's Close button,
    /// single-instance `close-window` request, which never quits).
    CloseWindow(WindowKind),
    WindowClosed(window::Id),
    /// Answer to [`Effect::CheckUse`]: no field has the focus, no text is selected.
    MainUnused,
    /// It got or lost the focus.
    WindowFocus(window::Id, bool),
    /// Answer to [`Effect::ReadGeometry`].
    WindowPlaced(window::Id, Placement),
    WindowRescaled(window::Id, f32),
    WindowResized(window::Id, Size),
    WindowMoved(window::Id, Point),
    /// No move or resize for [`GEOMETRY_SAVE_DELAY`].
    GeometrySettled,
    OsThemeDetected(Theme),
    ThemeChanged(ThemePreference),
    KeepRunningChanged(bool),
    FontsChanged(FontSettings),
    ToolCallLimitChanged(u32),
    /// A second passed while the chat shows a running tool: draw the new time.
    Tick,
    ResizeSidebar(Resize),
    Providers(providers::Message),
    Servers(servers::Message),
    Requests(requests::Message),
    Models(models::Message),
    NewChats(Pick),
    Quit,
    /// Answer to [`Effect::RunShutdownHooks`].
    ShutdownHooksDone,
    QuitTimedOut,
    /// Open or focus a window.
    ShowWindow(WindowKind),
    /// A shortcut pressed in this window.
    Shortcut(window::Id, Shortcut),
    Sidebar(sidebar::Action),
    SidebarEvent(sidebar::Event),
    /// This session is now the one in the chat pane; `None` if there is none.
    SessionOpened(Option<SessionId>),
    /// A search result was opened: show this message of the session, or the
    /// session as usual if only its title matches.
    MatchOpened(SessionId, Option<MessageId>),
    /// This session got a message, a title or another change made elsewhere:
    /// updates its row in the sidebar.
    SessionChanged(SessionId),
    Chat(chat::Action),
    Downloads(downloads::Message),
    Updates(updates::Message),
    /// Files are dragged into, dropped on or dragged out of this window.
    Drag(window::Id, chat::Action),
    ChatEvent(chat::Event),
    /// A button of the dialog.
    DialogChoice(Choice),
    DialogKey(DialogKey),
    /// Create the tray icon; sent once, right after boot (the event loop runs).
    CreateTray,
    Tray(TrayEvent),
}

/// Of the sidebar, by dragging its edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resize {
    Start,
    To(f32),
    End,
    /// To the default width.
    Reset,
}

/// A window's geometry as read from the OS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub size: Size,
    pub position: Option<Point>,
    pub scale: f32,
    /// `App::geometry_events` when the reading started.
    pub as_of: u64,
}

impl Message {
    /// Whether it may uncover or move the tool cards in the chat, so that a click
    /// right after it was not meant for them.
    fn may_move_cards(&self) -> bool {
        if let Self::ChatEvent(event) = self {
            return event.may_move_cards();
        }
        !matches!(
            self,
            Self::Chat(
                chat::Action::DecideCall(..)
                    | chat::Action::AnswerSignIn(..)
                    | chat::Action::OpenLinkOfCard(_)
            )
                | Self::Core(_)
                // The first one of a save is handled with the others.
                | Self::Downloads(downloads::Message::Progress(..))
                | Self::GeometrySettled
                | Self::MainUnused
                // Follows each `WindowFocus`.
                | Self::OsThemeDetected(_)
                // `App::update_servers` knows more.
                | Self::Servers(servers::Message::Registry(_))
                | Self::SessionChanged(_)
                // `App::update` compares them.
                | Self::Requests(_)
                // The press that ends renaming may be for a card.
                | Self::Sidebar(sidebar::Action::RenameClick | sidebar::Action::RenameSubmit)
                | Self::SidebarEvent(_)
                | Self::Tick
                // `App::update` compares the banner.
                | Self::Updates(_)
                | Self::WindowFocus(..)
                | Self::WindowMoved(..)
                | Self::WindowPlaced(..)
        )
    }

    /// The variant's name: payloads may hold text that must not be logged.
    fn name(&self) -> String {
        let mut text = format!("{self:?}");
        let end = text.find(|c: char| !c.is_alphanumeric());
        text.truncate(end.unwrap_or(text.len()));
        text
    }
}

/// Side effects requested by [`App::update`].
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Open the chat store in the background.
    OpenChats,
    OpenWindow(WindowKind),
    FocusWindow(window::Id),
    /// Only if it is minimized.
    RestoreWindow(window::Id),
    CloseWindow(window::Id),
    /// Windows: give the window the exe's icon at its current DPI (once open, and
    /// when its DPI changes).
    SetWindowIcon(window::Id),
    /// Move, then read the geometry.
    MoveWindow(window::Id, Point),
    DetectTheme,
    ApplyFonts(FontSettings),
    /// Background launch: give focus back to the previously active app.
    ReturnFocus,
    StartQuitTimer,
    RunShutdownHooks,
    /// Right before the process ends.
    StartAfterQuit(AfterQuit),
    /// End the process.
    Exit,
    /// macOS: allow the pending `applicationShouldTerminate:`.
    ReplyTerminate,
    /// Ask for the window's size, position and scale ([`Message::WindowPlaced`]).
    ReadGeometry(window::Id),
    /// (Re)start the [`GEOMETRY_SAVE_DELAY`] timer.
    ScheduleGeometrySave,
    Sidebar(sidebar::Effect),
    /// Send [`Message::MainUnused`] if nothing in the main window is in use.
    CheckUse,
    /// Take the focus from every text field: keys must not reach them under a
    /// dialog.
    Unfocus,
    /// Deliver [`Message::CreateTray`] once the event loop runs.
    CreateTray,
    Providers(providers::Effect),
    Servers(servers::Effect),
    Requests(requests::Effect),
    /// Of the window, or of the app if none is open.
    RequestAttention(Option<window::Id>),
    Models(models::Effect),
    Chat(chat::Effect),
    Downloads(downloads::Effect),
    Updates(updates::Effect),
}

impl Effect {
    /// In the main window.
    fn takes_focus(&self) -> bool {
        match self {
            Self::Unfocus => true,
            Self::Sidebar(effect) => effect.takes_focus(),
            Self::Chat(effect) => effect.takes_focus(),
            _ => false,
        }
    }
}

/// The app's windows, at most one of each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    Main,
    Settings,
    About,
}

impl WindowKind {
    /// Every kind, in declaration order (`kind as usize` indexes [`Windows`]).
    const ALL: [Self; 3] = [Self::Main, Self::Settings, Self::About];

    fn title(self) -> &'static str {
        match self {
            Self::Main => ui::APP_NAME,
            Self::Settings => ui::settings::TITLE,
            Self::About => ui::about::TITLE,
        }
    }

    /// `saved` is the main window's last geometry.
    fn settings(self, saved: Option<WindowGeometry>) -> window::Settings {
        let ((size, position), min_size) = match self {
            Self::Main => (restore_geometry(saved), Some(geometry::MIN_SIZE)),
            Self::Settings => (
                (Size::new(680.0, 640.0), window::Position::default()),
                Some(Size::new(480.0, 320.0)),
            ),
            Self::About => ((Size::new(360.0, 440.0), window::Position::default()), None),
        };
        window::Settings {
            size,
            position,
            min_size,
            resizable: self != Self::About,
            exit_on_close_request: false,
            // Wayland app_id / X11 WM_CLASS: links the window to `<APP_ID>.desktop`
            // (icon and name in the dock and window switcher).
            #[cfg(target_os = "linux")]
            platform_specific: window::settings::PlatformSpecific {
                application_id: parley_core::dirs::APP_ID.to_owned(),
                ..Default::default()
            },
            // The small icon from creation on; `Effect::SetWindowIcon` adds the big one.
            #[cfg(windows)]
            icon: crate::window_icon::at_creation(),
            ..window::Settings::default()
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowState {
    #[default]
    Closed,
    Opening,
    Open(window::Id),
}

/// Each kind's state, indexed by `WindowKind as usize`.
#[derive(Debug, Clone, Copy, Default)]
struct Windows([WindowState; WindowKind::ALL.len()]);

impl Windows {
    fn get(&self, kind: WindowKind) -> WindowState {
        self.0[kind as usize]
    }

    fn set(&mut self, kind: WindowKind, state: WindowState) {
        self.0[kind as usize] = state;
    }

    fn kind_of(&self, id: window::Id) -> Option<WindowKind> {
        WindowKind::ALL
            .into_iter()
            .find(|&kind| self.get(kind) == WindowState::Open(id))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lifecycle {
    Running,
    Quitting(Pending),
    Done,
}

/// What Quit still waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pending {
    core: bool,
    hooks: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseAction {
    CloseWindow,
    Quit,
}

/// Without a tray icon only macOS (Dock) offers a way back to an app without
/// a window.
fn can_keep_running(os: Os, has_tray: bool) -> bool {
    os == Os::MacOs || has_tray
}

/// What closing the main window does.
fn on_close_requested(os: Os, keep_running: bool, has_tray: bool) -> CloseAction {
    if keep_running && can_keep_running(os, has_tray) {
        CloseAction::CloseWindow
    } else {
        CloseAction::Quit
    }
}

/// Creates the tray icon; called on the main thread after boot.
pub type TrayFactory = Box<dyn FnOnce() -> Result<Box<dyn Tray>, Unavailable>>;

enum TrayState {
    /// Not created yet (before [`Message::CreateTray`]).
    Pending(TrayFactory),
    Present {
        /// Dropping it removes the icon.
        _icon: Box<dyn Tray>,
        /// `false` while the Linux tray host is away and shows no icon.
        shown: bool,
    },
    /// Creation failed, or removed at quit.
    Absent,
}

/// Opens the chat store; blocks.
pub type OpenChats = Arc<dyn Fn() -> Result<Store, StoreError> + Send + Sync>;

/// The chat store.
#[derive(Debug, Clone)]
pub enum Chats {
    Opening,
    Open(Store),
    /// Why it could not be opened, for the user.
    Failed(String),
}

impl Chats {
    fn store(&self) -> Option<&Store> {
        match self {
            Self::Open(store) => Some(store),
            _ => None,
        }
    }
}

/// Everything [`App::new`] needs from the outside world.
pub struct Deps {
    /// The current one, except in tests.
    pub os: Os,
    pub store: SettingsStore,
    pub settings: Settings,
    pub open_chats: OpenChats,
    /// Shown when the chats cannot be opened.
    pub database: PathBuf,
    /// Shown in Settings.
    pub log_dir: PathBuf,
    /// Where files are saved until the user chooses another folder.
    pub downloads_dir: PathBuf,
    /// Open windows without taking focus.
    pub background: bool,
    /// Released on Quit so a relaunch during shutdown starts a fresh instance.
    pub instance: Option<InstanceHandle>,
    pub tray: TrayFactory,
    pub shutdown_hooks: ShutdownHooks,
    pub clock: Arc<dyn Clock>,
    /// Decides which day a chat belongs to.
    pub time_zone: fn() -> TimeZone,
    /// Keychain, network and browser.
    pub services: Services,
    /// `None`: the app does not update itself.
    pub updater: Option<Arc<dyn Updater>>,
}

impl Deps {
    /// Default settings, normal launch, a recording tray and keys kept in memory
    /// only (tests).
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            os: Os::current(),
            store: SettingsStore::new(dirs.settings_file()),
            settings: Settings::default(),
            open_chats: {
                let data_dir = dirs.data_dir.clone();
                Arc::new(move || Store::open(&data_dir))
            },
            database: store::database_path(&dirs.data_dir),
            log_dir: dirs.log_dir(),
            downloads_dir: dirs.data_dir.join("downloads"),
            background: false,
            instance: None,
            tray: Box::new(|| Ok(Box::new(Recorder::default()))),
            shutdown_hooks: ShutdownHooks::default(),
            clock: Arc::new(SystemClock),
            time_zone: TimeZone::system,
            services: Services::in_memory(),
            updater: None,
        }
    }
}

// Independent facts, not states of one machine.
#[allow(clippy::struct_excessive_bools)]
pub struct App {
    os: Os,
    windows: Windows,
    lifecycle: Lifecycle,
    /// macOS asked to terminate and waits for our reply.
    terminate_pending: bool,
    core: Option<UnboundedSender<Command>>,
    core_state: AppState,
    store: SettingsStore,
    settings: Settings,
    chats: Chats,
    open_chats: OpenChats,
    database: PathBuf,
    /// Settings changed before the core worker was ready, or saving failed.
    unsaved: Option<SaveScope>,
    save_error: Option<String>,
    /// Geometry of the open main window, once known.
    geometry: Option<geometry::Tracker>,
    /// Number of move, resize and scale events, to spot outdated readings.
    geometry_events: u64,
    /// The open main window was moved to its saved position (at most once).
    geometry_corrected: bool,
    origins: origins::Origins,
    /// Pending [`Message::GeometrySettled`]; dropping it cancels the timer.
    geometry_timer: Option<iced::task::Handle>,
    log_dir: PathBuf,
    /// Detected OS theme; `None` until detected.
    os_theme: Option<Theme>,
    background: bool,
    instance: Option<InstanceHandle>,
    tray: TrayState,
    /// Not tied to a window: replies keep streaming while none is open.
    in_flight: InFlight,
    /// Dropping one cancels it.
    errands: HashMap<Errand, iced::task::Handle>,
    shutdown_hooks: ShutdownHooks,
    sidebar: Sidebar,
    /// The sidebar's edge is being dragged.
    sidebar_resizing: bool,
    /// Where on the edge it was grabbed; `None` until the pointer moves.
    sidebar_grab: Option<f32>,
    /// The saved width when it was grabbed.
    sidebar_was: Option<f32>,
    chat: Chat,
    math: MathWorker,
    /// In the main window, which does not react otherwise while it is open.
    dialog: Option<Confirm>,
    /// Where the question of [`Servers`] covers the window, and what it is about.
    asked: Option<(WindowKind, ServerId, String)>,
    requests: Requests,
    /// The requests that belong to no chat cover the main window, and nothing covers
    /// them.
    has_sheet: bool,
    providers: Providers,
    servers: Servers,
    models: Models,
    downloads: Downloads,
    updates: Updates,
    /// An update starts the new version with it.
    after_quit: Option<AfterQuit>,
    services: Services,
}

impl App {
    pub fn new(deps: Deps) -> Self {
        let servers = Servers::new(deps.services.clone(), deps.clock.clone(), &deps.settings);
        Self {
            os: deps.os,
            windows: Windows::default(),
            lifecycle: Lifecycle::Running,
            terminate_pending: false,
            core: None,
            core_state: AppState::default(),
            store: deps.store,
            geometry: None,
            geometry_events: 0,
            geometry_corrected: false,
            origins: origins::Origins::default(),
            geometry_timer: None,
            settings: deps.settings,
            chats: Chats::Opening,
            open_chats: deps.open_chats,
            database: deps.database,
            unsaved: None,
            save_error: None,
            log_dir: deps.log_dir,
            os_theme: None,
            background: deps.background,
            instance: deps.instance,
            tray: TrayState::Pending(deps.tray),
            in_flight: InFlight::default(),
            errands: HashMap::new(),
            shutdown_hooks: deps.shutdown_hooks,
            chat: Chat::new(
                deps.clock.clone(),
                deps.services.tools.clone(),
                deps.services.mcp.clone(),
            ),
            math: MathWorker::new(deps.services.math.clone()),
            models: Models::new(deps.clock.clone(), deps.time_zone),
            downloads: Downloads::new(deps.clock.clone(), deps.time_zone, deps.downloads_dir),
            updates: Updates::new(deps.updater, deps.clock.clone()),
            after_quit: None,
            requests: Requests::new(deps.clock.clone()),
            has_sheet: false,
            sidebar: Sidebar::new(deps.clock, deps.time_zone),
            sidebar_resizing: false,
            sidebar_grab: None,
            sidebar_was: None,
            dialog: None,
            asked: None,
            providers: Providers::new(deps.services.clone()),
            servers,
            services: deps.services,
        }
    }

    /// Initial state plus the effects of launching: open the chats, create the
    /// tray icon and open the main window.
    pub fn boot(deps: Deps) -> (Self, Vec<Effect>) {
        let mut app = Self::new(deps);
        let mut effects = vec![Effect::OpenChats, Effect::CreateTray];
        effects.extend(app.show(WindowKind::Main));
        (app, effects)
    }

    pub fn window(&self, kind: WindowKind) -> WindowState {
        self.windows.get(kind)
    }

    pub fn core_state(&self) -> &AppState {
        &self.core_state
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn chats(&self) -> &Chats {
        &self.chats
    }

    pub fn sidebar(&self) -> &Sidebar {
        &self.sidebar
    }

    pub fn chat(&self) -> &Chat {
        &self.chat
    }

    #[cfg(test)]
    pub fn chat_mut(&mut self) -> &mut Chat {
        &mut self.chat
    }

    #[cfg(test)]
    pub(crate) fn servers(&self) -> &Servers {
        &self.servers
    }

    pub fn models(&self) -> &Models {
        &self.models
    }

    pub fn downloads(&self) -> &Downloads {
        &self.downloads
    }

    pub fn updates(&self) -> &Updates {
        &self.updates
    }

    /// `None` lets iced follow the system theme.
    pub fn theme(&self) -> Option<Theme> {
        theme::resolve(self.settings.theme, self.os_theme.clone())
    }

    /// With the `system` setting, the OS theme is re-read when a window opens
    /// or gains focus; no polling while no window is open.
    fn detect_theme(&self) -> Vec<Effect> {
        if self.settings.theme == ThemePreference::System {
            vec![Effect::DetectTheme]
        } else {
            vec![]
        }
    }

    pub fn update(&mut self, message: Message) -> Vec<Effect> {
        tracing::debug!(message = %message.name(), "update");
        let main = self.open_window(WindowKind::Main);
        let places = Place::ALL.map(|place| (place, self.shown_in(place)));
        let banner = self.updates.layout();
        let requests = self.requests_layout();
        let mut effects = self.handle(message);
        self.errands
            .retain(|errand, _| self.chat.waits_for(*errand));
        effects.extend(self.proceed_with_update());
        if self.updates.layout() != banner {
            self.chat.cards_moved();
        }
        if self.requests_layout() != requests {
            self.chat.cards_moved();
            let grown = self.chat.card_grew();
            effects.extend(self.chat_effects(grown));
        }
        self.show_question(&mut effects);
        self.show_sheet(&mut effects);
        if main.is_none() && self.open_window(WindowKind::Main).is_some() {
            effects.extend(self.show_chat(Chat::shown));
        }
        // iced does not tell when a model field goes away or an operation takes its focus.
        let is_unfocused = effects.iter().any(Effect::takes_focus);
        for (place, shown_in) in places {
            if (is_unfocused && place == Place::Chat) || self.shown_in(place) != shown_in {
                self.models.close(place);
            }
        }
        self.show_models();
        // Without a window nobody sees them.
        if self.open_window(WindowKind::Main).is_some() {
            let theme = self.theme().unwrap_or(Theme::Light);
            let [red, green, blue, _] = theme.palette().background.base.text.into_rgba8();
            let wanted = self.chat.request_formulas([red, green, blue]);
            effects.extend(wanted.map(Effect::Chat));
        }
        effects
    }

    /// The question may have come, gone or been uncovered.
    fn show_question(&mut self, effects: &mut Vec<Effect>) {
        let asked = self.servers.asks().and_then(|(id, identity, in_settings)| {
            let kind = if in_settings {
                WindowKind::Settings
            } else {
                WindowKind::Main
            };
            let is_covered = self.dialog.is_some() && kind == WindowKind::Main;
            (self.open_window(kind).is_some() && !is_covered)
                .then(|| (kind, id.clone(), identity.to_owned()))
        });
        if asked == self.asked {
            return;
        }
        self.chat.cards_moved();
        self.servers.question_shown();
        if matches!(asked, Some((WindowKind::Main, ..))) {
            effects.retain(|effect| !effect.takes_focus());
            effects.push(Effect::Unfocus);
        }
        self.asked = asked;
    }

    /// Of what servers ask for on the cards of the open chat.
    fn requests_layout(&self) -> requests::Layout {
        let open = self.chat.open_chat();
        self.requests.layout(open.map(|open| open.id))
    }

    /// As [`Self::show_question`], for the requests of servers.
    fn show_sheet(&mut self, effects: &mut Vec<Effect>) {
        let is_covered = self.dialog.is_some() || self.is_asked(WindowKind::Main);
        let has_sheet = self.open_window(WindowKind::Main).is_some()
            && !is_covered
            && self.requests.in_sheet().next().is_some();
        if has_sheet == self.has_sheet {
            return;
        }
        self.has_sheet = has_sheet;
        self.requests.sheet_moved();
        self.chat.cards_moved();
        if has_sheet {
            effects.retain(|effect| !effect.takes_focus());
            effects.push(Effect::Unfocus);
        } else {
            effects.extend(self.focus_main_field());
        }
    }

    fn is_asked(&self, kind: WindowKind) -> bool {
        self.asked
            .as_ref()
            .is_some_and(|(asked, ..)| *asked == kind)
    }

    /// Nothing else in the main window reacts.
    fn has_dialog(&self) -> bool {
        self.dialog.is_some() || self.is_asked(WindowKind::Main) || self.has_sheet
    }

    /// The window and the chat with this model field.
    fn shown_in(&self, place: Place) -> (Option<window::Id>, Option<SessionId>) {
        match place {
            Place::Chat => {
                let session = self.chat.open_chat().map(|open| open.id);
                (self.open_window(WindowKind::Main), session)
            }
            Place::NewChats => (self.open_window(WindowKind::Settings), None),
        }
    }

    fn open_window(&self, kind: WindowKind) -> Option<window::Id> {
        match self.windows.get(kind) {
            WindowState::Open(id) => Some(id),
            _ => None,
        }
    }

    /// The pickers offer the models of the endpoints that are chosen now.
    fn show_models(&mut self) {
        let open = self.chat.open_chat();
        // While a chat loads, the picker keeps what it has.
        if let Some(target) = open.and_then(|open| open.target(&self.settings)) {
            self.models.show(Place::Chat, Some(&target.endpoint.id));
        }
        let default = self.settings.default_endpoint();
        self.models.show(Place::NewChats, default.map(|e| &e.id));
    }

    fn handle(&mut self, message: Message) -> Vec<Effect> {
        if message.may_move_cards() {
            self.chat.cards_moved();
        }
        match message {
            Message::Core(event) => self.on_core_event(event),
            Message::ChatsOpened(result) => self.chats_opened(result),
            Message::Activate => self.show(WindowKind::Main),
            Message::Reopen => match self.open_window(WindowKind::Main) {
                // AppKit brings the windows forward in their order.
                Some(id) if !self.background && !self.is_last(WindowKind::Main) => {
                    vec![Effect::RestoreWindow(id)]
                }
                _ => self.show(WindowKind::Main),
            },
            Message::TerminateRequested => {
                self.terminate_pending = true;
                if self.lifecycle == Lifecycle::Done {
                    vec![Effect::ReplyTerminate]
                } else {
                    self.quit()
                }
            }
            Message::WindowOpened(_, id) if self.lifecycle != Lifecycle::Running => {
                vec![Effect::CloseWindow(id)]
            }
            Message::WindowOpened(kind, id) => self.window_opened(kind, id),
            Message::CloseRequested(id) => self.close_requested(id),
            Message::CloseWindow(kind) => match self.open_window(kind) {
                Some(id) if kind == WindowKind::Main => self.close_window(id),
                Some(id) => self.close_requested(id),
                None => vec![],
            },
            Message::WindowClosed(id) => self.forget_window(id),
            Message::MainUnused => self.focus_main_field(),
            Message::WindowFocus(id, has_focus) => self.window_focus(id, has_focus),
            Message::WindowPlaced(id, placement) => self.on_window_placed(id, &placement),
            Message::WindowRescaled(id, scale) => {
                let mut effects = vec![Effect::SetWindowIcon(id)];
                effects.extend(self.track_geometry(id, |g| {
                    g.rescaled(position_scale(scale));
                    false
                }));
                // The position reported before this event may use the old scale.
                if self.geometry.is_some() && self.is_main(id) {
                    effects.push(Effect::ReadGeometry(id));
                }
                effects
            }
            Message::WindowResized(id, size) => self.track_geometry(id, |g| g.resized(size)),
            Message::WindowMoved(id, position) => self.track_geometry(id, |g| g.moved(position)),
            Message::GeometrySettled => {
                self.save_geometry();
                vec![]
            }
            Message::OsThemeDetected(theme) => {
                self.os_theme = Some(theme);
                vec![]
            }
            Message::ThemeChanged(preference) => {
                self.settings.theme = preference;
                self.save(SaveScope::Settings);
                self.detect_theme()
            }
            Message::KeepRunningChanged(keep) => self.change_keep_running(keep),
            Message::FontsChanged(fonts) => self.change_fonts(fonts),
            Message::ToolCallLimitChanged(limit) => self.change_tool_call_limit(limit),
            Message::Tick => vec![],
            Message::ResizeSidebar(resize) => self.resize_sidebar(resize),
            Message::Providers(message) => self.update_providers(message),
            Message::Servers(message) => self.update_servers(message),
            Message::Requests(message) => self.update_requests(message),
            Message::Models(message) => {
                model_effects(self.models.update(message, &self.settings)).collect()
            }
            Message::NewChats(pick) => self.change_new_chats(pick),
            Message::Downloads(message) => self.update_downloads(message),
            Message::Updates(message) => self.update_updates(message),
            Message::Quit => self.quit(),
            Message::QuitTimedOut => self.quit_timed_out(),
            Message::ShutdownHooksDone => self.quit_step_done(|pending| pending.hooks = false),
            Message::ShowWindow(WindowKind::Settings) => self.open_settings(),
            Message::ShowWindow(kind) => self.show(kind),
            Message::Shortcut(id, shortcut) => self.on_shortcut(id, shortcut),
            Message::Sidebar(action) => self.on_sidebar_action(&action),
            Message::SidebarEvent(event) => self.on_sidebar_event(event),
            Message::SessionOpened(id) => self.show_chat(|chat| chat.open(id)),
            Message::MatchOpened(session, message) => {
                self.show_chat(|chat| chat.open_match(session, message))
            }
            // Nothing reaches the pane under a dialog.
            Message::Chat(_) if self.has_dialog() => vec![],
            Message::Chat(action) => self.on_chat_action(action),
            Message::Drag(id, action) => self.on_drag(id, action),
            Message::ChatEvent(event) => {
                let effects = self.chat.on_event(event, &self.settings);
                self.chat_effects(effects)
            }
            Message::SessionChanged(id) => vec![Effect::Sidebar(sidebar::Effect::Reread(id))],
            Message::DialogChoice(choice) => self.close_dialog(choice),
            Message::DialogKey(key) => self.on_dialog_key(key),
            Message::CreateTray => self.create_tray(),
            Message::Tray(event) => self.on_tray(&event),
        }
    }

    fn window_width(&self) -> f32 {
        let tracked = self.geometry.as_ref().map(geometry::Tracker::width);
        let saved = self.settings.window.map(|window| window.width);
        tracked.or(saved).unwrap_or(geometry::DEFAULT_SIZE.width)
    }

    fn change_fonts(&mut self, fonts: FontSettings) -> Vec<Effect> {
        self.settings.fonts = fonts.clone();
        self.save(SaveScope::Settings);
        vec![Effect::ApplyFonts(fonts)]
    }

    fn change_keep_running(&mut self, keep: bool) -> Vec<Effect> {
        self.settings.keep_running = keep;
        self.save(SaveScope::Settings);
        vec![]
    }

    fn change_tool_call_limit(&mut self, limit: u32) -> Vec<Effect> {
        self.settings.tools.max_calls_per_turn = limit;
        self.save(SaveScope::Settings);
        vec![]
    }

    fn resize_sidebar(&mut self, resize: Resize) -> Vec<Effect> {
        match resize {
            Resize::Start => {
                self.sidebar_resizing = true;
                self.sidebar_grab = None;
                self.sidebar_was = self.settings.sidebar_width;
            }
            Resize::To(x) if self.sidebar_resizing => {
                let window = self.window_width();
                let current = ui::sidebar::width(self.settings.sidebar_width, window);
                // It is in the divider, which starts at the sidebar's edge. The first
                // move may arrive late.
                let grab = (x - current).clamp(0.0, ui::sidebar::DIVIDER_WIDTH);
                let grab = *self.sidebar_grab.get_or_insert(grab);
                let width = ui::sidebar::width(Some(x - grab), window);
                if (width - current).abs() > f32::EPSILON {
                    self.settings.sidebar_width = Some(width);
                }
            }
            Resize::End if self.sidebar_resizing => {
                self.sidebar_resizing = false;
                if self.settings.sidebar_width != self.sidebar_was {
                    self.save(SaveScope::Settings);
                }
            }
            Resize::To(_) | Resize::End => {}
            Resize::Reset => {
                self.sidebar_resizing = false;
                self.settings.sidebar_width = None;
                self.save(SaveScope::Settings);
            }
        }
        vec![]
    }

    fn window_opened(&mut self, kind: WindowKind, id: window::Id) -> Vec<Effect> {
        self.windows.set(kind, WindowState::Open(id));
        if kind == WindowKind::Settings && matches!(self.chats, Chats::Failed(_)) {
            // First: opening the main window remembers the active app again.
            let mut effects = Vec::new();
            if self.background {
                effects.push(Effect::ReturnFocus);
            }
            effects.extend(self.replace_settings(id));
            return effects;
        }
        let mut effects = vec![Effect::SetWindowIcon(id)];
        effects.extend(self.detect_theme());
        if kind == WindowKind::Main {
            effects.push(Effect::ReadGeometry(id));
        }
        // macOS does not activate the app for a new window: opened while
        // another app is active, it would sit behind that app.
        effects.push(if self.background {
            Effect::ReturnFocus
        } else {
            Effect::FocusWindow(id)
        });
        effects
    }

    fn window_focus(&mut self, id: window::Id, has_focus: bool) -> Vec<Effect> {
        if !has_focus {
            self.origins.unfocused(id);
            return vec![];
        }
        self.origins.focused(id);
        self.detect_theme()
    }

    fn create_tray(&mut self) -> Vec<Effect> {
        let TrayState::Pending(factory) = std::mem::replace(&mut self.tray, TrayState::Absent)
        else {
            return vec![];
        };
        match factory() {
            Ok(mut icon) => {
                icon.set_menu(&tray::menu());
                self.tray = TrayState::Present {
                    _icon: icon,
                    shown: true,
                };
            }
            Err(reason) => tracing::warn!(%reason, "running without a tray icon"),
        }
        vec![]
    }

    fn has_tray(&self) -> bool {
        matches!(self.tray, TrayState::Present { shown: true, .. })
    }

    fn on_tray(&mut self, event: &TrayEvent) -> Vec<Effect> {
        let action = match event {
            TrayEvent::Activate => Some(MenuAction::OpenWindow),
            TrayEvent::Menu(id) => MenuAction::parse(id),
            TrayEvent::HostChanged(present) => {
                if let TrayState::Present { shown, .. } = &mut self.tray {
                    *shown = *present;
                }
                return vec![];
            }
        };
        match action {
            Some(MenuAction::OpenWindow) => self.show(WindowKind::Main),
            Some(MenuAction::Settings) => self.open_settings(),
            Some(MenuAction::About) => self.show(WindowKind::About),
            Some(MenuAction::Quit) => self.quit(),
            None => vec![],
        }
    }

    fn open_settings(&mut self) -> Vec<Effect> {
        if matches!(self.chats, Chats::Failed(_)) {
            // It says so; nothing else is reachable.
            return self.show(WindowKind::Main);
        }
        let mut effects = self.show(WindowKind::Settings);
        effects.extend(provider_effects(self.providers.refresh(&self.settings)));
        let mut servers = self.settings.mcp_servers.iter();
        if servers.any(|server| server.sign_in_url().is_some()) {
            effects.push(Effect::Servers(servers::Effect::LoadSignIns));
        }
        effects
    }

    /// With the error in the main window.
    fn replace_settings(&mut self, id: window::Id) -> Vec<Effect> {
        let mut effects = self.close_window(id);
        effects.extend(self.show(WindowKind::Main));
        effects
    }

    fn on_shortcut(&mut self, id: window::Id, shortcut: Shortcut) -> Vec<Effect> {
        match shortcut {
            Shortcut::Quit => self.quit(),
            Shortcut::CloseWindow => self.close_requested(id),
            Shortcut::Settings => self.open_settings(),
            Shortcut::Escape if self.windows.kind_of(id).is_some_and(|k| self.is_asked(k)) => {
                self.update_servers(servers::Message::Answer(false))
            }
            Shortcut::Escape if self.windows.kind_of(id) == Some(WindowKind::Settings) => {
                self.close_requested(id)
            }
            _ if !self.is_main(id) => vec![],
            Shortcut::Escape if self.dialog.is_some() => self.close_dialog(Choice::Cancel),
            Shortcut::Escape if self.has_sheet => match self.requests.escape(None) {
                Some(message) => self.update_requests(message),
                None => vec![],
            },
            _ if self.has_dialog() => vec![],
            // Pressed twice: what is below the answered request stays.
            Shortcut::Escape if !self.chat.takes_escape() => vec![],
            Shortcut::Escape => {
                if let Some(effects) = self.chat.dismiss() {
                    return self.chat_effects(effects);
                }
                if self.sidebar.dismiss() {
                    return vec![];
                }
                let open = self.chat.open_chat();
                let request = open.and_then(|open| self.requests.escape(Some(open.id)));
                if let Some(message) = request {
                    return self.update_requests(message);
                }
                self.on_sidebar_action(&sidebar::Action::ClearSearch)
            }
            _ => match self.sidebar.action_for(shortcut) {
                Some(action) => self.on_sidebar_action(&action),
                None => vec![],
            },
        }
    }

    fn on_sidebar_action(&mut self, action: &sidebar::Action) -> Vec<Effect> {
        // The search is cleared with Escape.
        let is_escape = matches!(action, sidebar::Action::ClearSearch);
        if self.has_dialog() || (is_escape && !self.chat.takes_escape()) {
            return vec![];
        }
        let effects = self.sidebar.act(action);
        self.sidebar_effects(effects)
    }

    fn on_sidebar_event(&mut self, event: sidebar::Event) -> Vec<Effect> {
        let deleted = match event {
            sidebar::Event::Deleted(id) => self.chat.forget(id),
            _ => vec![],
        };
        let mut effects = self.chat_effects(deleted);
        let changes = self.sidebar.on_event(event);
        effects.extend(self.sidebar_effects(changes));
        effects
    }

    fn on_drag(&mut self, id: window::Id, action: chat::Action) -> Vec<Effect> {
        let is_over_chat = self.is_main(id) && !self.has_dialog();
        let action = if is_over_chat {
            action
        } else {
            chat::Action::DragOver(false)
        };
        // Also below a dialog, or the hint stays.
        self.on_chat_action(action)
    }

    fn on_chat_action(&mut self, action: chat::Action) -> Vec<Effect> {
        use chat::Action;
        let is_escape = matches!(
            action,
            Action::StopByKey
                | Action::CancelEditByKey
                | Action::Sheet(chat::SheetAction::CloseMenu)
        );
        if matches!(action, Action::OpenLinkOfCard(_)) && self.chat.has_new_cards() {
            return vec![];
        }
        if is_escape && !self.chat.takes_escape() {
            return vec![];
        }
        let shows_models = match &action {
            Action::Pick(pick) => self.picked(Place::Chat, pick),
            Action::TogglePanel(chat::Panel::Params) => {
                self.chat.panel != Some(chat::Panel::Params)
            }
            _ => false,
        };
        let effects = self.chat.act(action, &self.settings);
        let mut effects = self.chat_effects(effects);
        let open = self.chat.open_chat().filter(|_| shows_models);
        if let Some(target) = open.and_then(|open| open.target(&self.settings)) {
            effects.extend(model_effects(self.models.refresh_if_old(target.endpoint)));
        }
        effects
    }

    fn change_new_chats(&mut self, pick: Pick) -> Vec<Effect> {
        let shows_models = self.picked(Place::NewChats, &pick);
        let before = self.settings.clone();
        new_chats::apply(pick, &mut self.settings);
        if let Some(endpoint) = self.settings.default_endpoint() {
            let old = before.endpoint(&endpoint.id);
            if old.is_some_and(|old| old.default_model != endpoint.default_model) {
                self.providers.default_model_changed(endpoint);
            }
        }
        if before != self.settings {
            self.save(SaveScope::Settings);
        }
        match self.settings.default_endpoint().filter(|_| shows_models) {
            Some(endpoint) => model_effects(self.models.refresh_if_old(endpoint)).collect(),
            None => vec![],
        }
    }

    /// Whether the picker shows the models of another endpoint now.
    fn picked(&mut self, place: Place, pick: &Pick) -> bool {
        if matches!(pick, Pick::Model(_)) {
            self.models.close(place);
        }
        matches!(pick, Pick::Endpoint(_))
    }

    /// Where the user types next.
    fn focus_main_field(&mut self) -> Vec<Effect> {
        let is_elsewhere = self.has_dialog() || self.sidebar.renaming().is_some();
        if self.open_window(WindowKind::Main).is_none() || is_elsewhere {
            vec![]
        } else if !self.chat.is_covered() && self.sidebar.search().is_active() {
            vec![Effect::Sidebar(sidebar::Effect::FocusSearch)]
        } else {
            self.show_chat(Chat::refocus)
        }
    }

    /// While searching the focus stays in the search field.
    fn show_chat(&mut self, show: impl FnOnce(&mut Chat) -> Vec<chat::Effect>) -> Vec<Effect> {
        let mut effects = show(&mut self.chat);
        if self.sidebar.search().is_active() {
            effects.retain(|effect| !effect.takes_focus());
        }
        self.chat_effects(effects)
    }

    fn chat_effects(&mut self, effects: Vec<chat::Effect>) -> Vec<Effect> {
        // What is typed belongs to the dialog or the title.
        let is_elsewhere = self.has_dialog() || self.sidebar.renaming().is_some();
        // The next message then knows what the model supports now.
        let starts = effects.iter().any(|e| matches!(e, chat::Effect::Start(..)));
        let effects = effects.into_iter().flat_map(|effect| match effect {
            effect if is_elsewhere && effect.takes_focus() => vec![],
            effect if self.chat.covers_target(&effect) => vec![],
            chat::Effect::AskResend { edited, deleted } => {
                let messages = if deleted == 1 { "message" } else { "messages" };
                self.dialog = Some(Confirm {
                    question: format!("Delete {deleted} later {messages} and resend?"),
                    details: "What is deleted cannot be brought back.",
                    confirm: "Delete and resend",
                    focused: Choice::Cancel,
                    on_confirm: Message::Chat(chat::Action::ConfirmEdit(edited)),
                });
                vec![Effect::Unfocus]
            }
            chat::Effect::SignIn(server) => {
                self.update_servers(servers::Message::SignIn(server, servers::Place::Chat))
            }
            chat::Effect::CancelSignIn(server) => {
                let place = Some(servers::Place::Chat);
                self.update_servers(servers::Message::CancelSignIn(server, place))
            }
            effect => {
                self.chat.focused += u64::from(effect.takes_focus());
                vec![Effect::Chat(effect)]
            }
        });
        let mut effects: Vec<_> = effects.collect();
        if starts {
            let open = self.chat.open_chat();
            if let Some(target) = open.and_then(|open| open.target(&self.settings)) {
                effects.extend(model_effects(self.models.refresh_if_old(target.endpoint)));
            }
        }
        effects
    }

    fn sidebar_effects(&mut self, effects: Vec<sidebar::Effect>) -> Vec<Effect> {
        let effects = effects.into_iter().flat_map(|effect| match effect {
            sidebar::Effect::Export(id, format) => {
                let subject = downloads::Subject::Session(id, format);
                self.update_downloads(downloads::Message::Save(subject))
            }
            sidebar::Effect::AskDelete { id, title } => {
                self.dialog = Some(Confirm {
                    question: format!("Delete “{title}”?"),
                    details: "This permanently deletes the chat and its attachments.",
                    confirm: "Delete",
                    focused: Choice::Cancel,
                    on_confirm: Message::Sidebar(sidebar::Action::ConfirmDelete(id)),
                });
                vec![Effect::Unfocus]
            }
            effect => vec![Effect::Sidebar(effect)],
        });
        effects.collect()
    }

    fn on_dialog_key(&mut self, key: DialogKey) -> Vec<Effect> {
        let Some(dialog) = self.dialog.as_mut() else {
            let answer = self.asked.is_some().then(|| self.servers.on_key(key));
            return match answer.flatten() {
                Some(answer) => self.update_servers(answer),
                None => vec![],
            };
        };
        match key {
            DialogKey::Switch => {
                dialog.focused = dialog.focused.other();
                vec![]
            }
            DialogKey::Press => {
                let choice = dialog.focused;
                self.close_dialog(choice)
            }
        }
    }

    fn close_dialog(&mut self, choice: Choice) -> Vec<Effect> {
        match (self.dialog.take(), choice) {
            (Some(dialog), Choice::Confirm) => self.update(dialog.on_confirm),
            // Back to the message being edited.
            (
                Some(Confirm {
                    on_confirm: Message::Chat(chat::Action::ConfirmEdit(_)),
                    ..
                }),
                Choice::Cancel,
            ) => self.chat_effects(vec![chat::Effect::FocusEditor]),
            _ => vec![],
        }
    }

    fn chats_opened(&mut self, result: Result<Store, String>) -> Vec<Effect> {
        match result {
            Ok(store) => {
                // Exiting does not wait for the store's thread.
                let pending = store.clone();
                self.shutdown_hooks
                    .register(move || pending.close().map(drop).boxed());
                self.chats = Chats::Open(store);
                let effects = self.sidebar.start();
                let mut effects = self.sidebar_effects(effects);
                effects.push(Effect::Models(models::Effect::Load));
                effects.push(Effect::Servers(servers::Effect::Launch));
                effects
            }
            Err(error) => {
                tracing::error!(
                    path = %self.database.display(),
                    %error,
                    "opening the chats failed"
                );
                self.chats = Chats::Failed(error);
                match self.open_window(WindowKind::Settings) {
                    Some(id) => self.replace_settings(id),
                    None => vec![],
                }
            }
        }
    }

    fn update_providers(&mut self, message: providers::Message) -> Vec<Effect> {
        let before = self.settings.clone();
        let effects = self.providers.update(message, &mut self.settings);
        if before != self.settings {
            self.save(SaveScope::Settings);
        }
        let mut performed = Vec::new();
        // First: an effect below may bring the new list.
        for old in before.endpoints {
            let new = self.settings.endpoint(&old.id);
            // Also while a new key is being stored, before the form is done.
            if new.is_none_or(|new| new.base_url != old.base_url) {
                performed.push(Effect::Models(self.models.forget(&old.id)));
            }
        }
        for effect in effects {
            let changes = match effect {
                providers::Effect::ModelsListed(id, models) => vec![self.models.set(id, models)],
                providers::Effect::ConnectionChanged(id) => match self.settings.endpoint(&id) {
                    Some(endpoint) => self.models.connection_changed(endpoint),
                    None => vec![],
                },
                effect => {
                    performed.push(Effect::Providers(effect));
                    continue;
                }
            };
            performed.extend(model_effects(changes));
        }
        performed
    }

    fn perform_requests(&mut self, effect: requests::Effect) -> Task<Message> {
        let listed = match &effect {
            requests::Effect::Run(_, run) => {
                self.models.known(&run.endpoint.id, &run.request.model)
            }
            _ => None,
        };
        let task = self.requests.perform(effect, &self.services, listed);
        task.map(Message::Requests)
    }

    fn update_requests(&mut self, message: requests::Message) -> Vec<Effect> {
        if message.is_escape() {
            self.chat.escaped();
        }
        let is_press = message.is_press();
        let layout = self.requests_layout();
        let context = requests::Context {
            settings: &self.settings,
            models: &self.models,
            chat: &self.chat,
        };
        let effects = self.requests.update(message, &context);
        let mut performed = Vec::new();
        for effect in effects {
            performed.extend(match effect {
                requests::Effect::AllowSampling(server) => {
                    self.update_servers(servers::Message::AllowSampling(server))
                }
                requests::Effect::Note(session, input) => {
                    let effects = self.chat.note_input(session, input);
                    self.chat_effects(effects)
                }
                requests::Effect::ShowModels(endpoint) => match self.settings.endpoint(&endpoint) {
                    Some(endpoint) => model_effects(self.models.refresh_if_old(endpoint)).collect(),
                    None => vec![],
                },
                requests::Effect::Attention => {
                    vec![Effect::RequestAttention(self.open_window(WindowKind::Main))]
                }
                effect => vec![Effect::Requests(effect)],
            });
        }
        if is_press && !self.has_dialog() && self.requests_layout() != layout {
            // The button or a field that is gone had the focus.
            performed.extend(self.focus_main_field());
        }
        performed
    }

    fn update_servers(&mut self, message: servers::Message) -> Vec<Effect> {
        let message = match message {
            servers::Message::Registry(event) => match requests::Message::of(event) {
                Ok(message) => return self.update_requests(message),
                Err(event) => servers::Message::Registry(event),
            },
            message => message,
        };
        // Only what is drawn in the main window: servers may report often.
        if let servers::Message::Registry(event) = &message
            && !matches!(event, parley_mcp::Event::Output(_))
            && self.chat.panel == Some(chat::Panel::Tools)
        {
            self.chat.cards_moved();
        }
        let (effects, has_changed) = self.servers.update(message, &mut self.settings);
        if has_changed {
            self.save(SaveScope::Settings);
        }
        let effects = effects.into_iter().flat_map(|effect| match effect {
            servers::Effect::SignInEnded(end) => self.sign_in_ended(&end),
            effect => vec![Effect::Servers(effect)],
        });
        effects.collect()
    }

    /// Calls may have waited for it. The browser is in front: comes back.
    fn sign_in_ended(&mut self, end: &servers::SignInEnd) -> Vec<Effect> {
        let waiting = self
            .chat
            .sign_in_ended(&end.server, end.is_signed_in, end.error.as_deref());
        let mut effects = self.chat_effects(waiting);
        if end.is_signed_in {
            let started_in = match end.place {
                servers::Place::Settings => WindowKind::Settings,
                servers::Place::Chat => WindowKind::Main,
            };
            let candidates = [started_in, WindowKind::Main, WindowKind::Settings];
            let window = candidates
                .into_iter()
                .find(|kind| self.open_window(*kind).is_some());
            effects.extend(window.map_or_default(|kind| self.show(kind)));
        }
        effects
    }

    fn update_downloads(&mut self, message: downloads::Message) -> Vec<Effect> {
        if self.downloads.adds_notice(&message) {
            self.chat.cards_moved();
        }
        let before = self.settings.downloads.clone();
        let effects = self.downloads.update(message, &mut self.settings);
        if before != self.settings.downloads {
            self.save(SaveScope::Settings);
        }
        effects.into_iter().map(Effect::Downloads).collect()
    }

    fn update_updates(&mut self, message: updates::Message) -> Vec<Effect> {
        if self.lifecycle != Lifecycle::Running {
            return vec![];
        }
        let of = |settings: &Settings| (settings.auto_update_check, settings.skipped_version);
        let before = of(&self.settings);
        let effects = self.updates.update(message, &mut self.settings);
        if before != of(&self.settings) {
            self.save(SaveScope::Settings);
        }
        effects.into_iter().map(Effect::Updates).collect()
    }

    /// What a restart now would cost the user. Whatever else it would cut off or lose
    /// has to be added here.
    fn restart_hold(&self) -> Option<Hold> {
        // Also one that a reply waits for: that is what there is to do.
        if self.servers.waits_for_browser() {
            Some(Hold::SignIn)
        } else if self.chat.is_working() || self.requests.is_open() {
            Some(Hold::Reply)
        } else if self.downloads.is_saving() {
            Some(Hold::Save)
        } else if self.chat.has_unsent()
            || self.sidebar.renaming().is_some()
            || self.providers.form.is_some()
            || self.servers.is_editing()
        {
            Some(Hold::Unsent)
        } else {
            None
        }
    }

    /// An update may have waited for what just ended.
    fn proceed_with_update(&mut self) -> Vec<Effect> {
        if self.lifecycle != Lifecycle::Running {
            return vec![];
        }
        let hold = self.updates.is_waiting().then(|| self.restart_hold());
        match self.updates.proceed(hold.flatten()) {
            Some(Next::Install(kind, file)) => {
                vec![Effect::Updates(updates::Effect::Install(kind, file))]
            }
            Some(Next::Restart(after_quit)) => {
                self.after_quit = Some(after_quit);
                self.shut_down()
            }
            None => vec![],
        }
    }

    fn is_main(&self, id: window::Id) -> bool {
        self.windows.kind_of(id) == Some(WindowKind::Main)
    }

    fn on_window_placed(&mut self, id: window::Id, placement: &Placement) -> Vec<Effect> {
        if !self.is_main(id) {
            return vec![];
        }
        if placement.as_of != self.geometry_events {
            // The window changed while it was being read.
            return vec![Effect::ReadGeometry(id)];
        }
        let &Placement {
            size,
            position,
            scale,
            ..
        } = placement;
        if let Some(tracker) = &mut self.geometry {
            tracker.rescaled(position_scale(scale));
            let resized = tracker.resized(size);
            let moved = position.is_some_and(|p| tracker.moved(p));
            return Self::schedule_geometry_save(resized || moved);
        }
        self.track_opened(id, placement, self.opening_correction(placement))
    }

    /// Where to move the just opened window: winit used the scale of the monitor
    /// the window was created on, which need not be the primary one.
    fn opening_correction(&self, placement: &Placement) -> Option<Point> {
        let new_scale = display::new_window_scale()?;
        let window::Position::Specific(requested) = restore_geometry(self.settings.window).1 else {
            return None;
        };
        geometry::correction(
            requested,
            new_scale,
            &display::monitor_scales(),
            placement.position?,
            placement.scale,
        )
    }

    /// Starts tracking from the first reading, or from the one after the
    /// correction, whose events must not count as changes.
    fn track_opened(
        &mut self,
        id: window::Id,
        placement: &Placement,
        correction: Option<Point>,
    ) -> Vec<Effect> {
        if let Some(to) = correction.filter(|_| !self.geometry_corrected) {
            self.geometry_corrected = true;
            return vec![Effect::MoveWindow(id, to)];
        }
        self.geometry = Some(geometry::Tracker::new(
            self.settings.window,
            placement.size,
            placement.position,
            position_scale(placement.scale),
        ));
        vec![]
    }

    /// Applies `change` to the main window's tracker and schedules a save if
    /// it reports a new geometry.
    fn track_geometry(
        &mut self,
        id: window::Id,
        change: impl FnOnce(&mut geometry::Tracker) -> bool,
    ) -> Vec<Effect> {
        if !self.is_main(id) {
            return vec![];
        }
        self.geometry_events += 1;
        let changed = self.geometry.as_mut().is_some_and(change);
        Self::schedule_geometry_save(changed)
    }

    fn schedule_geometry_save(changed: bool) -> Vec<Effect> {
        if changed {
            vec![Effect::ScheduleGeometrySave]
        } else {
            vec![]
        }
    }

    fn save_geometry(&mut self) {
        self.geometry_timer = None;
        let unsaved = self
            .geometry
            .as_mut()
            .and_then(geometry::Tracker::take_unsaved);
        if unsaved.is_some() {
            self.settings.window = unsaved;
            self.save(SaveScope::Window);
        } else {
            self.retry_save();
        }
    }

    fn on_core_event(&mut self, event: worker::Event) -> Vec<Effect> {
        match event {
            worker::Event::Ready(tx) => {
                self.core = Some(tx);
                self.retry_save();
                if matches!(self.lifecycle, Lifecycle::Quitting(_)) {
                    return self.stop_core();
                }
                vec![]
            }
            worker::Event::State(state) => {
                self.core_state = state;
                vec![]
            }
            worker::Event::SaveFailed(scope, error) => {
                self.save_error = Some(error);
                self.unsaved = self.unsaved.max(Some(scope));
                vec![]
            }
            worker::Event::Stopped => {
                self.core = None;
                self.quit_step_done(|pending| pending.core = false)
            }
        }
    }

    /// Opens or focuses the `kind` window.
    fn show(&mut self, kind: WindowKind) -> Vec<Effect> {
        match self.windows.get(kind) {
            _ if self.lifecycle != Lifecycle::Running => vec![],
            WindowState::Closed => {
                self.windows.set(kind, WindowState::Opening);
                vec![Effect::OpenWindow(kind)]
            }
            WindowState::Opening => vec![],
            // A background (dev/test) instance never takes focus.
            WindowState::Open(_) if self.background => vec![],
            WindowState::Open(id) => vec![Effect::FocusWindow(id)],
        }
    }

    /// Only the main or the last window can quit the app.
    fn close_requested(&mut self, id: window::Id) -> Vec<Effect> {
        let kind = self.windows.kind_of(id);
        // An unknown window is the main one if its `WindowOpened` is on the way.
        let is_main = kind == Some(WindowKind::Main)
            || (kind.is_none() && self.is_only_opening(WindowKind::Main));
        // Without chats the main window is of no use, and only a new start opens them again.
        let keep_running = self.settings.keep_running && !matches!(self.chats, Chats::Failed(_));
        let quits = if is_main {
            on_close_requested(self.os, keep_running, self.has_tray()) == CloseAction::Quit
        } else {
            // The setting may have changed since the main window was closed.
            !self.settings.keep_running && kind.is_some_and(|kind| self.is_last(kind))
        };
        if quits {
            self.quit()
        } else {
            self.close_window(id)
        }
    }

    fn is_last(&self, kind: WindowKind) -> bool {
        let mut others = WindowKind::ALL.into_iter().filter(|&other| other != kind);
        others.all(|other| self.window(other) == WindowState::Closed)
    }

    fn is_only_opening(&self, kind: WindowKind) -> bool {
        WindowKind::ALL
            .into_iter()
            .all(|other| (self.window(other) == WindowState::Opening) == (other == kind))
    }

    /// Remembers the app in front before the window is shown.
    fn note_origin(&mut self, id: window::Id) {
        // A background instance gives the focus back at once.
        if !self.background {
            let front = parley_platform::focus::other_app_in_front();
            self.origins.shown(id, front);
        }
    }

    /// The app to go back to before the window closes. Without other windows, or
    /// when Parley ends, macOS does it.
    fn close_to(&mut self, id: window::Id) -> Option<i32> {
        let app = self.origins.take(id)?;
        let is_open = |kind: WindowKind| matches!(self.window(kind), WindowState::Open(_));
        let goes_on = self.lifecycle == Lifecycle::Running;
        (goes_on && WindowKind::ALL.into_iter().any(is_open)).then_some(app)
    }

    fn close_window(&mut self, id: window::Id) -> Vec<Effect> {
        let mut effects = self.forget_window(id);
        effects.push(Effect::CloseWindow(id));
        effects
    }

    fn forget_window(&mut self, id: window::Id) -> Vec<Effect> {
        let Some(kind) = self.windows.kind_of(id) else {
            return vec![];
        };
        self.windows.set(kind, WindowState::Closed);
        if kind == WindowKind::Settings {
            self.servers.settings_closed();
            self.updates.settings_closed();
        }
        match kind {
            WindowKind::Main => {}
            // The button that opened it may have taken the focus.
            WindowKind::Settings if self.open_window(WindowKind::Main).is_some() => {
                return vec![Effect::CheckUse];
            }
            WindowKind::Settings | WindowKind::About => return vec![],
        }
        self.save_geometry();
        // Before the width of the window is forgotten.
        self.resize_sidebar(Resize::End);
        self.geometry = None;
        self.geometry_corrected = false;
        self.dialog = None;
        let effects = self.sidebar.window_closed();
        self.sidebar_effects(effects)
    }

    /// The core worker is the only settings writer; changes made before it is
    /// ready are sent once it is.
    fn save(&mut self, scope: SaveScope) {
        // Include what is still unsaved.
        let scope = self.unsaved.map_or(scope, |unsaved| unsaved.max(scope));
        let command = match (scope, self.settings.window) {
            (SaveScope::Window, Some(window)) => Command::SaveWindow(window),
            _ => Command::SaveSettings(Box::new(self.settings.clone())),
        };
        self.save_error = None;
        let sent = self
            .core
            .as_ref()
            .is_some_and(|tx| tx.send(command).is_ok());
        self.unsaved = (!sent).then_some(scope);
    }

    fn retry_save(&mut self) {
        if let Some(scope) = self.unsaved {
            self.save(scope);
        }
    }

    /// The user quits: also an app that restarts for an update stays closed then.
    fn quit(&mut self) -> Vec<Effect> {
        self.after_quit = None;
        self.shut_down()
    }

    fn shut_down(&mut self) -> Vec<Effect> {
        if self.lifecycle != Lifecycle::Running {
            return vec![];
        }
        let hooks = !self.shutdown_hooks.is_empty();
        self.lifecycle = Lifecycle::Quitting(Pending { core: true, hooks });
        let unsaved = self.chat.quit();
        self.in_flight.abort_all();
        self.errands.clear();
        self.providers.stop();
        self.servers.stop();
        self.requests.stop();
        self.downloads.cancel_all();
        self.updates.stop();
        if let Some(instance) = &self.instance {
            instance.release();
        }
        // Before the process exits, or Windows keeps showing a dead icon.
        self.tray = TrayState::Absent;
        // Before the hook that waits for the store.
        let mut effects = self.chat_effects(unsaved);
        for kind in WindowKind::ALL {
            if let Some(id) = self.open_window(kind) {
                effects.extend(self.close_window(id));
            }
        }
        self.retry_save();
        effects.push(Effect::StartQuitTimer);
        if hooks {
            effects.push(Effect::RunShutdownHooks);
        }
        // Without a core yet, `Ready` stops it.
        if self.core.is_some() {
            effects.extend(self.stop_core());
        }
        effects
    }

    /// Commands run in order, so pending settings writes finish before `Stopped`.
    fn stop_core(&mut self) -> Vec<Effect> {
        if self
            .core
            .as_ref()
            .is_some_and(|tx| tx.send(Command::Quit).is_ok())
        {
            vec![]
        } else {
            self.quit_step_done(|pending| pending.core = false)
        }
    }

    /// Updates what Quit waits for and exits once nothing is left.
    fn quit_step_done(&mut self, done: impl FnOnce(&mut Pending)) -> Vec<Effect> {
        let Lifecycle::Quitting(pending) = &mut self.lifecycle else {
            return vec![];
        };
        done(pending);
        if pending.core || pending.hooks {
            return vec![];
        }
        self.finish_quit()
    }

    fn quit_timed_out(&mut self) -> Vec<Effect> {
        let Lifecycle::Quitting(pending) = self.lifecycle else {
            return vec![];
        };
        tracing::warn!(?pending, "shutdown did not finish in time; exiting anyway");
        self.finish_quit()
    }

    fn finish_quit(&mut self) -> Vec<Effect> {
        self.lifecycle = Lifecycle::Done;
        let start = self.after_quit.take().map(Effect::StartAfterQuit);
        let end = if self.terminate_pending {
            Effect::ReplyTerminate
        } else {
            Effect::Exit
        };
        start.into_iter().chain([end]).collect()
    }

    fn read_geometry(&self, id: window::Id) -> Task<Message> {
        let as_of = self.geometry_events;
        window::size(id).then(move |size| {
            window::position(id).then(move |position| {
                window::scale_factor(id).map(move |scale| {
                    let placement = Placement {
                        size,
                        position,
                        scale,
                        as_of,
                    };
                    Message::WindowPlaced(id, placement)
                })
            })
        })
    }

    /// Turns effects into iced tasks.
    pub fn perform(&mut self, effects: Vec<Effect>) -> Task<Message> {
        Task::batch(effects.into_iter().map(|effect| match effect {
            Effect::OpenChats => {
                Task::perform(open_chats(self.open_chats.clone()), Message::ChatsOpened)
            }
            Effect::OpenWindow(kind) => {
                if self.background {
                    parley_platform::focus::remember_frontmost_app();
                }
                let (id, open) = window::open(kind.settings(self.settings.window));
                self.note_origin(id);
                open.map(move |id| Message::WindowOpened(kind, id))
            }
            Effect::FocusWindow(id) => self.focus_window(id),
            Effect::CloseWindow(id) => match self.close_to(id) {
                Some(app) => origins::go_back(app).chain(window::close(id)),
                None => window::close(id),
            },
            Effect::SetWindowIcon(id) => crate::window_icon::set(id),
            Effect::MoveWindow(id, to) => window::move_to(id, to).chain(self.read_geometry(id)),
            Effect::ApplyFonts(fonts) => {
                ui::fonts::apply(&fonts);
                Task::none()
            }
            Effect::DetectTheme => Task::perform(detect_theme(), Message::OsThemeDetected),
            Effect::ReturnFocus => {
                parley_platform::focus::restore_frontmost_app();
                Task::none()
            }
            Effect::StartQuitTimer => {
                Task::perform(tokio::time::sleep(QUIT_TIMEOUT), |()| Message::QuitTimedOut)
            }
            Effect::RunShutdownHooks => Task::perform(self.shutdown_hooks.clone().run(), |()| {
                Message::ShutdownHooksDone
            }),
            Effect::StartAfterQuit(after_quit) => {
                updates::start(&after_quit);
                Task::none()
            }
            // Not `iced::exit`: leaving the event loop waits without limit for
            // blocking calls, which may hang.
            Effect::Exit => {
                tracing::info!("exiting");
                crate::logging::flush();
                std::process::exit(0)
            }
            Effect::ReplyTerminate => {
                // AppKit exits the process inside this call.
                tracing::info!("exiting");
                crate::logging::flush();
                #[cfg(target_os = "macos")]
                parley_platform::macos::reply_to_terminate();
                Task::none()
            }
            Effect::ReadGeometry(id) => self.read_geometry(id),
            Effect::RestoreWindow(id) => window::is_minimized(id).then(move |minimized| {
                if minimized == Some(true) {
                    window::minimize(id, false).chain(window::gain_focus(id))
                } else {
                    Task::none()
                }
            }),
            Effect::CheckUse => ui::in_use().then(|is_used| {
                if is_used {
                    Task::none()
                } else {
                    Task::done(Message::MainUnused)
                }
            }),
            // Focusing a widget that does not exist leaves none focused.
            Effect::Unfocus => ui::focus(iced::widget::Id::unique()),
            Effect::Sidebar(effect) => match &self.chats {
                Chats::Open(store) => sidebar::perform(effect, store, &self.settings),
                _ => Task::none(),
            },
            Effect::Chat(effect) => self.perform_chat(effect),
            Effect::Downloads(effect) => self.perform_download(effect),
            Effect::Updates(effect) => self.perform_update(effect),
            Effect::CreateTray => Task::done(Message::CreateTray),
            Effect::Models(effect) => {
                models::perform(effect, self.chats.store(), &self.services).map(Message::Models)
            }
            Effect::Providers(effect) => self.providers.perform(effect).map(Message::Providers),
            Effect::Servers(effect) => {
                let window = self.open_window(WindowKind::Settings);
                self.servers
                    .perform(effect, self.chats.store(), window)
                    .map(Message::Servers)
            }
            Effect::Requests(effect) => self.perform_requests(effect),
            Effect::RequestAttention(window) => request_attention(window),
            Effect::ScheduleGeometrySave => {
                let (task, timer) = Task::perform(tokio::time::sleep(GEOMETRY_SAVE_DELAY), |()| {
                    Message::GeometrySettled
                })
                .abortable();
                self.geometry_timer = Some(timer.abort_on_drop());
                task
            }
        }))
    }

    fn focus_window(&mut self, id: window::Id) -> Task<Message> {
        self.note_origin(id);
        // A minimized window ignores focus requests.
        window::is_minimized(id).then(move |minimized| {
            // On macOS focusing fails while the app is hidden or the window
            // is being restored.
            parley_platform::focus::activate_app();
            let restore = if minimized == Some(true) {
                window::minimize(id, false)
            } else {
                Task::none()
            };
            restore.chain(window::gain_focus(id))
        })
    }

    fn perform_update(&mut self, effect: updates::Effect) -> Task<Message> {
        let task = self.updates.perform(effect, &self.services);
        task.map(Message::Updates)
    }

    fn perform_download(&self, effect: downloads::Effect) -> Task<Message> {
        let Chats::Open(store) = &self.chats else {
            return Task::none();
        };
        // Where it was asked for.
        let kind = match effect {
            downloads::Effect::PickFolder => WindowKind::Settings,
            _ => WindowKind::Main,
        };
        let window = self.open_window(kind);
        self.downloads
            .perform(effect, store, &self.services, &self.settings, window)
            .map(Message::Downloads)
    }

    fn perform_chat(&mut self, effect: chat::Effect) -> Task<Message> {
        let Chats::Open(store) = &self.chats else {
            return Task::none();
        };
        match effect {
            chat::Effect::Stream(step) => {
                let session = step.session();
                let listed = self.models.known(&step.endpoint().id, step.model());
                let (services, store) = (self.services.clone(), store.clone());
                let stream = chat::stream_reply(*step, listed, services, store);
                self.start_work(session, Task::stream(stream))
            }
            chat::Effect::PrepareTools(session, reply, chosen) => {
                let task = if self.lacks_tools(session) {
                    Task::done(Message::ChatEvent(chat::Event::ToolsReady(session, reply)))
                } else {
                    let tools = self.services.tools.clone();
                    chat::prepare_tools(session, reply, *chosen, tools)
                };
                self.start_work(session, task)
            }
            chat::Effect::RunTool(run) => {
                let session = run.session;
                let task = chat::run_tool(*run, self.services.tools.clone(), store.clone());
                self.start_work(session, task)
            }
            chat::Effect::EndStream(id) => {
                if let Some(handle) = self.in_flight.remove(id) {
                    handle.abort();
                }
                Task::none()
            }
            chat::Effect::RenderFormulas(formulas) => Task::stream(self.math.render(formulas))
                .map(|answers| Message::ChatEvent(chat::Event::FormulasRendered(answers))),
            chat::Effect::StopFormulas => {
                self.math.stop();
                Task::none()
            }
            chat::Effect::PickFiles(session) => match self.open_window(WindowKind::Main) {
                Some(id) => chat::pick_files(session, id, &self.services),
                None => Task::none(),
            },
            effect => {
                let errand = Errand::of(&effect);
                let task = chat::perform(effect, store, &self.services, &self.models);
                let Some(errand) = errand else {
                    return task;
                };
                let (task, handle) = task.abortable();
                self.errands.insert(errand, handle.abort_on_drop());
                task
            }
        }
    }

    /// For the session's turn, which can abort it.
    fn start_work(&mut self, session: SessionId, task: Task<Message>) -> Task<Message> {
        let (task, handle) = task.abortable();
        let id = self.in_flight.insert(handle);
        self.chat.working_as(session, id);
        task
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Subscription::run_with(self.store.clone(), |store| worker::run(store.clone()))
                .map(Message::Core),
            window::close_requests().map(Message::CloseRequested),
            window::close_events().map(Message::WindowClosed),
            iced::event::listen_with(on_event),
            self.updates
                .subscription(&self.settings)
                .map(Message::Updates),
            if self.shows_time() {
                iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick)
            } else {
                Subscription::none()
            },
            if self.sidebar_resizing {
                self.events_of(WindowKind::Main, on_resize_event)
            } else {
                Subscription::none()
            },
            if self.dialog.is_some() {
                self.events_of(WindowKind::Main, on_dialog_event)
            } else if let Some((kind, ..)) = &self.asked {
                self.events_of(*kind, on_dialog_event)
            } else if self.sidebar.renaming().is_some() {
                self.events_of(WindowKind::Main, on_rename_event)
            } else {
                Subscription::none()
            },
        ])
    }

    /// Whether the model that replies is known not to use tools.
    fn lacks_tools(&self, session: SessionId) -> bool {
        self.chat
            .replying(session)
            .is_some_and(|(endpoint, model)| {
                self.models.known(&endpoint.id, model).is_some()
                    && !self.models.capabilities(endpoint, model).tools
            })
    }

    /// Something drawn changes with the time.
    fn shows_time(&self) -> bool {
        self.open_window(WindowKind::Main).is_some() && self.chat.shows_running_call()
    }

    fn events_of(&self, kind: WindowKind, listener: Listener) -> Subscription<Message> {
        match self.open_window(kind) {
            Some(window) => iced::event::listen_with(listener)
                .with(window)
                .filter_map(only_from),
            None => Subscription::none(),
        }
    }

    pub fn title(&self, id: window::Id) -> String {
        self.windows
            .kind_of(id)
            .unwrap_or(WindowKind::Main)
            .title()
            .to_owned()
    }

    /// A window not (or no longer) tracked, between opening and
    /// `WindowOpened` or while closing, stays empty.
    pub fn view(&self, id: window::Id) -> Element<'_, Message> {
        match self.windows.kind_of(id) {
            Some(WindowKind::Main) => self.main_view(),
            Some(WindowKind::Settings) => self.settings_view(),
            Some(WindowKind::About) => ui::about::view(),
            None => iced::widget::space().boxed(),
        }
    }

    fn window_section(&self) -> WindowSection {
        if can_keep_running(self.os, self.has_tray()) {
            WindowSection::KeepRunning
        } else if self.os == Os::Linux {
            WindowSection::NoTray
        } else {
            WindowSection::Hidden
        }
    }

    fn main_view(&self) -> Element<'_, Message> {
        if let Chats::Failed(error) = &self.chats {
            return ui::chats_error::view(error, &self.database, &self.updates);
        }
        ui::main_window(&ui::MainView {
            sidebar: &self.sidebar,
            sidebar_width: ui::sidebar::width(self.settings.sidebar_width, self.window_width()),
            sidebar_resizing: self.sidebar_resizing,
            chat: &self.chat,
            downloads: &self.downloads,
            updates: &self.updates,
            theme: self.theme().unwrap_or(Theme::Light),
            dialog: self.dialog.as_ref(),
            question: self.question_in(WindowKind::Main),
            requests: &self.requests,
            servers: &self.servers,
            settings: &self.settings,
            models: &self.models,
        })
    }

    fn question_in(&self, kind: WindowKind) -> Option<&servers::Question> {
        self.servers.question().filter(|_| self.is_asked(kind))
    }

    fn settings_view(&self) -> Element<'_, Message> {
        ui::settings::view(&ui::settings::SettingsView {
            settings: &self.settings,
            providers: &self.providers,
            servers: &self.servers,
            question: self.question_in(WindowKind::Settings),
            models: &self.models,
            downloads: &self.downloads,
            updates: &self.updates,
            log_dir: &self.log_dir,
            save_error: self.save_error.as_deref(),
            window_section: self.window_section(),
        })
    }
}

async fn open_chats(open: OpenChats) -> Result<Store, String> {
    match tokio::task::spawn_blocking(move || open()).await {
        Ok(result) => result.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Without effect if the app is active.
fn request_attention(window: Option<window::Id>) -> Task<Message> {
    let Some(window) = window else {
        parley_platform::focus::request_attention();
        return Task::none();
    };
    window::request_user_attention(window, Some(window::UserAttention::Informational))
}

fn model_effects(effects: Vec<models::Effect>) -> impl Iterator<Item = Effect> {
    effects.into_iter().map(Effect::Models)
}

fn provider_effects(effects: Vec<providers::Effect>) -> impl Iterator<Item = Effect> {
    effects.into_iter().map(Effect::Providers)
}

fn restore_geometry(saved: Option<WindowGeometry>) -> (Size, window::Position) {
    let desktop = geometry::Desktop {
        work_area: display::work_area().map(|area| Rectangle {
            x: area.x,
            y: area.y,
            width: area.width,
            height: area.height,
        }),
        new_window_scale: display::new_window_scale(),
    };
    geometry::restore(saved, desktop, |p| display::point_visible(p.x, p.y))
}

/// The window scale, where positions need it to be restored.
fn position_scale(window_scale: f32) -> Option<f32> {
    display::new_window_scale().map(|_| window_scale)
}

/// Tells which window the message is from.
type Listener = fn(iced::Event, iced::event::Status, window::Id) -> Option<(window::Id, Message)>;

fn only_from((window, (id, message)): (window::Id, (window::Id, Message))) -> Option<Message> {
    (id == window).then_some(message)
}

/// Window changes, dragged files and shortcuts.
pub(crate) fn on_event(
    event: iced::Event,
    status: iced::event::Status,
    id: window::Id,
) -> Option<Message> {
    use iced::{Event, event};
    match event {
        Event::Window(window::Event::Focused) => Some(Message::WindowFocus(id, true)),
        Event::Window(window::Event::Unfocused) => Some(Message::WindowFocus(id, false)),
        Event::Window(window::Event::Resized(size)) => Some(Message::WindowResized(id, size)),
        Event::Window(window::Event::Rescaled(scale)) => Some(Message::WindowRescaled(id, scale)),
        Event::Window(window::Event::Moved(position)) => Some(Message::WindowMoved(id, position)),
        Event::Window(window::Event::FileHovered(_)) => {
            Some(Message::Drag(id, chat::Action::DragOver(true)))
        }
        Event::Window(window::Event::FilesHoveredLeft) => {
            Some(Message::Drag(id, chat::Action::DragOver(false)))
        }
        Event::Window(window::Event::FileDropped(path)) => {
            Some(Message::Drag(id, chat::Action::Drop(path)))
        }
        Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            repeat,
            ..
        }) => Shortcut::for_key(Os::current(), &key, physical_key, modifiers)
            // Esc and the keys for deleting belong to a widget that used them;
            // other shortcuts also work while a text field has the focus.
            .filter(|s| {
                let shared = matches!(s, Shortcut::Escape | Shortcut::DeleteChat);
                !shared || status == event::Status::Ignored
            })
            .filter(|s| !repeat || s.repeats())
            .map(|shortcut| Message::Shortcut(id, shortcut)),
        _ => None,
    }
}

async fn detect_theme() -> Theme {
    tokio::task::spawn_blocking(theme::detect)
        .await
        .unwrap_or(Theme::Light)
}

/// While a dialog is open.
#[allow(clippy::needless_pass_by_value)] // `listen_with` takes this signature.
fn on_dialog_event(
    event: iced::Event,
    _status: iced::event::Status,
    id: window::Id,
) -> Option<(window::Id, Message)> {
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modifiers,
        repeat: false,
        ..
    }) = event
    else {
        return None;
    };
    DialogKey::for_key(&key, modifiers).map(|key| (id, Message::DialogKey(key)))
}

/// While the sidebar's edge is dragged. The sidebar starts at the left of the window.
#[allow(clippy::needless_pass_by_value)] // As above.
fn on_resize_event(
    event: iced::Event,
    _status: iced::event::Status,
    id: window::Id,
) -> Option<(window::Id, Message)> {
    use iced::Event;
    use iced::{mouse, touch};
    let resize = match event {
        Event::Mouse(mouse::Event::CursorMoved { position })
        | Event::Touch(touch::Event::FingerMoved { position, .. }) => Resize::To(position.x),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
        | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }) => {
            Resize::End
        }
        _ => return None,
    };
    Some((id, Message::ResizeSidebar(resize)))
}

/// While a title is edited: clicks may leave the field, and the field keeps Esc
/// for itself.
#[allow(clippy::needless_pass_by_value)] // As above.
fn on_rename_event(
    event: iced::Event,
    status: iced::event::Status,
    id: window::Id,
) -> Option<(window::Id, Message)> {
    use iced::{Event, event, mouse, touch};
    use keyboard::key::Named;
    let action = match event {
        Event::Mouse(mouse::Event::ButtonPressed(_))
        | Event::Touch(touch::Event::FingerPressed { .. }) => sidebar::Action::RenameClick,
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(Named::Escape),
            ..
        }) if status == event::Status::Captured => sidebar::Action::Dismiss,
        _ => return None,
    };
    Some((id, Message::Sidebar(action)))
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;
    use parley_core::domain::SessionSettings;
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;
    use crate::background::endless_work;

    fn deps(dir: &tempfile::TempDir) -> Deps {
        Deps::new(&AppDirs::in_profile(dir.path()))
    }

    fn app() -> (App, tempfile::TempDir) {
        app_on(Os::current())
    }

    fn app_on(os: Os) -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (App::new(Deps { os, ..deps(&dir) }), dir)
    }

    fn app_with_hook(os: Os) -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut deps = Deps { os, ..deps(&dir) };
        deps.shutdown_hooks
            .register(|| Box::pin(std::future::ready(())));
        (App::new(deps), dir)
    }

    /// Opens the main window and returns its id.
    fn open(app: &mut App) -> window::Id {
        assert_eq!(
            app.update(Message::Activate),
            [Effect::OpenWindow(WindowKind::Main)]
        );
        let id = window::Id::unique();
        assert_eq!(
            app.update(Message::WindowOpened(WindowKind::Main, id)),
            [
                Effect::SetWindowIcon(id),
                Effect::DetectTheme,
                Effect::ReadGeometry(id),
                Effect::FocusWindow(id)
            ]
        );
        id
    }

    fn with_core(app: &mut App) -> UnboundedReceiver<Command> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        assert_eq!(app.update(Message::Core(worker::Event::Ready(tx))), []);
        rx
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn windows_use_the_desktop_entry_id() {
        for kind in WindowKind::ALL {
            assert_eq!(
                kind.settings(None).platform_specific.application_id,
                parley_core::dirs::APP_ID
            );
        }
    }

    #[test]
    fn boot_opens_main_window() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            App::boot(deps(&dir)).1,
            [
                Effect::OpenChats,
                Effect::CreateTray,
                Effect::OpenWindow(WindowKind::Main)
            ]
        );
    }

    #[test]
    fn opening_window_is_not_duplicated() {
        let (mut app, _dir) = app();
        assert_eq!(
            app.update(Message::Activate),
            [Effect::OpenWindow(WindowKind::Main)]
        );
        assert_eq!(app.window(WindowKind::Main), WindowState::Opening);
        assert_eq!(app.update(Message::Reopen), []);
    }

    #[test]
    fn activate_and_reopen_open_or_focus_window() {
        for message in [Message::Activate, Message::Reopen] {
            let (mut app, _dir) = app();
            assert_eq!(
                app.update(message.clone()),
                [Effect::OpenWindow(WindowKind::Main)]
            );
            let id = window::Id::unique();
            app.update(Message::WindowOpened(WindowKind::Main, id));
            assert_eq!(app.update(message), [Effect::FocusWindow(id)]);
        }
    }

    #[test]
    fn background_launch_never_takes_focus() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(Deps {
            background: true,
            ..deps(&dir)
        });
        app.update(Message::Activate);
        let id = window::Id::unique();
        assert_eq!(
            app.update(Message::WindowOpened(WindowKind::Main, id)),
            [
                Effect::SetWindowIcon(id),
                Effect::DetectTheme,
                Effect::ReadGeometry(id),
                Effect::ReturnFocus
            ]
        );
        assert_eq!(app.update(Message::Activate), []);
    }

    #[test]
    fn close_keeps_running_only_with_the_setting_and_a_way_back() {
        use CloseAction::{CloseWindow, Quit};
        for (os, keep_running, has_tray, expected) in [
            (Os::MacOs, true, true, CloseWindow),
            (Os::MacOs, true, false, CloseWindow),
            (Os::MacOs, false, true, Quit),
            (Os::MacOs, false, false, Quit),
            (Os::Windows, true, true, CloseWindow),
            (Os::Windows, true, false, Quit),
            (Os::Windows, false, true, Quit),
            (Os::Windows, false, false, Quit),
            (Os::Linux, true, true, CloseWindow),
            (Os::Linux, true, false, Quit),
            (Os::Linux, false, true, Quit),
            (Os::Linux, false, false, Quit),
        ] {
            let case = format!("{os:?} {keep_running} {has_tray}");
            assert_eq!(
                on_close_requested(os, keep_running, has_tray),
                expected,
                "{case}"
            );
            for close in [Message::CloseRequested as fn(window::Id) -> Message, |id| {
                Message::Shortcut(id, Shortcut::CloseWindow)
            }] {
                let (mut app, _dir) = app_on(os);
                if has_tray {
                    app.update(Message::CreateTray);
                }
                app.update(Message::KeepRunningChanged(keep_running));
                let about = open_about(&mut app);
                let id = open(&mut app);
                assert_eq!(app.update(close(about)), [Effect::CloseWindow(about)]);
                assert_eq!(app.lifecycle, Lifecycle::Running, "{case}: About");
                let mut effects = vec![Effect::CloseWindow(id)];
                if expected == Quit {
                    effects.push(Effect::StartQuitTimer);
                }
                assert_eq!(app.update(close(id)), effects, "{case}");
            }
        }
    }

    #[test]
    fn closing_a_window_not_yet_known_quits() {
        let (mut app, _dir) = app_on(Os::Linux);
        app.update(Message::Activate);
        assert_eq!(
            app.update(Message::CloseRequested(window::Id::unique())),
            [Effect::StartQuitTimer]
        );
    }

    /// `cargo xtask footprint` measures the app without a window this way.
    #[test]
    fn close_window_message_never_quits() {
        for os in Os::ALL {
            let (mut app, _dir) = app_on(os);
            app.update(Message::KeepRunningChanged(false));
            let id = open(&mut app);
            assert_eq!(
                app.update(Message::CloseWindow(WindowKind::Main)),
                [Effect::CloseWindow(id)]
            );
            assert_eq!(app.lifecycle, Lifecycle::Running, "{os:?}");
        }
    }

    #[test]
    fn work_continues_without_a_window() {
        for os in Os::ALL {
            let (mut app, _dir) = app_with_hook(os);
            app.update(Message::CreateTray);
            let work = endless_work();
            app.in_flight.insert(work.clone());
            let id = open(&mut app);
            assert_eq!(
                app.update(Message::CloseRequested(id)),
                [Effect::CloseWindow(id)]
            );
            assert!(!work.is_aborted());
            assert!(!app.in_flight.is_empty());
            // Its messages still update the state.
            let state = AppState { pings: 1 };
            app.update(Message::Core(worker::Event::State(state.clone())));
            assert_eq!(app.core_state(), &state);
        }
    }

    #[test]
    fn close_request_in_dock_mode_keeps_running() {
        let (mut app, _dir) = app_on(Os::MacOs);
        let id = open(&mut app);
        assert_eq!(
            app.update(Message::CloseRequested(id)),
            [Effect::CloseWindow(id)]
        );
        assert_eq!(app.window(WindowKind::Main), WindowState::Closed);
        // Still running: a relaunch creates a new window.
        assert_eq!(
            app.update(Message::Activate),
            [Effect::OpenWindow(WindowKind::Main)]
        );
    }

    #[test]
    fn close_main_window_closes_only_when_open() {
        let (mut app, _dir) = app();
        assert_eq!(app.update(Message::CloseWindow(WindowKind::Main)), []);
        let id = open(&mut app);
        assert_eq!(
            app.update(Message::CloseWindow(WindowKind::Main)),
            [Effect::CloseWindow(id)]
        );
    }

    #[test]
    fn window_closed_elsewhere_is_tracked() {
        let (mut app, _dir) = app();
        let id = open(&mut app);
        app.update(Message::WindowClosed(id));
        assert_eq!(app.window(WindowKind::Main), WindowState::Closed);
    }

    #[test]
    fn theme_follows_detection() {
        let (mut app, _dir) = app();
        assert_eq!(app.theme(), None);
        app.update(Message::OsThemeDetected(Theme::Dark));
        assert_eq!(app.theme(), Some(Theme::Dark));
    }

    #[test]
    fn focus_rereads_os_theme_only_for_system_setting() {
        let (mut app, _dir) = app();
        let focused = || Message::WindowFocus(window::Id::unique(), true);
        assert_eq!(app.update(focused()), [Effect::DetectTheme]);
        let _rx = with_core(&mut app);
        app.update(Message::ThemeChanged(ThemePreference::Light));
        assert_eq!(app.update(focused()), []);
        let id = window::Id::unique();
        assert_eq!(
            app.update(Message::WindowOpened(WindowKind::Main, id)),
            [
                Effect::SetWindowIcon(id),
                Effect::ReadGeometry(id),
                Effect::FocusWindow(id)
            ]
        );
    }

    #[test]
    fn closing_a_window_goes_back_to_the_app_it_was_opened_from() {
        let (main, about) = (window::Id::unique(), window::Id::unique());
        for (has_main, used, expected) in [
            (true, None, Some(7)),
            (true, Some(main), None),
            // Left for another app, and back.
            (true, Some(about), None),
            // No window of Parley could come to front.
            (false, None, None),
        ] {
            let (mut app, _dir) = app();
            if has_main {
                app.update(Message::WindowOpened(WindowKind::Main, main));
            }
            app.update(Message::WindowOpened(WindowKind::About, about));
            app.origins.shown(about, Some(7));
            app.update(Message::WindowFocus(about, true));
            if let Some(used) = used {
                assert_eq!(app.update(Message::WindowFocus(about, false)), []);
                app.update(Message::WindowFocus(used, true));
            }
            app.forget_window(about);
            assert_eq!(app.close_to(about), expected, "{has_main} {used:?}");
        }
    }

    #[test]
    fn theme_change_applies_and_saves() {
        let (mut app, _dir) = app();
        let mut rx = with_core(&mut app);
        app.update(Message::OsThemeDetected(Theme::Light));
        assert_eq!(app.update(Message::ThemeChanged(ThemePreference::Dark)), []);
        assert_eq!(app.theme(), Some(Theme::Dark));
        assert_eq!(
            rx.try_recv().unwrap(),
            Command::SaveSettings(Box::new(Settings {
                theme: ThemePreference::Dark,
                ..Settings::default()
            }))
        );
        assert_eq!(
            app.update(Message::ThemeChanged(ThemePreference::System)),
            [Effect::DetectTheme]
        );
        assert_eq!(app.theme(), Some(Theme::Light));
    }

    #[test]
    fn quit_waits_for_core_then_exits() {
        let (mut app, _dir) = app();
        let mut rx = with_core(&mut app);
        let id = open(&mut app);
        assert_eq!(
            app.update(Message::Quit),
            [Effect::CloseWindow(id), Effect::StartQuitTimer]
        );
        assert_eq!(rx.try_recv().unwrap(), Command::Quit);
        assert_eq!(
            app.update(Message::Core(worker::Event::Stopped)),
            [Effect::Exit]
        );
        assert_eq!(app.update(Message::QuitTimedOut), []);
        assert_eq!(app.update(Message::Quit), []);
        assert_eq!(app.update(Message::Activate), []);
    }

    #[test]
    fn quit_aborts_work_and_waits_for_core_and_hooks() {
        let stopped = Message::Core(worker::Event::Stopped);
        for [first, second] in [
            [stopped.clone(), Message::ShutdownHooksDone],
            [Message::ShutdownHooksDone, stopped],
        ] {
            for (quit, exit) in [
                (Message::Quit, Effect::Exit),
                (Message::TerminateRequested, Effect::ReplyTerminate),
            ] {
                let (mut app, _dir) = app_with_hook(Os::current());
                let _rx = with_core(&mut app);
                let work = endless_work();
                app.in_flight.insert(work.clone());
                assert_eq!(
                    app.update(quit),
                    [Effect::StartQuitTimer, Effect::RunShutdownHooks]
                );
                assert!(work.is_aborted());
                assert_eq!(app.update(first.clone()), []);
                assert_eq!(app.update(second.clone()), [exit]);
            }
        }
    }

    /// An app whose update is installed.
    fn updated() -> (App, tempfile::TempDir, UnboundedReceiver<Command>) {
        use crate::updates::tests::{FakeUpdater, after_quit, checked};
        use parley_update::install::Installed;
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(Deps {
            updater: Some(Arc::new(FakeUpdater::default())),
            ..deps(&dir)
        });
        let rx = with_core(&mut app);
        for message in [
            checked("99.1.0"),
            updates::Message::Install,
            updates::Message::Downloaded(1, Ok("file".into())),
        ] {
            app.update(Message::Updates(message));
        }
        let installed = updates::Message::Installed(Ok(Installed::Quit(after_quit())));
        assert_eq!(
            app.update(Message::Updates(installed)),
            [Effect::StartQuitTimer],
            "data is saved first"
        );
        (app, dir, rx)
    }

    #[test]
    fn an_update_starts_as_the_last_step_of_quitting() {
        let (mut app, _dir, mut rx) = updated();
        assert_eq!(rx.try_recv().unwrap(), Command::Quit);
        assert_eq!(
            app.update(Message::Core(worker::Event::Stopped)),
            [
                Effect::StartAfterQuit(crate::updates::tests::after_quit()),
                Effect::Exit
            ]
        );
    }

    #[test]
    fn an_app_the_user_quits_stays_closed() {
        for (quit, last) in [
            (Message::TerminateRequested, Effect::ReplyTerminate),
            (Message::Quit, Effect::Exit),
        ] {
            let (mut app, _dir, _rx) = updated();
            assert_eq!(app.update(quit), []);
            assert_eq!(app.update(Message::Core(worker::Event::Stopped)), [last]);
        }
    }

    #[test]
    fn quit_timeout_exits_whatever_is_pending() {
        for (quit, exit) in [
            (Message::Quit, Effect::Exit),
            (Message::TerminateRequested, Effect::ReplyTerminate),
        ] {
            for finished in [
                Message::Core(worker::Event::Stopped),
                Message::ShutdownHooksDone,
            ] {
                let (mut app, _dir) = app_with_hook(Os::current());
                let _rx = with_core(&mut app);
                app.update(quit.clone());
                assert_eq!(app.update(finished), []);
                assert_eq!(
                    app.update(Message::QuitTimedOut),
                    std::slice::from_ref(&exit)
                );
                assert_eq!(app.update(Message::ShutdownHooksDone), []);
            }
        }
    }

    #[test]
    fn quit_releases_single_instance() {
        let dir = tempfile::tempdir().unwrap();
        let instance = InstanceHandle::default();
        let mut app = App::new(Deps {
            instance: Some(instance.clone()),
            ..deps(&dir)
        });
        assert!(!instance.is_released());
        app.update(Message::Quit);
        assert!(instance.is_released());
    }

    #[test]
    fn quit_before_core_ready_stops_core_once_ready() {
        let (mut app, _dir) = app();
        app.update(Message::ThemeChanged(ThemePreference::Dark));
        assert_eq!(app.update(Message::Quit), [Effect::StartQuitTimer]);
        let mut rx = with_core(&mut app);
        assert_eq!(
            rx.try_recv().unwrap(),
            Command::SaveSettings(Box::new(Settings {
                theme: ThemePreference::Dark,
                ..Settings::default()
            }))
        );
        assert_eq!(rx.try_recv().unwrap(), Command::Quit);
    }

    #[test]
    fn window_opening_during_quit_is_closed() {
        let (mut app, _dir) = app();
        let _rx = with_core(&mut app);
        app.update(Message::Activate);
        app.update(Message::Quit);
        let id = window::Id::unique();
        assert_eq!(
            app.update(Message::WindowOpened(WindowKind::Main, id)),
            [Effect::CloseWindow(id)]
        );
    }

    #[test]
    fn save_failure_is_shown_until_next_save() {
        let (mut app, _dir) = app();
        let _rx = with_core(&mut app);
        app.update(Message::Core(worker::Event::SaveFailed(
            SaveScope::Settings,
            "disk full".into(),
        )));
        assert_eq!(app.save_error.as_deref(), Some("disk full"));
        app.update(Message::ThemeChanged(ThemePreference::Dark));
        assert_eq!(app.save_error, None);
    }

    #[test]
    fn quit_with_dead_core_exits() {
        let (mut app, _dir) = app();
        drop(with_core(&mut app));
        assert_eq!(
            app.update(Message::Quit),
            [Effect::StartQuitTimer, Effect::Exit]
        );
    }

    #[test]
    fn terminate_after_quit_finished_is_answered() {
        let (mut app, _dir) = app();
        app.update(Message::Quit);
        app.update(Message::QuitTimedOut);
        assert_eq!(
            app.update(Message::TerminateRequested),
            [Effect::ReplyTerminate]
        );
    }

    #[test]
    fn ctrl_q_quits() {
        let (mut app, _dir) = app();
        let id = open(&mut app);
        assert_eq!(
            app.update(Message::Shortcut(id, Shortcut::Quit)),
            [Effect::CloseWindow(id), Effect::StartQuitTimer]
        );
    }

    const MOVED: Point = Point::new(40.0, 50.0);
    const RESIZED: Size = Size::new(900.0, 650.0);

    fn saved_window(rx: &mut UnboundedReceiver<Command>) -> Option<WindowGeometry> {
        match rx.try_recv() {
            Ok(Command::SaveWindow(window)) => Some(window),
            _ => None,
        }
    }

    #[test]
    fn burst_of_moves_and_resizes_is_saved_once() {
        let (mut app, _dir) = app_on(Os::MacOs);
        let mut rx = with_core(&mut app);
        let id = open(&mut app);
        place(&mut app, id, geometry::DEFAULT_SIZE, Some(Point::ORIGIN));
        for x in [10.0, 20.0, 40.0] {
            assert_eq!(
                app.update(Message::WindowMoved(id, Point::new(x, 50.0))),
                [Effect::ScheduleGeometrySave]
            );
        }
        assert_eq!(
            app.update(Message::WindowResized(id, RESIZED)),
            [Effect::ScheduleGeometrySave]
        );
        assert_eq!(app.update(Message::WindowResized(id, RESIZED)), []);
        assert!(rx.try_recv().is_err(), "nothing saved before the delay");

        app.update(Message::GeometrySettled);
        assert_eq!(
            saved_window(&mut rx),
            Some(WindowGeometry {
                width: RESIZED.width,
                height: RESIZED.height,
                x: Some(MOVED.x),
                y: Some(MOVED.y),
                scale: position_scale(1.0),
            })
        );
        app.update(Message::GeometrySettled);
        app.update(Message::CloseRequested(id));
        assert!(rx.try_recv().is_err(), "saved once");
    }

    /// Answers a geometry reading that started now.
    fn place(app: &mut App, id: window::Id, size: Size, position: Option<Point>) -> Vec<Effect> {
        let placement = Placement {
            size,
            position,
            scale: 1.0,
            as_of: app.geometry_events,
        };
        app.update(Message::WindowPlaced(id, placement))
    }

    #[test]
    fn outdated_readings_are_repeated() {
        let (mut app, _dir) = app();
        let mut rx = with_core(&mut app);
        let id = open(&mut app);
        let outdated = Message::WindowPlaced(
            id,
            Placement {
                size: geometry::DEFAULT_SIZE,
                position: None,
                scale: 1.0,
                as_of: app.geometry_events,
            },
        );
        // Not tracked yet; the reading on its way is repeated instead.
        assert_eq!(app.update(Message::WindowResized(id, RESIZED)), []);
        assert_eq!(app.update(outdated.clone()), [Effect::ReadGeometry(id)]);
        assert_eq!(place(&mut app, id, RESIZED, Some(Point::ORIGIN)), []);

        // Nor may it overwrite a newer position.
        app.update(Message::WindowMoved(id, MOVED));
        assert_eq!(app.update(outdated), [Effect::ReadGeometry(id)]);
        app.update(Message::GeometrySettled);
        let saved = saved_window(&mut rx).expect("saved");
        assert_eq!((saved.width, saved.height), (RESIZED.width, RESIZED.height));
        assert_eq!((saved.x, saved.y), (Some(MOVED.x), Some(MOVED.y)));
    }

    #[test]
    fn scale_change_sets_the_icon_and_reads_the_geometry_again() {
        let (mut app, _dir) = app();
        let id = open(&mut app);
        assert_eq!(
            app.update(Message::WindowRescaled(id, 2.0)),
            [Effect::SetWindowIcon(id)]
        );
        place(&mut app, id, RESIZED, Some(MOVED));
        assert_eq!(
            app.update(Message::WindowRescaled(id, 1.0)),
            [Effect::SetWindowIcon(id), Effect::ReadGeometry(id)]
        );
        assert_eq!(
            place(&mut app, id, RESIZED, Some(Point::ORIGIN)),
            [Effect::ScheduleGeometrySave]
        );
    }

    #[test]
    fn closing_saves_pending_geometry() {
        for close in [
            Message::CloseRequested as fn(window::Id) -> Message,
            Message::WindowClosed,
            |_| Message::Quit,
        ] {
            let (mut app, _dir) = app();
            let mut rx = with_core(&mut app);
            let id = open(&mut app);
            place(&mut app, id, RESIZED, None);
            app.update(Message::WindowMoved(id, MOVED));
            app.update(close(id));
            let saved = saved_window(&mut rx).expect("saved on close");
            assert_eq!((saved.x, saved.y), (Some(MOVED.x), Some(MOVED.y)));
        }
    }

    #[test]
    fn failed_save_is_retried_on_close_or_quit() {
        for retry in [Message::CloseRequested as fn(window::Id) -> Message, |_| {
            Message::Quit
        }] {
            let (mut app, _dir) = app();
            let mut rx = with_core(&mut app);
            let id = open(&mut app);
            app.update(Message::ThemeChanged(ThemePreference::Dark));
            assert!(matches!(rx.try_recv(), Ok(Command::SaveSettings(_))));
            app.update(Message::Core(worker::Event::SaveFailed(
                SaveScope::Settings,
                "busy".into(),
            )));
            app.update(retry(id));
            assert!(matches!(
                rx.try_recv(),
                Ok(Command::SaveSettings(settings)) if settings.theme == ThemePreference::Dark
            ));
            assert!(!matches!(rx.try_recv(), Ok(Command::SaveSettings(_))));
        }
    }

    #[test]
    fn correcting_the_opening_position_is_not_a_change() {
        let (mut app, _dir) = app();
        let mut rx = with_core(&mut app);
        let id = open(&mut app);
        let placement = |position, app: &App| Placement {
            size: geometry::DEFAULT_SIZE,
            position: Some(position),
            scale: 1.0,
            as_of: app.geometry_events,
        };
        let opened = placement(Point::ORIGIN, &app);
        assert_eq!(
            app.track_opened(id, &opened, Some(MOVED)),
            [Effect::MoveWindow(id, MOVED)]
        );
        assert_eq!(app.update(Message::WindowMoved(id, MOVED)), []);
        let moved = placement(MOVED, &app);
        assert_eq!(app.track_opened(id, &moved, Some(MOVED)), [], "only once");
        app.update(Message::CloseRequested(id));
        assert_eq!(saved_window(&mut rx), None);
    }

    #[test]
    fn failed_geometry_save_is_retried_alone() {
        let (mut app, _dir) = app();
        let mut rx = with_core(&mut app);
        let id = open(&mut app);
        place(&mut app, id, geometry::DEFAULT_SIZE, Some(MOVED));
        app.update(Message::WindowResized(id, RESIZED));
        app.update(Message::GeometrySettled);
        let first = saved_window(&mut rx);
        assert!(first.is_some());
        let failed = worker::Event::SaveFailed(SaveScope::Window, "busy".into());
        app.update(Message::Core(failed));
        app.update(Message::CloseRequested(id));
        assert_eq!(saved_window(&mut rx), first);
    }

    #[test]
    fn untouched_and_other_windows_save_nothing() {
        let (mut app, _dir) = app_on(Os::MacOs);
        let mut rx = with_core(&mut app);
        let main = open(&mut app);
        place(&mut app, main, geometry::DEFAULT_SIZE, Some(MOVED));
        let about = open_about(&mut app);
        assert_eq!(app.update(Message::WindowMoved(about, MOVED)), []);
        assert_eq!(app.update(Message::WindowResized(about, RESIZED)), []);
        app.update(Message::CloseRequested(about));
        app.update(Message::CloseRequested(main));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn main_window_reopens_with_its_geometry() {
        let saved = WindowGeometry {
            width: RESIZED.width,
            height: RESIZED.height,
            x: None,
            y: None,
            scale: None,
        };
        let main = WindowKind::Main.settings(Some(saved));
        assert_eq!(main.size, RESIZED);
        assert_eq!(main.min_size, Some(geometry::MIN_SIZE));
        assert_ne!(WindowKind::About.settings(Some(saved)).size, RESIZED);
    }

    /// Opens the Settings window and returns its id.
    fn open_settings(app: &mut App) -> window::Id {
        let effects = app.update(Message::ShowWindow(WindowKind::Settings));
        assert!(effects.contains(&Effect::OpenWindow(WindowKind::Settings)));
        let id = window::Id::unique();
        app.update(Message::WindowOpened(WindowKind::Settings, id));
        id
    }

    #[test]
    fn settings_open_and_close_paths() {
        let (mut app, _dir) = app();
        let main = open(&mut app);
        let closes: [fn(window::Id) -> Message; 3] = [
            |id| Message::Shortcut(id, Shortcut::Escape),
            |id| Message::Shortcut(id, Shortcut::CloseWindow),
            Message::CloseRequested,
        ];
        for close in closes {
            let id = open_settings(&mut app);
            assert_eq!(app.title(id), "Settings");
            for from in [main, id] {
                let shortcut = Message::Shortcut(from, Shortcut::Settings);
                assert_eq!(app.update(shortcut), [Effect::FocusWindow(id)]);
            }
            assert_eq!(
                app.update(close(id)),
                [Effect::CheckUse, Effect::CloseWindow(id)]
            );
            assert_eq!(app.window(WindowKind::Settings), WindowState::Closed);
        }
        assert_eq!(app.window(WindowKind::Main), WindowState::Open(main));
        assert_eq!(app.lifecycle, Lifecycle::Running);
    }

    #[test]
    fn dock_click_keeps_the_order_of_the_windows() {
        let (mut app, _dir) = app_on(Os::MacOs);
        let main = open(&mut app);
        let id = open_settings(&mut app);
        assert_eq!(app.update(Message::Reopen), [Effect::RestoreWindow(main)]);
        app.update(Message::CloseRequested(id));
        assert_eq!(app.update(Message::Reopen), [Effect::FocusWindow(main)]);
    }

    #[test]
    fn unused_main_window_focuses_the_search_field_during_a_search() {
        let (mut app, _dir) = app();
        let focus = Effect::Sidebar(sidebar::Effect::FocusSearch);
        app.sidebar.start();
        let search = sidebar::Action::SearchInput("bread".into());
        app.update(Message::Sidebar(search));
        assert_eq!(app.update(Message::MainUnused), [], "no main window");
        open(&mut app);
        assert_eq!(app.update(Message::MainUnused), [focus]);
        app.dialog = Some(Confirm {
            question: "Delete?".into(),
            details: "",
            confirm: "Delete",
            focused: Choice::Cancel,
            on_confirm: Message::Quit,
        });
        assert_eq!(app.update(Message::MainUnused), [], "under a dialog");
    }

    #[test]
    fn closing_about_without_chats_keeps_running() {
        let (mut app, _dir) = app();
        app.update(Message::ChatsOpened(Err("broken".into())));
        open_about(&mut app);
        app.update(Message::CloseWindow(WindowKind::About));
        assert_eq!(app.lifecycle, Lifecycle::Running);
    }

    #[test]
    fn escape_in_the_main_window_leaves_settings_open() {
        let (mut app, _dir) = app();
        let main = open(&mut app);
        let id = open_settings(&mut app);
        app.update(Message::Shortcut(main, Shortcut::Escape));
        assert_eq!(app.window(WindowKind::Settings), WindowState::Open(id));
    }

    #[test]
    fn other_shortcuts_belong_to_the_main_window() {
        let (mut app, _dir) = app();
        open(&mut app);
        let id = open_settings(&mut app);
        for shortcut in [Shortcut::NewChat, Shortcut::DeleteChat] {
            assert_eq!(app.update(Message::Shortcut(id, shortcut)), []);
        }
    }

    #[test]
    fn closing_the_last_window_quits_if_not_kept_running() {
        for (keep, quits) in [(true, false), (false, true)] {
            let (mut app, _dir) = app_on(Os::MacOs);
            let main = open(&mut app);
            let id = open_settings(&mut app);
            open_about(&mut app);
            app.update(Message::CloseRequested(main));
            app.update(Message::KeepRunningChanged(keep));
            app.update(Message::Shortcut(id, Shortcut::Escape));
            assert_eq!(app.lifecycle, Lifecycle::Running, "About is open");
            app.update(Message::CloseWindow(WindowKind::About));
            assert_eq!(app.lifecycle != Lifecycle::Running, quits);
        }
    }

    #[test]
    fn closing_the_last_window_without_a_tray_keeps_running() {
        let (mut app, _dir) = app_on(Os::Linux);
        let id = open_settings(&mut app);
        assert_eq!(
            app.update(Message::CloseRequested(id)),
            [Effect::CloseWindow(id)]
        );
        assert_eq!(app.lifecycle, Lifecycle::Running);
    }

    #[test]
    fn unknown_window_is_the_main_one_only_if_no_other_opens() {
        for (settings_open_too, quits) in [(false, true), (true, false)] {
            let (mut app, _dir) = app();
            app.update(Message::KeepRunningChanged(false));
            app.update(Message::Activate);
            if settings_open_too {
                app.update(Message::ShowWindow(WindowKind::Settings));
            }
            app.update(Message::CloseRequested(window::Id::unique()));
            assert_eq!(app.lifecycle != Lifecycle::Running, quits);
        }
    }

    #[test]
    fn unusable_chats_replace_settings() {
        for fails_first in [false, true] {
            let (mut app, _dir) = app();
            let main = open(&mut app);
            app.update(Message::ShowWindow(WindowKind::Settings));
            let id = window::Id::unique();
            let opened = Message::WindowOpened(WindowKind::Settings, id);
            let failed = Message::ChatsOpened(Err("broken".into()));
            let (first, second) = if fails_first {
                (failed, opened)
            } else {
                (opened, failed)
            };
            app.update(first);
            assert_eq!(
                app.update(second),
                [
                    Effect::CheckUse,
                    Effect::CloseWindow(id),
                    Effect::FocusWindow(main)
                ]
            );
            assert_eq!(app.window(WindowKind::Settings), WindowState::Closed);
        }
    }

    #[test]
    fn unusable_chats_give_the_focus_back_first() {
        let (mut app, _dir) = app();
        app.background = true;
        app.update(Message::ShowWindow(WindowKind::Settings));
        app.update(Message::ChatsOpened(Err("broken".into())));
        let id = window::Id::unique();
        assert_eq!(
            app.update(Message::WindowOpened(WindowKind::Settings, id)),
            [
                Effect::ReturnFocus,
                Effect::CloseWindow(id),
                Effect::OpenWindow(WindowKind::Main)
            ]
        );
    }

    #[test]
    fn focus_moves_in_the_main_window_only() {
        let (mut app, _dir) = app();
        open(&mut app);
        open_settings(&mut app);
        let typed = models::Message::Typed(Place::NewChats, "ge".into());
        app.update(Message::Models(typed));
        app.update(Message::Shortcut(
            app.open_window(WindowKind::Main).unwrap(),
            Shortcut::Search,
        ));
        assert!(app.models.typed(Place::NewChats).is_some());
    }

    #[test]
    fn dialog_of_the_main_window_leaves_settings_usable() {
        let (mut app, _dir) = app();
        let main = open(&mut app);
        app.dialog = Some(Confirm {
            question: "Delete?".into(),
            details: "",
            confirm: "Delete",
            focused: Choice::Cancel,
            on_confirm: Message::Quit,
        });
        let id = open_settings(&mut app);
        assert!(finds(&app, main, "Delete?") && !finds(&app, id, "Delete?"));
        app.update(Message::Shortcut(id, Shortcut::Escape));
        assert_eq!(app.window(WindowKind::Settings), WindowState::Closed);
        assert!(app.dialog.is_some());
    }

    #[test]
    fn typed_model_is_given_up_with_its_window() {
        for place in Place::ALL {
            let (mut app, _dir) = app_on(Os::MacOs);
            let main = open(&mut app);
            let settings = open_settings(&mut app);
            let (window, other) = match place {
                Place::Chat => (main, settings),
                Place::NewChats => (settings, main),
            };
            app.update(Message::Models(models::Message::Typed(place, "ge".into())));
            app.update(Message::WindowClosed(other));
            assert!(app.models.typed(place).is_some(), "{place:?}");
            app.update(Message::WindowClosed(window));
            assert_eq!(app.models.typed(place), None, "{place:?}");
        }
    }

    #[test]
    fn settings_stay_when_the_main_window_closes() {
        let (mut app, _dir) = app_on(Os::MacOs);
        let main = open(&mut app);
        let id = open_settings(&mut app);
        assert_eq!(
            app.update(Message::CloseRequested(main)),
            [Effect::CloseWindow(main)]
        );
        assert_eq!(app.window(WindowKind::Settings), WindowState::Open(id));
    }

    #[test]
    fn shortcuts_in_the_about_window() {
        let (mut app, _dir) = app();
        let about = open_about(&mut app);
        assert_eq!(app.update(Message::Shortcut(about, Shortcut::Escape)), []);
        assert_eq!(
            app.update(Message::Shortcut(about, Shortcut::Settings)),
            [Effect::OpenWindow(WindowKind::Settings)]
        );
    }

    #[test]
    fn main_events_come_from_the_main_window_only() {
        let (main, other) = (window::Id::unique(), window::Id::unique());
        assert!(only_from((main, (main, Message::Quit))).is_some());
        assert!(only_from((main, (other, Message::Quit))).is_none());
    }

    #[test]
    fn logged_name_has_no_payload() {
        let error = Message::Core(worker::Event::SaveFailed(
            SaveScope::Settings,
            "secret".into(),
        ));
        assert_eq!(error.name(), "Core");
        assert_eq!(Message::Quit.name(), "Quit");
    }

    #[test]
    fn events_become_messages() {
        use iced::event::Status;
        use iced::keyboard::key::Named;

        let id = window::Id::unique();
        let escape = iced_test::simulator::press_key(Named::Escape, None);
        assert!(matches!(
            on_event(escape.clone(), Status::Ignored, id),
            Some(Message::Shortcut(i, Shortcut::Escape)) if i == id
        ));
        assert!(on_event(escape, Status::Captured, id).is_none());
        // Deletes text in a field, not the chat.
        let named = match Os::current() {
            Os::MacOs => Named::Backspace,
            Os::Windows | Os::Linux => Named::Delete,
        };
        let mut delete = iced_test::simulator::press_key(named, None);
        if let iced::Event::Keyboard(keyboard::Event::KeyPressed { modifiers, .. }) = &mut delete {
            *modifiers = keyboard::Modifiers::COMMAND;
        }
        assert!(matches!(
            on_event(delete.clone(), Status::Ignored, id),
            Some(Message::Shortcut(_, Shortcut::DeleteChat))
        ));
        assert!(on_event(delete, Status::Captured, id).is_none());
        let command_comma = |repeat| {
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Character(",".into()),
                modified_key: keyboard::Key::Character(",".into()),
                physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Comma),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::COMMAND,
                text: Some(",".into()),
                repeat,
            })
        };
        assert!(on_event(command_comma(true), Status::Ignored, id).is_none());
        assert!(
            matches!(
                on_event(command_comma(false), Status::Captured, id),
                Some(Message::Shortcut(_, Shortcut::Settings))
            ),
            "works while a text field has the focus"
        );
        assert!(matches!(
            on_event(
                iced::Event::Window(window::Event::Moved(MOVED)),
                Status::Ignored,
                id
            ),
            Some(Message::WindowMoved(i, MOVED)) if i == id
        ));
    }

    #[test]
    fn rename_and_dialog_events() {
        use iced::event::Status;
        use iced::keyboard::key::Named;
        use iced_test::simulator::press_key;
        use sidebar::Action;

        let id = window::Id::unique();
        let click =
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left));
        assert!(matches!(
            on_rename_event(click, Status::Captured, id),
            Some((i, Message::Sidebar(Action::RenameClick))) if i == id
        ));
        let escape = press_key(Named::Escape, None);
        assert!(matches!(
            on_rename_event(escape.clone(), Status::Captured, id),
            Some((i, Message::Sidebar(Action::Dismiss))) if i == id
        ));
        // Arrives as a shortcut.
        assert!(on_rename_event(escape.clone(), Status::Ignored, id).is_none());

        assert!(matches!(
            on_dialog_event(press_key(Named::Enter, None), Status::Ignored, id),
            Some((i, Message::DialogKey(DialogKey::Press))) if i == id
        ));
        assert!(on_dialog_event(escape, Status::Ignored, id).is_none());
    }

    #[tokio::test]
    async fn ping_round_trips_through_core() {
        let (mut app, _dir) = app();
        let mut events = Box::pin(worker::run(app.store.clone()));
        let ready = events.next().await.unwrap();
        let worker::Event::Ready(tx) = &ready else {
            panic!("first event must be Ready");
        };
        tx.send(Command::Ping).unwrap();
        app.update(Message::Core(ready));
        app.update(Message::Core(events.next().await.unwrap()));
        assert_eq!(app.core_state().pings, 1);
    }

    fn finds(app: &App, id: window::Id, text: &str) -> bool {
        iced_test::simulator(app.view(id)).find(text).is_ok()
    }

    /// Clicks `text` and returns the messages it sends.
    fn click(app: &App, id: window::Id, text: &str) -> Vec<Message> {
        let size = crate::testing::SETTINGS_SIZE;
        let settings = iced::Settings::default();
        let mut ui = iced_test::Simulator::with_size(settings, size, app.view(id));
        ui.click(text).unwrap();
        ui.into_messages().collect()
    }

    #[test]
    fn main_window_shows_sidebar_and_empty_pane() {
        let (mut app, _dir) = app();
        let id = open(&mut app);
        for text in ["+ New chat", "No chat selected"] {
            assert!(finds(&app, id, text), "{text}");
        }
        // Else in the app menu.
        assert_eq!(finds(&app, id, "⚙ Settings"), !ui::HAS_APP_MENU);
        if !ui::HAS_APP_MENU {
            assert!(matches!(
                click(&app, id, "⚙ Settings")[..],
                [Message::ShowWindow(WindowKind::Settings)]
            ));
        }
    }

    #[test]
    fn settings_window_shows_its_sections() {
        let (mut app, _dir) = app();
        let id = open_settings(&mut app);
        let log_dir = app.log_dir.display().to_string();
        let version = ui::about::VERSION_LABEL;
        for text in ["Appearance", "Diagnostics", &log_dir] {
            assert!(finds(&app, id, text), "{text}");
        }
        for text in ["About", version] {
            assert_eq!(finds(&app, id, text), !ui::HAS_APP_MENU, "{text}");
        }
        assert_eq!(app.window(WindowKind::Main), WindowState::Closed);
        if !ui::HAS_APP_MENU {
            assert!(matches!(
                click(&app, id, ui::about::TITLE)[..],
                [Message::ShowWindow(WindowKind::About)]
            ));
        }
    }

    /// Picks the last theme with the mouse and saves it through the core.
    #[test]
    fn theme_picker_saves_through_the_core() {
        let (mut app, _dir) = app();
        let mut rx = with_core(&mut app);
        let id = open_settings(&mut app);
        let mut ui = iced_test::simulator(app.view(id));
        // The picker's own texts are not selectable: go by its label's position.
        let label = ui.find("Theme").unwrap().bounds();
        let picker = Point::new(label.x + label.width + 30.0, label.center_y());
        ui.point_at(picker);
        ui.simulate(iced_test::simulator::click());
        // One row per theme below the picker, each as high as the picker.
        let dark = picker + iced::Vector::new(0.0, 3.0 * (label.height + 10.0));
        ui.point_at(dark);
        let hover = iced::mouse::Event::CursorMoved { position: dark };
        ui.simulate([iced::Event::Mouse(hover)]);
        ui.simulate(iced_test::simulator::click());
        let messages: Vec<_> = ui.into_messages().collect();
        assert_eq!(messages.len(), 1, "{messages:?}");
        for message in messages {
            app.update(message);
        }
        assert_eq!(app.settings().theme, ThemePreference::Dark);
        assert!(matches!(
            rx.try_recv(),
            Ok(Command::SaveSettings(settings)) if settings.theme == ThemePreference::Dark
        ));
    }

    #[test]
    fn sidebar_width_is_saved_once_after_dragging() {
        let (mut app, _dir) = app();
        let window = open(&mut app);
        let mut rx = with_core(&mut app);
        let resize = |app: &mut App, resize| app.update(Message::ResizeSidebar(resize));
        resize(&mut app, Resize::To(300.0));
        assert_eq!(app.settings().sidebar_width, None, "not dragged");
        resize(&mut app, Resize::Start);
        // Grabbed 5 pixels beside the edge, which does not jump there.
        resize(&mut app, Resize::To(265.0));
        assert_eq!(app.settings().sidebar_width, None);
        resize(&mut app, Resize::To(300.0));
        resize(&mut app, Resize::To(315.0));
        assert!(rx.try_recv().is_err());
        resize(&mut app, Resize::End);
        assert!(matches!(
            rx.try_recv(),
            Ok(Command::SaveSettings(settings)) if settings.sidebar_width == Some(310.0)
        ));
        resize(&mut app, Resize::To(350.0));
        assert_eq!(app.settings().sidebar_width, Some(310.0));
        // A quick drag: the first move that arrives is far from the edge.
        resize(&mut app, Resize::Start);
        resize(&mut app, Resize::To(350.0));
        assert_eq!(app.settings().sidebar_width, Some(343.0));
        resize(&mut app, Resize::To(317.0));
        resize(&mut app, Resize::End);
        assert_eq!(app.settings().sidebar_width, Some(310.0));
        resize(&mut app, Resize::Start);
        resize(&mut app, Resize::End);
        assert!(rx.try_recv().is_err(), "only a click");
        resize(&mut app, Resize::Start);
        resize(&mut app, Resize::To(310.0));
        resize(&mut app, Resize::To(320.0));
        app.update(Message::WindowClosed(window));
        assert!(!app.sidebar_resizing);
        assert!(matches!(rx.try_recv(), Ok(Command::SaveSettings(_))));
        resize(&mut app, Resize::Reset);
        assert!(matches!(
            rx.try_recv(),
            Ok(Command::SaveSettings(settings)) if settings.sidebar_width.is_none()
        ));
    }

    #[test]
    fn touch_ends_the_resize() {
        use iced::touch::{Event, Finger};
        let position = Point::new(300.0, 10.0);
        let (id, time) = (Finger(0), None);
        for (event, expected) in [
            (Event::FingerMoved { id, position, time }, Resize::To(300.0)),
            (Event::FingerLifted { id, position, time }, Resize::End),
            (Event::FingerLost { id, position, time }, Resize::End),
        ] {
            let status = iced::event::Status::Ignored;
            let message = on_resize_event(iced::Event::Touch(event), status, window::Id::unique());
            assert!(matches!(message, Some((_, Message::ResizeSidebar(r))) if r == expected));
        }
    }

    #[test]
    fn chosen_fonts_are_saved_and_applied() {
        let (mut app, _dir) = app();
        let mut rx = with_core(&mut app);
        let fonts = FontSettings {
            chat: Some("Arial".into()),
            code: None,
        };
        let effects = app.update(Message::FontsChanged(fonts.clone()));
        assert_eq!(effects, [Effect::ApplyFonts(fonts.clone())]);
        assert!(matches!(
            rx.try_recv(),
            Ok(Command::SaveSettings(settings)) if settings.fonts == fonts
        ));
    }

    #[test]
    fn endpoint_changes_are_saved() {
        let (mut app, _dir) = app();
        let mut rx = with_core(&mut app);
        let endpoint = parley_providers::preset::PRESETS[0].endpoint();
        app.settings.save_endpoint(endpoint.clone());
        app.update(Message::Providers(providers::Message::Choose(
            parley_core::endpoint::PresetId::Groq,
        )));
        assert!(rx.try_recv().is_err());
        app.update(Message::Providers(providers::Message::Remove(endpoint.id)));
        app.update(Message::Providers(providers::Message::ConfirmRemove));
        assert_eq!(
            rx.try_recv().unwrap(),
            Command::SaveSettings(Box::default())
        );
    }

    #[test]
    fn opening_settings_looks_for_the_keys() {
        let (mut app, _dir) = app();
        open(&mut app);
        let endpoint =
            parley_providers::preset::info(parley_core::endpoint::PresetId::Groq).endpoint();
        app.settings.save_endpoint(endpoint.clone());
        let effects = app.update(Message::ShowWindow(WindowKind::Settings));
        let read = providers::Effect::ReadKey(1, endpoint.id);
        assert!(effects.contains(&Effect::Providers(read)));
    }

    #[test]
    fn keep_running_setting_toggles_and_saves() {
        let (mut app, _dir) = app_on(Os::MacOs);
        let mut rx = with_core(&mut app);
        let id = open_settings(&mut app);
        for expected in [false, true] {
            for message in click(&app, id, ui::settings::KEEP_RUNNING_LABEL) {
                app.update(message);
            }
            assert_eq!(app.settings().keep_running, expected);
            assert!(matches!(
                rx.try_recv(),
                Ok(Command::SaveSettings(settings)) if settings.keep_running == expected
            ));
        }
    }

    #[test]
    fn save_failure_is_shown_in_settings() {
        let (mut app, _dir) = app();
        let id = open_settings(&mut app);
        app.update(Message::Core(worker::Event::SaveFailed(
            SaveScope::Settings,
            "disk full".into(),
        )));
        assert!(finds(&app, id, "Could not save settings: disk full"));
    }

    #[test]
    fn window_kinds_index_in_declaration_order() {
        for (i, kind) in WindowKind::ALL.into_iter().enumerate() {
            assert_eq!(kind as usize, i);
        }
    }

    #[tokio::test]
    async fn chats_open_in_the_data_dir() {
        let (mut app, dir) = app();
        assert!(matches!(app.chats(), Chats::Opening));
        let opened = open_chats(app.open_chats.clone()).await;
        let effects = app.update(Message::ChatsOpened(opened));
        let load = sidebar::Effect::Load(store::SessionFilter::Active, None);
        assert!(effects.contains(&Effect::Sidebar(load)), "{effects:?}");
        let Chats::Open(store) = app.chats().clone() else {
            panic!("{:?}", app.chats());
        };
        assert!(app.database.starts_with(dir.path()));
        assert!(app.database.is_file());
        let id = open(&mut app);
        assert!(finds(&app, id, "No chat selected"));

        // Quit waits for what the store still has to do.
        let effects = app.update(Message::Quit);
        assert!(effects.contains(&Effect::RunShutdownHooks), "{effects:?}");
        let call = store.create_session(SessionSettings::default());
        app.shutdown_hooks.clone().run().await;
        assert!(call.now_or_never().is_some_and(|result| result.is_ok()));
    }

    #[tokio::test]
    async fn unusable_chats_block_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(Deps {
            open_chats: Arc::new(|| {
                Err(StoreError::NewerSchema {
                    found: 9,
                    supported: 1,
                })
            }),
            ..deps(&dir)
        });
        let id = open(&mut app);
        let opened = open_chats(app.open_chats.clone()).await;
        assert_eq!(app.update(Message::ChatsOpened(opened)), []);
        let Chats::Failed(error) = app.chats().clone() else {
            panic!("{:?}", app.chats());
        };
        assert!(error.contains("newer version"), "{error}");
        assert!(finds(&app, id, &error));
        assert!(finds(&app, id, &app.database.to_string_lossy()));
        // Nothing else is reachable.
        assert_eq!(
            app.update(Message::ShowWindow(WindowKind::Settings)),
            [Effect::FocusWindow(id)]
        );
        for message in click(&app, id, "Quit") {
            assert!(app.update(message).contains(&Effect::StartQuitTimer));
        }
    }

    #[test]
    fn untracked_window_is_empty() {
        let (app, _dir) = app();
        let id = window::Id::unique();
        assert!(!finds(&app, id, ui::APP_NAME));
        assert_eq!(app.title(id), ui::APP_NAME);
    }

    fn open_about(app: &mut App) -> window::Id {
        assert_eq!(
            app.update(Message::ShowWindow(WindowKind::About)),
            [Effect::OpenWindow(WindowKind::About)]
        );
        assert_eq!(
            app.update(Message::ShowWindow(WindowKind::About)),
            [],
            "already opening"
        );
        let id = window::Id::unique();
        app.update(Message::WindowOpened(WindowKind::About, id));
        id
    }

    #[test]
    fn about_window_opens_alone_and_closes() {
        let (mut app, _dir) = app();
        let id = open_about(&mut app);
        assert_eq!(
            app.window(WindowKind::Main),
            WindowState::Closed,
            "main window untouched"
        );
        assert_eq!(app.title(id), ui::about::TITLE);
        let version = ui::about::VERSION_LABEL;
        assert!(finds(&app, id, version), "About shows {version}");
        assert_eq!(
            app.update(Message::ShowWindow(WindowKind::About)),
            [Effect::FocusWindow(id)]
        );

        for message in click(&app, id, "Close") {
            assert_eq!(app.update(message), [Effect::CloseWindow(id)]);
        }
        assert_eq!(app.lifecycle, Lifecycle::Running);
        assert_eq!(
            app.update(Message::ShowWindow(WindowKind::About)),
            [Effect::OpenWindow(WindowKind::About)]
        );
    }

    #[test]
    fn quit_closes_every_window() {
        let (mut app, _dir) = app();
        let main = open(&mut app);
        let about = open_about(&mut app);
        let effects = app.update(Message::Quit);
        assert!(effects.contains(&Effect::CloseWindow(main)), "{effects:?}");
        assert!(effects.contains(&Effect::CloseWindow(about)), "{effects:?}");
    }

    mod tray;
}
