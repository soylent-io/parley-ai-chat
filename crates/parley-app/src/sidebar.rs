//! State of the session list. Changes go to the store as [`Effect`]s; its
//! answers come back as [`Event`]s.

mod search;

use std::cmp::Reverse;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use iced::Task;
use iced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
use iced::widget::operation::{self, Animation, text_input::select_all};
use jiff::tz::TimeZone;
use parley_core::chat::new_session_settings;
use parley_core::clock::Clock;
use parley_core::domain::{MessageId, SessionId, shown_title};
use parley_core::search::Query;
use parley_core::session_list::{Days, Item, date_label, grouped, next_selection};
use parley_core::settings::Settings;
use parley_core::store::{
    Cursor, SearchHit, SessionFilter, SessionPage, SessionSummary, Store, StoreError,
};

use crate::app::Message;
use crate::downloads::SessionFormat;
use crate::reveal::{Place, reveal};
use crate::shortcut::Shortcut;

pub use search::{Results, Search};

/// Sessions loaded at a time.
const PAGE_SIZE: u32 = 50;
/// Items built above and below the visible ones. The next page loads when the
/// last item is built.
const OVERSCAN: usize = 10;
/// In characters.
const MAX_TITLE_LENGTH: usize = 200;
/// As in "Could not …".
const LOAD: &str = "load the chats";
const SEARCH: &str = "search the chats";
/// The search starts when nothing was typed for this long.
const SEARCH_DELAY: Duration = Duration::from_millis(200);
const MAX_RESULTS: usize = 50;
/// Heights are fixed, so positions are known without building every row.
pub const ROW_HEIGHT: f32 = 30.0;
pub const HEADER_HEIGHT: f32 = 28.0;

pub const LIST_ID: &str = "session-list";
pub const RENAME_ID: &str = "rename-session";
pub const SEARCH_ID: &str = "search";
pub const RESULTS_ID: &str = "search-results";
/// The highlighted result.
pub const RESULT_ID: &str = "search-result";

/// What the user does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    NewChat,
    Select(SessionId),
    Step(Direction),
    OpenMenu(SessionId),
    /// Close the menu or cancel renaming.
    Dismiss,
    StartRename(SessionId),
    RenameInput(String),
    RenameSubmit,
    /// Something was clicked while renaming.
    RenameClick,
    SetPinned(SessionId, bool),
    Archive(SessionId),
    Unarchive(SessionId),
    Export(SessionId, SessionFormat),
    /// Asks first.
    Delete(SessionId),
    ConfirmDelete(SessionId),
    Show(SessionFilter),
    /// Focus the search field and select its text.
    SelectSearch,
    SearchInput(String),
    ClearSearch,
    /// Highlight another result.
    StepResult(Direction),
    OpenResult(SessionId),
    OpenHighlighted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Previous,
    Next,
}

/// Answers from the store and changes of the list's viewport.
#[derive(Debug, Clone)]
pub enum Event {
    PageLoaded(SessionFilter, Result<SessionPage, String>),
    ArchivedCounted(u64),
    /// The session for the new chat.
    Created(SessionSummary),
    Pinned(SessionId, bool),
    /// Archived or unarchived.
    Moved(SessionSummary),
    Deleted(SessionId),
    /// The session as it is stored now, and why renaming failed, if it did.
    Renamed(Option<SessionSummary>, Option<String>),
    /// Answer to [`Effect::Reread`].
    Reread(SessionSummary),
    /// What could not be done, and why.
    Failed(&'static str, String),
    /// [`SEARCH_DELAY`] is over for this text.
    SearchDue(u64),
    Found(u64, Result<Vec<SearchHit>, String>),
    Scrolled(f32),
    /// The list's height changed.
    Resized(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Load(SessionFilter, Option<Cursor>),
    CountArchived,
    Create,
    Rename {
        id: SessionId,
        title: String,
    },
    SetPinned(SessionId, bool),
    Archive(SessionId),
    Unarchive(SessionId),
    /// The app saves it.
    Export(SessionId, SessionFormat),
    /// The app asks, then sends [`Action::ConfirmDelete`].
    AskDelete {
        id: SessionId,
        title: String,
    },
    Delete(SessionId),
    Reread(SessionId),
    /// Sends [`Message::SessionOpened`].
    Open(Option<SessionId>),
    /// Sends [`Message::MatchOpened`].
    OpenMatch(SessionId, Option<MessageId>),
    ScrollTo(f32),
    FocusRename,
    FocusSearch,
    /// Also selects the text.
    SelectSearch,
    /// Sends [`Event::SearchDue`].
    SearchLater(u64),
    Search(u64, Query),
    /// Scroll to the highlighted result.
    RevealResult,
    /// Sends [`Action::RenameSubmit`] if the title field lost the focus.
    CheckRenameFocus,
}

impl Effect {
    pub fn takes_focus(&self) -> bool {
        matches!(
            self,
            Self::FocusRename | Self::FocusSearch | Self::SelectSearch
        )
    }
}

/// What of a list is still to load; the cursor continues it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Paging {
    More(Option<Cursor>),
    Loading(Option<Cursor>),
    /// Retried at the next action or scroll.
    Failed(Option<Cursor>),
    End,
}

#[derive(Debug)]
struct List {
    /// In list order; the loaded part.
    rows: Vec<SessionSummary>,
    paging: Paging,
    scroll: f32,
}

impl List {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            paging: Paging::More(None),
            scroll: 0.0,
        }
    }

    fn position(&self, id: SessionId) -> Option<usize> {
        self.rows.iter().position(|row| row.id == id)
    }

    /// The store's order.
    fn sort(&mut self) {
        self.rows.sort_by_key(|row| Reverse(row.cursor()));
    }

    /// Rows already listed stay: they may have moved since.
    fn append(&mut self, page: SessionPage) {
        let listed: HashSet<_> = self.rows.iter().map(|row| row.id).collect();
        let new = page
            .sessions
            .into_iter()
            .filter(|row| !listed.contains(&row.id));
        self.rows.extend(new);
        self.sort();
        self.paging = match page.next {
            Some(cursor) => Paging::More(Some(cursor)),
            None => Paging::End,
        };
    }

    /// Whether an unarchived session is listed below others not loaded yet.
    fn has_gap(&self) -> bool {
        matches!(
            (&self.paging, self.rows.last()),
            (Paging::More(Some(loaded)), Some(last)) if last.cursor() < *loaded
        )
    }

    /// Whether the store may have more pinned sessions; the others follow them.
    fn is_among_pinned(&self) -> bool {
        match self.paging {
            Paging::More(after) | Paging::Loading(after) | Paging::Failed(after) => {
                after.is_none_or(|cursor| cursor.is_among_pinned())
            }
            Paging::End => false,
        }
    }

    /// The most recently active session, once it is known.
    fn latest(&self) -> Option<SessionId> {
        if self.is_among_pinned() {
            return None;
        }
        let latest = self.rows.iter().max_by_key(|row| (row.updated_at, row.id));
        latest.map(|row| row.id)
    }

    fn allow_retry(&mut self) {
        if let Paging::Failed(after) = self.paging {
            self.paging = Paging::More(after);
        }
    }
}

/// The title being edited.
#[derive(Debug)]
pub struct Rename {
    pub id: SessionId,
    pub text: String,
}

pub struct Sidebar {
    clock: Arc<dyn Clock>,
    time_zone: fn() -> TimeZone,
    /// The store is open.
    ready: bool,
    shown: SessionFilter,
    active: List,
    archived: List,
    archived_count: Option<u64>,
    /// An answer read before the deletion may arrive after it.
    deleted: HashSet<SessionId>,
    /// The session in the chat pane; not necessarily in the shown list.
    selected: Option<SessionId>,
    renaming: Option<Rename>,
    menu: Option<SessionId>,
    search: Search,
    /// "Next session" was pressed at the end of the loaded rows.
    step_on_load: bool,
    /// Height of the list's viewport.
    height: f32,
    /// What failed, and the text for the user.
    error: Option<(&'static str, String)>,
}

impl Sidebar {
    pub fn new(clock: Arc<dyn Clock>, time_zone: fn() -> TimeZone) -> Self {
        Self {
            clock,
            time_zone,
            ready: false,
            shown: SessionFilter::Active,
            active: List::new(),
            archived: List::new(),
            archived_count: None,
            deleted: HashSet::new(),
            selected: None,
            renaming: None,
            menu: None,
            search: Search::default(),
            step_on_load: false,
            // Until it is measured.
            height: crate::geometry::DEFAULT_SIZE.height,
            error: None,
        }
    }

    /// The store can be used from now on.
    pub fn start(&mut self) -> Vec<Effect> {
        self.ready = true;
        let mut effects = self.settle();
        effects.push(Effect::CountArchived);
        effects
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn shown(&self) -> SessionFilter {
        self.shown
    }

    pub fn archived_count(&self) -> Option<u64> {
        self.archived_count
    }

    pub fn renaming(&self) -> Option<&Rename> {
        self.renaming.as_ref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_ref().map(|(_, text)| text.as_str())
    }

    pub fn search(&self) -> &Search {
        &self.search
    }

    /// The session in the chat pane, active or archived.
    pub fn selected(&self) -> Option<&SessionSummary> {
        self.session(self.selected?)
    }

    pub fn is_selected(&self, id: SessionId) -> bool {
        self.selected == Some(id)
    }

    pub fn is_menu_open(&self, id: SessionId) -> bool {
        self.menu == Some(id)
    }

    /// The shown list has no sessions.
    pub fn is_empty(&self) -> bool {
        self.list().rows.is_empty() && self.list().paging == Paging::End
    }

    fn session(&self, id: SessionId) -> Option<&SessionSummary> {
        [&self.active, &self.archived]
            .into_iter()
            .find_map(|list| Some(&list.rows[list.position(id)?]))
    }

    /// The selected session, if it is in the shown list.
    fn selected_shown(&self) -> Option<SessionId> {
        self.selected
            .filter(|&id| self.list().position(id).is_some())
    }

    fn list(&self) -> &List {
        match self.shown {
            SessionFilter::Active => &self.active,
            SessionFilter::Archived => &self.archived,
        }
    }

    fn list_mut(&mut self, filter: SessionFilter) -> &mut List {
        match filter {
            SessionFilter::Active => &mut self.active,
            SessionFilter::Archived => &mut self.archived,
        }
    }

    /// `None` leaves the shortcut without effect.
    pub fn action_for(&self, shortcut: Shortcut) -> Option<Action> {
        match shortcut {
            Shortcut::NewChat => Some(Action::NewChat),
            Shortcut::Search => Some(Action::SelectSearch),
            // The others are for the list, which is not shown.
            _ if self.search.is_active() => None,
            Shortcut::PreviousChat => Some(Action::Step(Direction::Previous)),
            Shortcut::NextChat => Some(Action::Step(Direction::Next)),
            Shortcut::RenameChat => self.selected_shown().map(Action::StartRename),
            Shortcut::ArchiveChat => self.selected_shown().map(Action::Archive),
            // The keys also delete text, which is what they do in the title.
            Shortcut::DeleteChat if self.renaming.is_some() => None,
            Shortcut::DeleteChat => self.selected_shown().map(Action::Delete),
            Shortcut::Quit | Shortcut::Settings | Shortcut::CloseWindow | Shortcut::Escape => None,
        }
    }

    pub fn act(&mut self, action: &Action) -> Vec<Effect> {
        if !self.ready {
            return vec![];
        }
        match action {
            Action::Dismiss => {
                self.dismiss();
                return vec![];
            }
            Action::RenameInput(text) => {
                if let Some(rename) = &mut self.renaming {
                    rename.text = limited(&rename.text, text);
                }
                return vec![];
            }
            // The click may already have ended it.
            Action::RenameClick if self.renaming.is_some() => {
                return vec![Effect::CheckRenameFocus];
            }
            Action::RenameClick => return vec![],
            Action::RenameSubmit if self.renaming.is_none() => return vec![],
            _ => {}
        }
        self.menu = None;
        self.step_on_load = false;
        self.active.allow_retry();
        self.archived.allow_retry();
        self.error = None;
        // Everything else leaves the title field.
        let mut effects = self.finish_rename();
        effects.extend(self.apply(action));
        effects.extend(self.settle());
        effects
    }

    fn apply(&mut self, action: &Action) -> Vec<Effect> {
        match *action {
            Action::NewChat => vec![Effect::Create],
            Action::Select(id) => self.select(id),
            Action::Step(direction) => self.step(direction),
            Action::OpenMenu(id) => {
                self.menu = Some(id);
                vec![]
            }
            Action::StartRename(id) => self.start_rename(id),
            Action::SetPinned(id, pinned) => vec![Effect::SetPinned(id, pinned)],
            Action::Archive(id) if self.active.position(id).is_some() => vec![Effect::Archive(id)],
            Action::Unarchive(id) => vec![Effect::Unarchive(id)],
            Action::Export(id, format) => vec![Effect::Export(id, format)],
            Action::Delete(id) => {
                let Some(session) = self.session(id) else {
                    return vec![];
                };
                vec![Effect::AskDelete {
                    id,
                    title: title(session).to_owned(),
                }]
            }
            Action::ConfirmDelete(id) => vec![Effect::Delete(id)],
            Action::SelectSearch => vec![Effect::SelectSearch],
            Action::SearchInput(ref text) => self.set_search(text.clone()),
            Action::ClearSearch => self.set_search(String::new()),
            Action::StepResult(direction) => {
                self.search.step(direction);
                vec![Effect::RevealResult]
            }
            Action::OpenResult(id) if self.search.highlight(id) => self.open_highlighted(),
            Action::OpenHighlighted if self.search.is_done() => self.open_highlighted(),
            // Not a result for another text. Also tries again if it failed.
            Action::OpenHighlighted => self.begin_search(self.search.generation()),
            Action::Show(filter) => {
                self.shown = filter;
                self.search.end();
                let mut effects = vec![Effect::ScrollTo(self.list().scroll)];
                if self.selected.is_none() && filter == SessionFilter::Active {
                    effects.extend(self.select_latest());
                }
                effects
            }
            _ => vec![],
        }
    }

    fn set_search(&mut self, text: String) -> Vec<Effect> {
        let was_active = self.search.is_active();
        let generation = self.search.set_text(text);
        if self.search.is_active() {
            return vec![Effect::SearchLater(generation)];
        }
        if !was_active {
            return vec![];
        }
        // The list is back where it was, unless another session is open now.
        if self.search.end()
            && let Some(id) = self.selected
        {
            self.reveal(id);
        }
        vec![Effect::ScrollTo(self.list().scroll)]
    }

    fn begin_search(&mut self, generation: u64) -> Vec<Effect> {
        let query = self.search.begin(generation);
        let search = query.map(|query| Effect::Search(generation, query));
        search.into_iter().collect()
    }

    /// The results stay, so the user can try another one.
    fn open_highlighted(&mut self) -> Vec<Effect> {
        let Some((session, message)) = self.search.open() else {
            return vec![];
        };
        let id = session.id;
        // It may be below the loaded rows.
        if self.session(id).is_none() {
            self.place(session);
        }
        self.selected = Some(id);
        // A click took the focus.
        vec![Effect::OpenMatch(id, message), Effect::FocusSearch]
    }

    /// Closes the menu or cancels renaming. False if there is neither.
    pub fn dismiss(&mut self) -> bool {
        self.menu.take().is_some() || self.renaming.take().is_some()
    }

    /// The window and its widgets are gone.
    pub fn window_closed(&mut self) -> Vec<Effect> {
        self.menu = None;
        // A new window starts at the top.
        self.list_mut(self.shown).scroll = 0.0;
        self.finish_rename()
    }

    pub fn on_event(&mut self, event: Event) -> Vec<Effect> {
        let mut effects = match event {
            Event::PageLoaded(filter, result) => self.page_loaded(filter, result),
            Event::ArchivedCounted(count) => {
                self.archived_count = Some(count);
                vec![]
            }
            Event::Created(session) => self.created(session),
            Event::Pinned(id, pinned) => self.keep_in_view(|sidebar| {
                // Only this: a new chat used again has a place the store does not know.
                if let Some(index) = sidebar.active.position(id) {
                    sidebar.active.rows[index].pinned = pinned;
                    sidebar.active.sort();
                }
            }),
            Event::Moved(session) => {
                let mut effects = vec![Effect::CountArchived];
                if session.archived_at.is_some() {
                    effects.extend(self.take_out(session.id));
                }
                self.place(session);
                effects
            }
            Event::Deleted(id) => {
                self.deleted.insert(id);
                self.search.remove(id);
                let mut effects = vec![Effect::CountArchived];
                effects.extend(self.take_out(id));
                effects
            }
            Event::Renamed(stored, error) => {
                if let Some(session) = stored {
                    self.set_title(session.id, session.title.as_deref());
                }
                if let Some(error) = error {
                    self.fail("rename the chat", &error);
                }
                vec![]
            }
            Event::Reread(session) => {
                self.place(session);
                vec![]
            }
            Event::Failed(what, error) => {
                self.fail(what, &error);
                vec![]
            }
            Event::SearchDue(generation) => self.begin_search(generation),
            Event::Found(generation, Ok(hits)) => {
                if self.search.found(generation, hits) {
                    self.error.take_if(|(what, _)| *what == SEARCH);
                    vec![Effect::RevealResult]
                } else {
                    vec![]
                }
            }
            Event::Found(generation, Err(error)) => {
                if self.search.failed(generation) {
                    self.fail(SEARCH, &error);
                }
                vec![]
            }
            Event::Scrolled(offset) => {
                let list = self.list_mut(self.shown);
                list.scroll = offset;
                list.allow_retry();
                vec![]
            }
            Event::Resized(height) => self.keep_in_view(|sidebar| sidebar.height = height),
        };
        effects.extend(self.settle());
        effects
    }

    fn page_loaded(
        &mut self,
        filter: SessionFilter,
        result: Result<SessionPage, String>,
    ) -> Vec<Effect> {
        let step = std::mem::take(&mut self.step_on_load);
        let mut effects = vec![];
        match result {
            Ok(mut page) => {
                // Read before they were archived, unarchived or deleted.
                let other = match filter {
                    SessionFilter::Active => &self.archived,
                    SessionFilter::Archived => &self.active,
                };
                page.sessions.retain(|row| {
                    other.position(row.id).is_none() && !self.deleted.contains(&row.id)
                });
                // Rows may come above the selected one.
                effects = self.keep_in_view(|sidebar| sidebar.list_mut(filter).append(page));
                self.error.take_if(|(what, _)| *what == LOAD);
            }
            Err(error) => {
                let list = self.list_mut(filter);
                if let Paging::Loading(after) = list.paging {
                    list.paging = Paging::Failed(after);
                }
                self.fail(LOAD, &error);
                return vec![];
            }
        }
        if self.selected.is_none() && filter == SessionFilter::Active {
            effects.extend(self.select_latest());
        } else if step && filter == self.shown {
            effects.extend(self.step(Direction::Next));
        }
        effects
    }

    /// Shows the new chat above those not pinned. A reused one is still where it
    /// was in the store, which only moves sessions when messages are added.
    fn created(&mut self, mut session: SessionSummary) -> Vec<Effect> {
        let latest = self.active.rows.iter().map(|row| row.updated_at).max();
        let top = latest.map_or(0, |latest| latest + 1);
        session.updated_at = self.clock.now().max(top);
        let id = session.id;
        self.place(session);
        self.shown = SessionFilter::Active;
        self.search.end();
        self.active.scroll = 0.0;
        // It may be below many pinned ones.
        self.reveal(id);
        self.selected = Some(id);
        // Even if it is open: a reused chat has new settings.
        vec![Effect::Open(Some(id)), Effect::ScrollTo(self.active.scroll)]
    }

    fn fail(&mut self, what: &'static str, error: &str) {
        tracing::warn!(error, "could not {what}");
        self.error = Some((what, format!("Could not {what}: {error}")));
    }

    /// Puts the session where it belongs, replacing its old row.
    fn place(&mut self, session: SessionSummary) {
        if self.deleted.contains(&session.id) {
            return;
        }
        self.remove(session.id);
        let list = self.list_mut(if session.archived_at.is_none() {
            SessionFilter::Active
        } else {
            SessionFilter::Archived
        });
        list.rows.push(session);
        list.sort();
    }

    fn remove(&mut self, id: SessionId) {
        self.active.rows.retain(|row| row.id != id);
        self.archived.rows.retain(|row| row.id != id);
    }

    fn set_title(&mut self, id: SessionId, title: Option<&str>) {
        for list in [&mut self.active, &mut self.archived] {
            if let Some(index) = list.position(id) {
                list.rows[index].title = title.map(str::to_owned);
            }
        }
    }

    fn select(&mut self, id: SessionId) -> Vec<Effect> {
        if self.selected.replace(id) == Some(id) {
            return vec![];
        }
        vec![Effect::Open(Some(id))]
    }

    fn select_latest(&mut self) -> Vec<Effect> {
        match self.active.latest() {
            Some(id) => self.select_and_reveal(id),
            None => vec![],
        }
    }

    fn select_and_reveal(&mut self, id: SessionId) -> Vec<Effect> {
        let mut effects = self.select(id);
        effects.extend(self.reveal(id));
        effects
    }

    /// Removes the session's row; if it was selected, selects its neighbour.
    fn take_out(&mut self, id: SessionId) -> Vec<Effect> {
        if self.selected != Some(id) {
            self.remove(id);
            return vec![];
        }
        // The user may be looking at the other list by now.
        let next = [&self.active, &self.archived]
            .into_iter()
            .find_map(|list| next_selection(&list.rows, id));
        self.remove(id);
        if let Some(next) = next {
            return self.select_and_reveal(next);
        }
        self.selected = None;
        // Back from the archived list before its last session was deleted.
        if self.shown == SessionFilter::Active
            && let Some(id) = self.active.latest()
        {
            return self.select_and_reveal(id);
        }
        vec![Effect::Open(None)]
    }

    fn step(&mut self, direction: Direction) -> Vec<Effect> {
        let list = self.list();
        let selected = self.selected.and_then(|id| list.position(id));
        let index = match (selected, direction) {
            (None, _) => Some(0),
            (Some(index), Direction::Next) => Some(index + 1),
            (Some(index), Direction::Previous) => index.checked_sub(1),
        };
        if let Some(row) = index.and_then(|index| list.rows.get(index)) {
            return self.select_and_reveal(row.id);
        }
        self.step_on_load = direction == Direction::Next && list.paging != Paging::End;
        // The next page loads once the end is in view.
        match self.selected {
            Some(id) if self.step_on_load => self.reveal(id),
            _ => vec![],
        }
    }

    /// Archived sessions are not renamed.
    fn start_rename(&mut self, id: SessionId) -> Vec<Effect> {
        let Some(index) = self.active.position(id) else {
            return vec![];
        };
        let text = self.active.rows[index].title.clone().unwrap_or_default();
        self.renaming = Some(Rename { id, text });
        let mut effects = self.reveal(id);
        effects.push(Effect::FocusRename);
        effects
    }

    fn finish_rename(&mut self) -> Vec<Effect> {
        let Some(Rename { id, text }) = self.renaming.take() else {
            return vec![];
        };
        let title = text.trim().to_owned();
        let Some(session) = self.session(id) else {
            return vec![];
        };
        if title.is_empty() || session.title.as_ref() == Some(&title) {
            return vec![];
        }
        self.set_title(id, Some(&title));
        vec![Effect::Rename { id, title }]
    }

    /// After every change: loads the next page if it is needed, and leaves
    /// the title field or menu of a row that is no longer built.
    fn settle(&mut self) -> Vec<Effect> {
        if !self.ready {
            return vec![];
        }
        let items = self.items();
        let built = self.built(&items);
        let is_built = |id| {
            self.item_index(&items, id)
                .is_some_and(|index| built.contains(&index))
        };
        let menu = self.menu.filter(|&id| is_built(id));
        let rename_hidden = self.renaming.as_ref().is_some_and(|r| !is_built(r.id));
        self.menu = menu;
        let mut effects = vec![];
        if rename_hidden {
            effects.extend(self.finish_rename());
        }
        let shown = self.shown;
        let list = self.list_mut(shown);
        if (built.end == items.len() || list.has_gap() || list.is_among_pinned())
            && let Paging::More(after) = list.paging
        {
            list.paging = Paging::Loading(after);
            effects.push(Effect::Load(shown, after));
        }
        effects
    }

    /// The shown list's rows and headers. Archived sessions are not grouped.
    pub fn items(&self) -> Vec<Item> {
        match self.shown {
            SessionFilter::Active => {
                let days = Days::new(self.clock.now(), &(self.time_zone)());
                grouped(&self.active.rows, &days)
            }
            SessionFilter::Archived => (0..self.archived.rows.len()).map(Item::Session).collect(),
        }
    }

    pub fn row(&self, index: usize) -> &SessionSummary {
        &self.list().rows[index]
    }

    pub fn item_index(&self, items: &[Item], id: SessionId) -> Option<usize> {
        let row = self.list().position(id)?;
        items.iter().position(|&item| item == Item::Session(row))
    }

    /// The items to build: the visible ones and [`OVERSCAN`] around them.
    pub fn built(&self, items: &[Item]) -> Range<usize> {
        let top = self.scroll(items);
        let first = items_above(items, top);
        // One more is partly visible.
        let end = items_above(items, top + self.height) + 1;
        first.saturating_sub(OVERSCAN)..(end + OVERSCAN).min(items.len())
    }

    /// The offset the list is drawn at: it may have become shorter.
    fn scroll(&self, items: &[Item]) -> f32 {
        let end = (items_height(items) - self.height).max(0.0);
        self.list().scroll.clamp(0.0, end)
    }

    /// Scrolls just enough to show the row, with the header above it.
    fn reveal(&mut self, id: SessionId) -> Vec<Effect> {
        let Some(Some(to)) = self.offset_for(id) else {
            return vec![];
        };
        self.list_mut(self.shown).scroll = to;
        vec![Effect::ScrollTo(to)]
    }

    /// Makes the change; scrolls if it would move the selected row out of view.
    fn keep_in_view(&mut self, change: impl FnOnce(&mut Self)) -> Vec<Effect> {
        let in_view = self
            .selected
            .filter(|&id| self.offset_for(id) == Some(None));
        change(self);
        match in_view {
            // The list comes back where it was.
            Some(id) if !self.search.is_active() => self.reveal(id),
            _ => vec![],
        }
    }

    /// Where to scroll to show the row, or `Some(None)` if it is in view.
    #[allow(clippy::option_option)]
    fn offset_for(&self, id: SessionId) -> Option<Option<f32>> {
        let items = self.items();
        let index = self.item_index(&items, id)?;
        let first = match index.checked_sub(1) {
            Some(above) if matches!(items[above], Item::Header(_)) => above,
            _ => index,
        };
        let top = items_height(&items[..first]);
        let bottom = items_height(&items[..=index]);
        let now = self.scroll(&items);
        let to = now.max(bottom - self.height).min(top);
        // Exact: unchanged unless moved above.
        #[allow(clippy::float_cmp)]
        let is_in_view = to == now;
        Some((!is_in_view).then_some(to))
    }

    /// The row whose menu is open, and its top edge relative to the viewport.
    pub fn menu(&self) -> Option<(&SessionSummary, f32)> {
        let id = self.menu?;
        let items = self.items();
        let index = self.item_index(&items, id)?;
        let y = items_height(&items[..index]) - self.scroll(&items);
        Some((self.session(id)?, y))
    }

    /// When the session was last active.
    pub fn date(&self, session: &SessionSummary) -> String {
        date_label(session.updated_at, self.clock.now(), &(self.time_zone)())
    }

    pub fn height(&self) -> f32 {
        self.height
    }
}

pub fn title(session: &SessionSummary) -> &str {
    shown_title(session.title.as_deref())
}

fn item_height(item: Item) -> f32 {
    match item {
        Item::Header(_) => HEADER_HEIGHT,
        Item::Session(_) => ROW_HEIGHT,
    }
}

pub fn items_height(items: &[Item]) -> f32 {
    items.iter().copied().map(item_height).sum()
}

/// `new`, with what was inserted into `old` shortened to fit the limit.
fn limited(old: &str, new: &str) -> String {
    let (old, new): (Vec<_>, Vec<_>) = (old.chars().collect(), new.chars().collect());
    let same = |(a, b): &(&char, &char)| a == b;
    let after = old.iter().rev().zip(new.iter().rev());
    let after = after.take_while(same).count();
    let (old, end) = (&old[..old.len() - after], new.len() - after);
    let before = old.iter().zip(&new[..end]).take_while(same).count();
    let excess = new.len().saturating_sub(MAX_TITLE_LENGTH);
    let kept = end.saturating_sub(excess).max(before);
    new[..kept].iter().chain(&new[end..]).collect()
}

/// How many of the items end at or above `y`.
fn items_above(items: &[Item], y: f32) -> usize {
    let mut bottom = 0.0;
    let above = items.iter().take_while(|&&item| {
        bottom += item_height(item);
        bottom <= y
    });
    above.count()
}

/// Turns an effect into a task. Store calls are made here, in order.
pub fn perform(effect: Effect, store: &Store, settings: &Settings) -> Task<Message> {
    fn answer<T: Send + 'static>(
        what: &'static str,
        reply: impl Future<Output = parley_core::store::Result<T>> + Send + 'static,
        event: impl FnOnce(T) -> Event + Send + 'static,
    ) -> Task<Message> {
        Task::perform(reply, move |result| {
            Message::SidebarEvent(match result {
                Ok(value) => event(value),
                Err(error) => Event::Failed(what, error.to_string()),
            })
        })
    }

    match effect {
        Effect::Load(filter, after) => {
            let page = store.list_sessions(filter, after, PAGE_SIZE);
            Task::perform(page, move |page| {
                let page = page.map_err(|e| e.to_string());
                Message::SidebarEvent(Event::PageLoaded(filter, page))
            })
        }
        Effect::CountArchived => answer(
            "count the archived chats",
            store.count_archived(),
            Event::ArchivedCounted,
        ),
        Effect::Create => answer(
            "create a chat",
            store.empty_session(new_session_settings(settings)),
            Event::Created,
        ),
        Effect::Rename { id, title } => {
            let done = store.rename_session(id, title);
            let stored = store.session_summary(id);
            let renamed = async move {
                let error = done.await.err().map(|error| error.to_string());
                Event::Renamed(stored.await.ok(), error)
            };
            Task::perform(renamed, Message::SidebarEvent)
        }
        Effect::SetPinned(id, pinned) => {
            answer("change the pin", store.set_pinned(id, pinned), move |()| {
                Event::Pinned(id, pinned)
            })
        }
        Effect::Archive(id) | Effect::Unarchive(id) => {
            let done = if matches!(effect, Effect::Archive(_)) {
                store.archive_session(id)
            } else {
                store.unarchive_session(id)
            };
            let session = store.session_summary(id);
            answer(
                "move the chat",
                async move {
                    done.await?;
                    session.await
                },
                Event::Moved,
            )
        }
        Effect::Delete(id) => answer("delete the chat", store.delete_session(id), move |()| {
            Event::Deleted(id)
        }),
        Effect::Reread(id) => Task::future(store.session_summary(id)).then(|result| match result {
            Ok(session) => Task::done(Message::SidebarEvent(Event::Reread(session))),
            // Deleted meanwhile.
            Err(StoreError::NotFound) => Task::none(),
            Err(error) => {
                let failed = Event::Failed("update the list", error.to_string());
                Task::done(Message::SidebarEvent(failed))
            }
        }),
        Effect::Open(id) => Task::done(Message::SessionOpened(id)),
        Effect::OpenMatch(session, message) => Task::done(Message::MatchOpened(session, message)),
        Effect::ScrollTo(y) => scroll_to(LIST_ID, AbsoluteOffset { x: 0.0, y }, Animation::Instant),
        Effect::FocusRename => crate::ui::focus(RENAME_ID).chain(select_all(RENAME_ID)),
        Effect::FocusSearch => crate::ui::focus(SEARCH_ID),
        Effect::SelectSearch => crate::ui::focus(SEARCH_ID).chain(select_all(SEARCH_ID)),
        Effect::SearchLater(generation) => {
            Task::perform(tokio::time::sleep(SEARCH_DELAY), move |()| {
                Message::SidebarEvent(Event::SearchDue(generation))
            })
        }
        Effect::Search(generation, query) => {
            Task::perform(store.search(query, MAX_RESULTS), move |hits| {
                let hits = hits.map_err(|e| e.to_string());
                Message::SidebarEvent(Event::Found(generation, hits))
            })
        }
        Effect::RevealResult => reveal(RESULTS_ID, RESULT_ID, Place::InView),
        Effect::CheckRenameFocus => operation::is_focused(RENAME_ID).then(|focused| {
            if focused {
                Task::none()
            } else {
                Task::done(Message::Sidebar(Action::RenameSubmit))
            }
        }),
        // Answered by the app.
        Effect::AskDelete { .. } | Effect::Export(..) => Task::none(),
    }
}

#[cfg(test)]
mod tests;
