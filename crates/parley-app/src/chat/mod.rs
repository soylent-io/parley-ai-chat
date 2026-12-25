//! State of the chat pane and of the replies being streamed.
//!
//! [`Chat::act`] and [`Chat::on_event`] are pure and return [`Effect`]s; the app
//! performs them ([`perform`], [`stream_reply`]). Replies are independent of the
//! open session: they continue while another one or none is shown.

mod editor;
mod highlight;
mod message_view;
mod scroll;

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use futures::stream::{self, BoxStream};
use iced::Task;
use iced::widget::{operation, text_editor};
use parley_core::chat::{self, Batch};
use parley_core::clock::{Clock, UnixMillis};
use parley_core::domain::{
    AttachmentId, Message as ChatMessage, MessageId, MessageStatus, Role, Session, SessionId,
    SessionSettings,
};
use parley_core::endpoint::Endpoint;
use parley_core::llm::{ChatEvent, EndpointContext};
use parley_core::settings::Settings;
use parley_core::store::{
    BegunTurn, MessageEdit, MessageUpdate, NewMessage, NewTurn, Store, StoreError,
};
use parley_platform::opener;
use parley_platform::secrets::SecretError;

use crate::app::Message;
use crate::background::WorkId;
use crate::services::Services;

pub use editor::Editor;
pub use highlight::HighlightCache;
pub use message_view::MessageView;
pub use scroll::{Position, Scroll};

/// How often a reply is saved while it streams.
const SAVE_INTERVAL: Duration = Duration::from_secs(3);

pub const MESSAGES_ID: &str = "chat-messages";
pub const COMPOSER_ID: &str = "composer";
pub const EDITOR_ID: &str = "message-editor";

/// What the user does.
#[derive(Debug, Clone)]
pub enum Action {
    Edit(text_editor::Action),
    Send,
    Stop,
    /// Replace the reply at the end, failed or not.
    Retry,
    /// Open the editor on this message.
    EditMessage(MessageId),
    EditorInput(text_editor::Action),
    RemoveAttachment(AttachmentId),
    CancelEdit,
    /// May ask first ([`Effect::AskResend`]).
    SaveEdit,
    /// Go ahead with the edit of this message.
    ConfirmEdit(MessageId),
    ToggleThinking(MessageId),
    Copy(String),
    OpenLink(String),
    JumpToLatest,
}

/// Answers to effects, and changes of the message list's viewport.
#[derive(Debug, Clone)]
pub enum Event {
    /// For the opening with this number.
    Loaded(u64, Result<(Session, Vec<ChatMessage>), String>),
    /// The messages of a turn are stored: the user's, unless it is a retry, and
    /// the empty reply.
    Started(SessionId, Box<BegunTurn>),
    NotStarted(SessionId, String),
    Reply(SessionId, MessageId, Batch),
    /// The request could not be made; the text is for the user.
    ReplyFailed(SessionId, MessageId, String),
    /// [`SAVE_INTERVAL`] is over.
    SaveDue(SessionId, MessageId),
    /// Something about this session failed; the text is for the user.
    Failed(SessionId, String),
    Scrolled(Position),
    /// The message list has this height.
    ListResized(f32),
    /// All messages together have this height.
    ContentResized(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Load(u64, SessionId),
    Start(SessionId, Box<NewTurn>),
    /// Runs until it is aborted or its last batch ([`stream_reply`]).
    Stream(Box<Step>),
    /// Forget the stream; closes the connection if it is still open.
    EndStream(WorkId),
    SaveLater(SessionId, MessageId),
    Save(Box<ChatMessage>),
    /// Sends [`Message::SessionChanged`].
    Changed(SessionId),
    Copy(String),
    OpenLink(SessionId, String),
    ScrollToEnd,
    ScrollTo(f32),
    FocusComposer,
    FocusEditor,
    /// Ask whether to delete this many messages after the edited one.
    AskResend {
        edited: MessageId,
        deleted: usize,
    },
}

/// What a new turn begins with.
#[derive(Default)]
struct Turn {
    /// For a session without one.
    title: Option<String>,
    /// Removes this message and those after it.
    delete_from: Option<MessageId>,
    edit: Option<MessageEdit>,
    /// The user's.
    text: Option<String>,
}

/// One request to the provider.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    session: SessionId,
    reply: MessageId,
    endpoint: Endpoint,
    model: String,
    settings: SessionSettings,
    history: Vec<ChatMessage>,
}

impl Step {
    pub fn session(&self) -> SessionId {
        self.session
    }
}

/// Whether the composer can send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness<'a> {
    /// The messages are not loaded.
    Loading,
    NoEndpoint,
    /// This endpoint has no default model.
    NoModel(&'a str),
    Ready,
}

/// The turn being answered: from sending until the last step ended.
struct ActiveReply {
    endpoint: Endpoint,
    model: String,
    settings: SessionSettings,
    state: State,
}

enum State {
    /// The messages are being stored.
    Starting {
        history: Vec<ChatMessage>,
        /// Goes back to the composer if that fails.
        text: Option<String>,
        /// Goes back to the editor.
        edit: Option<MessageEdit>,
        /// Stop was pressed.
        stopped: bool,
    },
    Streaming(Streaming),
}

struct Streaming {
    message: ChatMessage,
    thinking: ThinkingTime,
    /// [`Event::SaveDue`] is on its way.
    save_scheduled: bool,
    /// Set as soon as the effect is performed.
    work: Option<WorkId>,
}

/// When the first thinking arrived, and how long it took until the answer.
#[derive(Debug, Clone, Copy, Default)]
struct ThinkingTime {
    since: Option<UnixMillis>,
    took: Option<Duration>,
}

impl ThinkingTime {
    fn update(&mut self, reply: &ChatMessage, ended: bool, now: UnixMillis) {
        if self.since.is_none() && !reply.thinking().is_empty() {
            self.since = Some(now);
        }
        if let Some(since) = self.since
            && self.took.is_none()
            && (ended || !reply.text().is_empty())
        {
            let took = u64::try_from(now - since).unwrap_or(0);
            self.took = Some(Duration::from_millis(took));
        }
    }
}

/// The session in the chat pane.
pub struct OpenChat {
    pub id: SessionId,
    /// Identifies the latest [`Effect::Load`].
    load: u64,
    /// `None` until loaded.
    settings: Option<SessionSettings>,
    pub messages: Vec<MessageView>,
    pub composer: text_editor::Content,
    pub error: Option<String>,
    pub scroll: Scroll,
}

impl OpenChat {
    fn stored(&self) -> impl DoubleEndedIterator<Item = &ChatMessage> {
        self.messages.iter().map(|view| &view.message)
    }

    fn view_mut(&mut self, id: MessageId) -> Option<&mut MessageView> {
        // The one that changes is the last.
        self.messages.iter_mut().rev().find(|m| m.message.id == id)
    }

    pub fn readiness<'a>(&'a self, settings: &'a Settings) -> Readiness<'a> {
        let Some(session) = &self.settings else {
            return Readiness::Loading;
        };
        match chat::resolve_target(settings, session) {
            None => Readiness::NoEndpoint,
            Some(chat::Target {
                endpoint,
                model: None,
            }) => Readiness::NoModel(&endpoint.name),
            Some(_) => Readiness::Ready,
        }
    }

    /// There is something to send.
    pub fn has_text(&self) -> bool {
        has_text(&self.composer)
    }

    /// Adds the message unless it was loaded with the others.
    fn add(&mut self, message: ChatMessage) {
        if self.view_mut(message.id).is_none() {
            self.messages.push(MessageView::new(message));
        }
    }

    /// Shows the newer state of a reply.
    fn show(&mut self, reply: &ChatMessage, thinking: ThinkingTime) -> Vec<Effect> {
        let Some(view) = self.view_mut(reply.id) else {
            return vec![];
        };
        view.update(reply, thinking.took);
        self.grown()
    }

    /// Back to the end, whatever the user was reading.
    fn follow(&mut self) -> Vec<Effect> {
        self.scroll.follow();
        vec![Effect::ScrollToEnd]
    }

    /// After the messages grew.
    fn grown(&self) -> Vec<Effect> {
        if self.scroll.is_following() {
            vec![Effect::ScrollToEnd]
        } else {
            vec![]
        }
    }
}

pub struct Chat {
    clock: Arc<dyn Clock>,
    open: Option<OpenChat>,
    /// At most one per session.
    replies: HashMap<SessionId, ActiveReply>,
    /// Unsent texts of the other sessions.
    drafts: HashMap<SessionId, String>,
    /// Messages being edited, at most one per session.
    editors: HashMap<SessionId, Editor>,
    loads: u64,
}

impl Chat {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            open: None,
            replies: HashMap::new(),
            drafts: HashMap::new(),
            editors: HashMap::new(),
            loads: 0,
        }
    }

    pub fn open_chat(&self) -> Option<&OpenChat> {
        self.open.as_ref()
    }

    /// A reply is on its way in this session: Stop instead of Send.
    pub fn is_replying(&self, session: SessionId) -> bool {
        self.replies.contains_key(&session)
    }

    /// A turn can begin.
    fn can_start(&self, open: &OpenChat, settings: &Settings) -> bool {
        !self.is_replying(open.id) && open.readiness(settings) == Readiness::Ready
    }

    /// The reply at the end can be replaced.
    pub fn can_retry(&self, open: &OpenChat, settings: &Settings) -> bool {
        self.reply_to_replace(open, settings).is_some()
    }

    /// Its first message.
    fn reply_to_replace(&self, open: &OpenChat, settings: &Settings) -> Option<MessageId> {
        let can_start = self.can_start(open, settings);
        can_start.then(|| chat::plan_regenerate(open.stored()))?
    }

    /// Shows this session; also called when the open one changed in the store.
    pub fn open(&mut self, session: Option<SessionId>) -> Vec<Effect> {
        let previous = self.open.take();
        let mut composer = None;
        let mut scroll = Scroll::default();
        if let Some(previous) = previous {
            scroll = previous.scroll.reset();
            if session == Some(previous.id) {
                composer = Some(previous.composer);
            } else {
                self.keep_draft(previous.id, previous.composer.text());
            }
        }
        let Some(id) = session else {
            return vec![];
        };
        let composer =
            composer.unwrap_or_else(|| typed(&self.drafts.remove(&id).unwrap_or_default()));
        self.open = Some(OpenChat {
            id,
            load: 0,
            settings: None,
            messages: Vec::new(),
            composer,
            error: None,
            scroll,
        });
        let mut effects = self.load();
        // An editor is drawn only once the messages are loaded, perhaps out of
        // view.
        effects.push(Effect::FocusComposer);
        effects
    }

    fn keep_draft(&mut self, session: SessionId, text: String) {
        if !text.trim().is_empty() {
            self.drafts.insert(session, text);
        }
    }

    fn load(&mut self) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        self.loads += 1;
        open.load = self.loads;
        open.settings = None;
        vec![Effect::Load(open.load, open.id)]
    }

    /// The pane is visible again: its widgets are new.
    pub fn shown(&mut self) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let scroll = match open.scroll.restore() {
            Some(offset) => Effect::ScrollTo(offset),
            None => Effect::ScrollToEnd,
        };
        let focus = if self.editors.contains_key(&open.id) {
            Effect::FocusEditor
        } else {
            Effect::FocusComposer
        };
        vec![scroll, focus]
    }

    /// The session was deleted.
    pub fn forget(&mut self, session: SessionId) -> Vec<Effect> {
        self.drafts.remove(&session);
        self.editors.remove(&session);
        self.open.take_if(|open| open.id == session);
        match self.replies.remove(&session) {
            Some(ActiveReply {
                state: State::Streaming(streaming),
                ..
            }) => streaming.work.map(Effect::EndStream).into_iter().collect(),
            _ => vec![],
        }
    }

    /// Quit aborts the streams: save what they sent. Replies not stored yet are
    /// marked as stopped at the next start.
    pub fn quit(&mut self) -> Vec<Effect> {
        let sessions: Vec<_> = self.replies.keys().copied().collect();
        let stopped = sessions
            .into_iter()
            .flat_map(|session| self.finish(session, MessageStatus::Stopped));
        stopped.collect()
    }

    /// Which task streams the session's reply.
    pub fn streaming_as(&mut self, session: SessionId, id: WorkId) {
        if let Some(ActiveReply {
            state: State::Streaming(streaming),
            ..
        }) = self.replies.get_mut(&session)
        {
            streaming.work = Some(id);
        }
    }

    pub fn act(&mut self, action: Action, settings: &Settings) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let id = open.id;
        match action {
            Action::Edit(action) => {
                open.composer.perform(action);
                vec![]
            }
            Action::Send => self.send(settings),
            Action::Retry => self.retry(settings),
            Action::EditMessage(message) => self.edit_message(message),
            Action::EditorInput(action) => {
                if let Some(editor) = self.editors.get_mut(&id) {
                    editor.text.perform(action);
                }
                vec![]
            }
            Action::RemoveAttachment(attachment) => {
                if let Some(editor) = self.editors.get_mut(&id) {
                    editor.attachments.retain(|kept| *kept != attachment);
                }
                // The button took the focus.
                vec![Effect::FocusEditor]
            }
            Action::CancelEdit => {
                self.editors.remove(&id);
                vec![Effect::FocusComposer]
            }
            Action::SaveEdit => self.save_edit(settings, None),
            Action::ConfirmEdit(message) => self.save_edit(settings, Some(message)),
            Action::Stop => {
                let mut effects = self.stop(id);
                // The button took the focus.
                effects.push(Effect::FocusComposer);
                effects
            }
            Action::ToggleThinking(message) => {
                let Some(view) = open.view_mut(message) else {
                    return vec![];
                };
                view.thinking_open = !view.thinking_open;
                // Or the end stays in place and the section moves away.
                vec![Effect::ScrollTo(open.scroll.hold())]
            }
            Action::Copy(text) => vec![Effect::Copy(text)],
            Action::OpenLink(url) if opener::is_allowed(&url) => vec![Effect::OpenLink(id, url)],
            Action::OpenLink(_) => vec![],
            Action::JumpToLatest => open.follow(),
        }
    }

    fn send(&mut self, settings: &Settings) -> Vec<Effect> {
        let Some(open) = self.open.as_ref().filter(|open| open.has_text()) else {
            return vec![];
        };
        let text = open.composer.text();
        let is_first = open.messages.iter().all(|m| m.message.role != Role::User);
        let turn = Turn {
            title: is_first.then(|| chat::derive_title(&text)).flatten(),
            text: Some(text),
            ..Turn::default()
        };
        self.start_turn(settings, turn)
    }

    fn retry(&mut self, settings: &Settings) -> Vec<Effect> {
        let open = self.open.as_ref();
        let Some(first) = open.and_then(|open| self.reply_to_replace(open, settings)) else {
            return vec![];
        };
        let turn = Turn {
            delete_from: Some(first),
            ..Turn::default()
        };
        self.start_turn(settings, turn)
    }

    /// Begins a turn in the open session. Does nothing if it cannot be sent now.
    fn start_turn(&mut self, settings: &Settings, turn: Turn) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let Some(session) = open.settings.clone() else {
            return vec![];
        };
        let Some(target) = chat::resolve_target(settings, &session) else {
            return vec![];
        };
        let Some(model) = target.model.map(str::to_owned) else {
            return vec![];
        };
        let Entry::Vacant(reply) = self.replies.entry(open.id) else {
            return vec![];
        };
        let resolved = target.applied_to(session.clone());
        let deleted = |view: &MessageView| Some(view.message.id) == turn.delete_from;
        if let Some(first) = open.messages.iter().position(deleted) {
            open.messages.truncate(first);
        }
        if let Some(edit) = &turn.edit
            && let Some(view) = open.view_mut(edit.id)
        {
            view.message.parts = edit.parts();
            view.message.attachments.clone_from(&edit.attachments);
        }
        if turn.text.is_some() {
            open.composer = text_editor::Content::new();
        }
        let user = turn.text.as_deref();
        let new = NewTurn {
            settings: (resolved != session).then(|| resolved.clone()),
            title: turn.title,
            delete_from: turn.delete_from,
            edit: turn.edit.clone(),
            user: user.map(|text| NewMessage::text(Role::User, text)),
            model: model.clone(),
        };
        reply.insert(ActiveReply {
            endpoint: target.endpoint.clone(),
            model,
            settings: resolved.clone(),
            state: State::Starting {
                history: open.stored().cloned().collect(),
                text: turn.text,
                edit: turn.edit,
                stopped: false,
            },
        });
        open.settings = Some(resolved);
        open.error = None;
        let mut effects = vec![Effect::Start(open.id, Box::new(new))];
        effects.extend(open.follow());
        effects.push(Effect::FocusComposer);
        effects
    }

    fn stop(&mut self, session: SessionId) -> Vec<Effect> {
        if let Some(ActiveReply {
            state: State::Starting { stopped, .. },
            ..
        }) = self.replies.get_mut(&session)
        {
            // Finished once it is stored.
            *stopped = true;
            return vec![];
        }
        self.finish(session, MessageStatus::Stopped)
    }

    pub fn on_event(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Loaded(load, result) => self.loaded(load, result),
            Event::Started(session, begun) => self.started(session, *begun),
            Event::NotStarted(session, error) => self.not_started(session, error),
            Event::Reply(session, reply, batch) => self.receive(session, reply, batch),
            Event::ReplyFailed(session, reply, error) => {
                if self.streaming(session, reply).is_some() {
                    self.finish(session, MessageStatus::Failed { error })
                } else {
                    vec![]
                }
            }
            Event::SaveDue(session, reply) => match self.streaming(session, reply) {
                Some(streaming) => {
                    streaming.save_scheduled = false;
                    vec![Effect::Save(Box::new(streaming.message.clone()))]
                }
                None => vec![],
            },
            Event::Failed(session, error) => {
                if let Some(open) = self.open_as(session) {
                    open.error = Some(error);
                }
                vec![]
            }
            Event::ListResized(height) => {
                if let Some(open) = &mut self.open {
                    open.scroll.list_resized(height);
                }
                vec![]
            }
            Event::ContentResized(height) => {
                if let Some(open) = &mut self.open {
                    open.scroll.content_resized(height);
                }
                vec![]
            }
            Event::Scrolled(position) => {
                let open = self.open.as_mut();
                if open.is_some_and(|open| open.scroll.moved(position)) {
                    // Then the end also stays in view when the window is resized.
                    vec![Effect::ScrollToEnd]
                } else {
                    vec![]
                }
            }
        }
    }

    /// The session's stream, if it still writes this reply.
    fn streaming(&mut self, session: SessionId, reply: MessageId) -> Option<&mut Streaming> {
        match &mut self.replies.get_mut(&session)?.state {
            State::Streaming(streaming) if streaming.message.id == reply => Some(streaming),
            _ => None,
        }
    }

    /// The open session, if it is this one.
    fn open_as(&mut self, session: SessionId) -> Option<&mut OpenChat> {
        self.open.as_mut().filter(|open| open.id == session)
    }

    fn loaded(
        &mut self,
        load: u64,
        result: Result<(Session, Vec<ChatMessage>), String>,
    ) -> Vec<Effect> {
        let Some(open) = self.open.as_mut().filter(|open| open.load == load) else {
            return vec![];
        };
        let (session, mut messages) = match result {
            Ok(loaded) => loaded,
            Err(error) => {
                open.error = Some(format!("Could not load the chat: {error}"));
                return vec![];
            }
        };
        let active = self.replies.get(&open.id);
        for message in &mut messages {
            if active.is_none() && message.status == MessageStatus::Streaming {
                // Its end could not be saved.
                message.status = MessageStatus::Stopped;
            }
        }
        open.messages = messages.into_iter().map(MessageView::new).collect();
        if let Some(ActiveReply {
            state: State::Streaming(streaming),
            ..
        }) = active
        {
            // What was stored is behind.
            open.show(&streaming.message, streaming.thinking);
        }
        open.settings = Some(session.settings);
        open.follow()
    }

    fn started(&mut self, session: SessionId, begun: BegunTurn) -> Vec<Effect> {
        let Some(active) = self.replies.get_mut(&session) else {
            return vec![];
        };
        let State::Starting {
            history, stopped, ..
        } = &mut active.state
        else {
            return vec![];
        };
        let stopped = *stopped;
        let mut history = std::mem::take(history);
        history.extend(begun.user.clone());
        active.state = State::Streaming(Streaming {
            message: begun.reply.clone(),
            thinking: ThinkingTime::default(),
            save_scheduled: false,
            work: None,
        });
        let mut effects = Vec::new();
        if let Some(open) = self.open_as(session)
            && open.settings.is_some()
        {
            for message in begun.user.into_iter().chain([begun.reply]) {
                open.add(message);
            }
            effects.extend(open.grown());
        }
        if stopped {
            effects.extend(self.finish(session, MessageStatus::Stopped));
        } else {
            effects.extend(self.start_step(session, history));
            effects.push(Effect::Changed(session));
        }
        effects
    }

    /// Sends one request of the session's turn.
    fn start_step(&self, session: SessionId, history: Vec<ChatMessage>) -> Option<Effect> {
        let active = self.replies.get(&session)?;
        let State::Streaming(streaming) = &active.state else {
            return None;
        };
        Some(Effect::Stream(Box::new(Step {
            session,
            reply: streaming.message.id,
            endpoint: active.endpoint.clone(),
            model: active.model.clone(),
            settings: active.settings.clone(),
            history,
        })))
    }

    fn not_started(&mut self, session: SessionId, error: String) -> Vec<Effect> {
        let Some(ActiveReply {
            state: State::Starting { text, edit, .. },
            ..
        }) = self.replies.remove(&session)
        else {
            // Deleted.
            return vec![];
        };
        if let Some(edit) = edit {
            self.editors.insert(session, Editor::new(edit));
        }
        let Some(open) = self.open_as(session) else {
            if let Some(text) = text {
                let draft = self.drafts.remove(&session).unwrap_or_default();
                self.drafts.insert(session, before(text, &draft));
            }
            return vec![];
        };
        open.error = Some(error);
        if let Some(text) = text {
            open.composer = typed(&before(text, &open.composer.text()));
        }
        // Shows a reply again that should have been replaced.
        self.load()
    }

    fn receive(&mut self, session: SessionId, reply: MessageId, batch: Batch) -> Vec<Effect> {
        let now = self.clock.now();
        let Some(ActiveReply {
            endpoint,
            model,
            state: State::Streaming(streaming),
            ..
        }) = self.replies.get_mut(&session)
        else {
            return vec![];
        };
        if streaming.message.id != reply {
            return vec![];
        }
        let mut done = false;
        for event in batch.events {
            done |= matches!(event, ChatEvent::Done { .. });
            chat::apply(&mut streaming.message, event);
        }
        if let Some(error) = batch.error {
            let status = chat::failed(&error, &EndpointContext { endpoint, model });
            return self.finish(session, status);
        }
        if done {
            return self.step_ended(session);
        }
        streaming.thinking.update(&streaming.message, false, now);
        let mut effects = Vec::new();
        if !streaming.save_scheduled {
            streaming.save_scheduled = true;
            effects.push(Effect::SaveLater(session, reply));
        }
        // Not `open_as`: `streaming` is borrowed.
        if let Some(open) = self.open.as_mut().filter(|open| open.id == session) {
            effects.extend(open.show(&streaming.message, streaming.thinking));
        }
        effects
    }

    /// The provider's reply is complete. Without tool calls that is the end of
    /// the turn; with them it goes on with another [`Self::start_step`].
    fn step_ended(&mut self, session: SessionId) -> Vec<Effect> {
        self.finish(session, MessageStatus::Complete)
    }

    /// Ends the turn, however it went. A turn whose messages are not stored yet
    /// is only forgotten.
    fn finish(&mut self, session: SessionId, status: MessageStatus) -> Vec<Effect> {
        let Some(ActiveReply {
            state: State::Streaming(streaming),
            ..
        }) = self.replies.remove(&session)
        else {
            return vec![];
        };
        let Streaming {
            mut message,
            mut thinking,
            work,
            ..
        } = streaming;
        message.status = status;
        thinking.update(&message, true, self.clock.now());
        let mut effects: Vec<_> = work.map(Effect::EndStream).into_iter().collect();
        effects.push(Effect::Save(Box::new(message.clone())));
        let Some(open) = self.open_as(session) else {
            return effects;
        };
        if open.settings.is_some() {
            effects.extend(open.show(&message, thinking));
        } else {
            // What is being loaded is behind.
            effects.extend(self.load());
        }
        effects
    }
}

fn has_text(content: &text_editor::Content) -> bool {
    content.lines().any(|line| !line.text.trim().is_empty())
}

/// The cursor is at the end.
fn typed(text: &str) -> text_editor::Content {
    let mut content = text_editor::Content::with_text(text);
    content.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
    content
}

/// The text of a message that was not sent, and what was typed since.
fn before(unsent: String, newer: &str) -> String {
    if newer.trim().is_empty() {
        unsent
    } else {
        unsent + "\n\n" + newer
    }
}

/// Turns an effect into a task. Store calls are made here, in order. Streams are
/// for [`stream_reply`].
pub fn perform(effect: Effect, store: &Store, services: &Services) -> Task<Message> {
    match effect {
        Effect::Load(load, id) => {
            let (session, messages) = (store.session(id), store.list_messages(id));
            let loaded = async move { Ok((session.await?, messages.await?)) };
            Task::perform(loaded, move |result: Result<_, StoreError>| {
                Message::ChatEvent(Event::Loaded(load, result.map_err(|e| e.to_string())))
            })
        }
        Effect::Start(session, turn) => {
            Task::perform(store.begin_turn(session, *turn), move |result| {
                Message::ChatEvent(match result {
                    Ok(begun) => Event::Started(session, Box::new(begun)),
                    Err(error) => {
                        let error = format!("Could not store the message: {error}");
                        Event::NotStarted(session, error)
                    }
                })
            })
        }
        Effect::SaveLater(session, reply) => {
            Task::perform(tokio::time::sleep(SAVE_INTERVAL), move |()| {
                Message::ChatEvent(Event::SaveDue(session, reply))
            })
        }
        Effect::Save(message) => save(*message, store),
        Effect::Changed(session) => Task::done(Message::SessionChanged(session)),
        Effect::Copy(text) => iced::clipboard::write(text),
        Effect::OpenLink(session, url) => {
            let services = services.clone();
            let open = async move { (services.open_url(&url).await, url) };
            Task::future(open).then(move |(opened, url)| {
                if opened {
                    return Task::none();
                }
                let error = format!("Cannot open {url}");
                Task::done(Message::ChatEvent(Event::Failed(session, error)))
            })
        }
        Effect::ScrollToEnd => operation::snap_to_end(MESSAGES_ID),
        Effect::ScrollTo(y) => {
            operation::scroll_to(MESSAGES_ID, operation::AbsoluteOffset { x: 0.0, y })
        }
        Effect::FocusComposer => operation::focus(COMPOSER_ID),
        Effect::FocusEditor => operation::focus(EDITOR_ID),
        // Handled by the app, which owns the running tasks and the dialog.
        Effect::Stream(_) | Effect::EndStream(_) | Effect::AskResend { .. } => Task::none(),
    }
}

fn save(message: ChatMessage, store: &Store) -> Task<Message> {
    let (id, session) = (message.id, message.session_id);
    let ended = message.status != MessageStatus::Streaming;
    let update = MessageUpdate {
        parts: message.parts,
        status: message.status,
        usage: message.usage,
    };
    Task::future(store.update_message(id, update)).then(move |result| match result {
        // Its last activity changed.
        Ok(()) if ended => Task::done(Message::SessionChanged(session)),
        // The session was deleted.
        Ok(()) | Err(StoreError::NotFound) => Task::none(),
        Err(error) => {
            tracing::warn!(%error, "could not save a reply");
            let error = format!("Could not save the reply: {error}");
            Task::done(Message::ChatEvent(Event::Failed(session, error)))
        }
    })
}

/// Sends the request and reports the reply. Dropping the stream cancels the
/// request.
pub fn stream_reply(step: Step, services: Services) -> BoxStream<'static, Message> {
    let Step {
        session,
        reply,
        endpoint,
        model,
        settings,
        history,
    } = step;
    let events = async move {
        let protocol = services.protocol(&endpoint).await?;
        let request = chat::build_request(&model, &settings, &history);
        Ok(protocol.stream(request))
    };
    stream::once(events)
        .flat_map(move |events: Result<_, SecretError>| match events {
            Ok(events) => chat::coalesce(events)
                .map(move |batch| Event::Reply(session, reply, batch))
                .boxed(),
            Err(error) => {
                let failed = Event::ReplyFailed(session, reply, error.to_string());
                stream::once(std::future::ready(failed)).boxed()
            }
        })
        .map(Message::ChatEvent)
        .boxed()
}

#[cfg(test)]
mod tests;
