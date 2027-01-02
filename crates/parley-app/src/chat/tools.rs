//! The tool calls of a reply: they run one by one after the step that asked for
//! them, each only if the user allows it.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt as _;
use iced::Task;
use parley_core::attachment;
use parley_core::chat::{self, Decision, Next, Progress, ToolCall};
use parley_core::clock::UnixMillis;
use parley_core::domain::{
    Attachment, AttachmentKind, Message as ChatMessage, MessageId, MessagePart, MessageStatus,
    ResourceRef, ResultContent, Role, SessionId, ToolInput, ToolOutcome, Usage,
};
use parley_core::mcp::{ServerId, ToolOverrides};
use parley_core::settings::Settings;
use parley_core::store::{NewTurn, Store};
use parley_core::tools::{
    Approval, SignInWanted, ToolContent, ToolDef, ToolError, ToolOutput, ToolRegistry,
};

use super::{ActiveReply, Chat, Effect, Event, OpenChat, State, Turn};
use crate::app::Message;

/// Right after a card starts to ask, is moved or is uncovered, a click was meant for
/// what was there before: perhaps the second one of a double click.
pub const TOO_EARLY: UnixMillis = 500;

pub fn is_too_early(now: UnixMillis, since: UnixMillis) -> bool {
    (0..TOO_EARLY).contains(&(now - since))
}

/// The step is complete and its calls run.
pub(super) struct Calling {
    /// The reply with the calls.
    reply: MessageId,
    /// Up to that reply.
    pub history: Vec<ChatMessage>,
    /// Stored as soon as it has a result.
    pub results: ChatMessage,
    /// When the current call began to ask or to run.
    since: UnixMillis,
    /// What the held call waits for.
    pub(super) sign_in: Option<SignIn>,
}

pub(super) struct SignIn {
    wanted: SignInWanted,
    /// The user started it on the card.
    is_started: bool,
}

impl Calling {
    pub fn new(reply: &ChatMessage, history: Vec<ChatMessage>, now: UnixMillis) -> Self {
        Self {
            reply: reply.id,
            history,
            results: results(reply.session_id, vec![], now),
            since: now,
            sign_in: None,
        }
    }
}

pub(super) fn results(
    session_id: SessionId,
    parts: Vec<MessagePart>,
    created_at: UnixMillis,
) -> ChatMessage {
    ChatMessage {
        id: MessageId::generate(),
        session_id,
        role: Role::Tool,
        parts,
        attachments: vec![],
        created_at,
        status: MessageStatus::Complete,
        usage: Usage::default(),
        model: None,
    }
}

/// A call the user allowed.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolRun {
    pub session: SessionId,
    /// The reply with the call.
    pub reply: MessageId,
    pub call: ToolCall,
}

/// What a call gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    pub content: Vec<ResultContent>,
    /// Those in `content`.
    pub files: Vec<Attachment>,
    pub resources: Vec<ResourceRef>,
    pub is_error: bool,
}

/// A part of a card that can be shown or hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardPart {
    Details,
    /// The end of long arguments.
    AllArguments,
    /// The end of a long result.
    AllResult,
}

/// A call as it is shown.
#[derive(Debug, PartialEq)]
pub struct Card<'a> {
    pub id: &'a str,
    /// From the registry if it knows the tool.
    pub name: String,
    pub state: CardState<'a>,
    /// What its server asked for.
    pub inputs: &'a [ToolInput],
    /// What the result has or refers to.
    pub resources: &'a [ResourceRef],
}

#[derive(Debug, PartialEq)]
pub enum CardState<'a> {
    /// The model still writes the arguments.
    Writing,
    /// For the calls before it.
    Waiting,
    Asking,
    Running(Duration),
    /// The server with this name wants a sign-in.
    SignIn {
        server: &'a ServerId,
        name: &'a str,
        /// The browser is open for it.
        is_started: bool,
    },
    Ended(ToolOutcome, &'a [ResultContent]),
    /// Its result was lost, e.g. because Parley crashed: it may have run.
    Unknown,
}

impl Chat {
    /// Those the chat can use, whatever its model supports: during a turn those of
    /// the current step.
    pub fn tools(&self, session: SessionId) -> Arc<[ToolDef]> {
        let active = self
            .replies
            .get(&session)
            .map(|reply| &reply.settings.tools);
        let open = self.open.as_ref().filter(|open| open.id == session);
        match active.or_else(|| open?.tool_choice()) {
            Some(chosen) => self.tools.tools(chosen),
            None => Arc::default(),
        }
    }

    /// The turn at the end stopped after tool calls.
    pub fn can_continue(&self, open: &OpenChat, settings: &Settings) -> bool {
        self.can_start(open, settings) && chat::can_continue(open.stored())
    }

    pub(super) fn continue_turn(&mut self, settings: &Settings) -> Vec<Effect> {
        let open = self.open.as_ref();
        if open.is_some_and(|open| self.can_continue(open, settings)) {
            self.start_turn(settings, Turn::default())
        } else {
            vec![]
        }
    }

    /// A call runs in the open chat, which shows for how long.
    pub fn shows_running_call(&self) -> bool {
        let open = self.open.as_ref();
        let active = open.and_then(|open| self.replies.get(&open.id));
        active.is_some_and(|active| active.calls.running().is_some())
    }

    /// The calls of the message with this index. `tools`: see [`Self::tools`].
    pub fn cards<'a>(
        &'a self,
        open: &'a OpenChat,
        index: usize,
        tools: &[ToolDef],
    ) -> Vec<Card<'a>> {
        let Some(message) = open.messages.get(index).map(|view| &view.message) else {
            return vec![];
        };
        let results = open.messages.get(index + 1).map(|view| &view.message);
        let results = results.filter(|results| results.role == Role::Tool);
        let active = self.replies.get(&open.id);
        let shown_name = |name: &str| {
            let tool = tools.iter().find(|tool| tool.spec.name == name);
            tool.map_or(name, |tool| &tool.display_name).to_owned()
        };
        let mut cards: Vec<_> = message
            .tool_calls()
            .map(|call| {
                let result = results.and_then(|results| results.tool_result(call.id));
                let state = match result {
                    Some(result) => CardState::Ended(result.outcome, result.content),
                    None => active
                        .and_then(|active| self.state_now(active, message.id, call.id))
                        .unwrap_or(CardState::Unknown),
                };
                let inputs = match (&state, active) {
                    (CardState::Running(_) | CardState::SignIn { .. }, Some(active)) => {
                        active.calls.inputs()
                    }
                    _ => result.map_or(&[][..], |result| result.inputs),
                };
                Card {
                    id: call.id,
                    name: shown_name(call.name),
                    state,
                    inputs,
                    resources: result.map_or(&[], |result| result.resources),
                }
            })
            .collect();
        if let Some(ActiveReply {
            state: State::Streaming(streaming),
            ..
        }) = active
            && streaming.message.id == message.id
            // They arrive together, at the end.
            && cards.is_empty()
        {
            cards.extend(streaming.announced.iter().map(|(id, name)| Card {
                id,
                name: shown_name(name),
                state: CardState::Writing,
                inputs: &[],
                resources: &[],
            }));
        }
        cards
    }

    fn state_now<'a>(
        &self,
        active: &'a ActiveReply,
        reply: MessageId,
        call: &str,
    ) -> Option<CardState<'a>> {
        let calling = match &active.state {
            State::Calling(calling) if calling.reply == reply => calling,
            State::Streaming(streaming) if streaming.message.id == reply => {
                return Some(CardState::Waiting);
            }
            _ => return None,
        };
        let is_this = |current: Option<&ToolCall>| current.is_some_and(|c| c.id == call);
        Some(if is_this(active.calls.asking()) {
            CardState::Asking
        } else if is_this(active.calls.running()) {
            let time = u64::try_from(self.clock.now() - calling.since).unwrap_or(0);
            CardState::Running(Duration::from_millis(time))
        } else if let Some(sign_in) = calling.sign_in.as_ref()
            && is_this(active.calls.held())
        {
            CardState::SignIn {
                server: &sign_in.wanted.server,
                name: &sign_in.wanted.name,
                is_started: sign_in.is_started,
            }
        } else {
            CardState::Waiting
        })
    }

    /// The cards are elsewhere now, or no longer covered.
    pub fn cards_moved(&mut self) {
        self.moved = self.clock.now();
    }

    /// Escape answered a server. Pressed twice, it does not also stop the reply or an edit.
    pub fn escaped(&mut self) {
        self.escaped = self.clock.now();
    }

    /// Whether Escape in a field is meant for it.
    pub fn takes_escape(&mut self) -> bool {
        let now = self.clock.now();
        let is_meant = !is_too_early(now, self.escaped);
        if !is_meant {
            self.escaped = now;
        }
        is_meant
    }

    /// Nobody can have seen yet what is where.
    pub fn has_new_cards(&self) -> bool {
        is_too_early(self.clock.now(), self.moved)
    }

    pub fn moved_at(&self) -> UnixMillis {
        self.moved
    }

    /// The server of the chat's running call asked for this.
    pub fn note_input(&mut self, session: SessionId, input: ToolInput) -> Vec<Effect> {
        let active = self.replies.get_mut(&session);
        if !active.is_some_and(|active| active.calls.asked(input)) {
            return vec![];
        }
        let Some(open) = self.open_as(session) else {
            return vec![];
        };
        let effects = open.grown();
        // The line is above what the server still asks for.
        self.cards_moved();
        effects
    }

    /// Something was added to a card of the open chat.
    pub fn card_grew(&mut self) -> Vec<Effect> {
        self.open.as_mut().map_or_default(|open| open.grown())
    }

    /// The user answered the card of this call in the open chat.
    pub(super) fn decide(
        &mut self,
        reply: MessageId,
        call: &str,
        decision: Decision,
    ) -> Vec<Effect> {
        let Some(session) = self.open.as_ref().map(|open| open.id) else {
            return vec![];
        };
        let now = self.clock.now();
        let tools = self.tools(session);
        let Some(active) = self.replies.get_mut(&session) else {
            return vec![];
        };
        let State::Calling(calling) = &active.state else {
            return vec![];
        };
        if calling.reply != reply {
            return vec![];
        }
        if is_too_early(now, calling.since.max(self.moved)) {
            return vec![self.focus()];
        }
        let Some(progress) = active.calls.decide(call, decision, &tools) else {
            return vec![];
        };
        if let Next::Run(allowed) = &progress.next
            && allowed.id == call
            && decision == Decision::AlwaysAllow
        {
            let ToolCall { name, origin, .. } = allowed;
            self.tools.set_approval(name, origin, Approval::AlwaysAllow);
        }
        let mut effects = self.progressed(session, progress, vec![]);
        // The button took the focus.
        effects.push(self.focus());
        effects
    }

    /// The call of this reply waits until the user has signed in.
    pub(super) fn sign_in_needed(
        &mut self,
        session: SessionId,
        reply: MessageId,
        call: &str,
        wanted: SignInWanted,
    ) -> Vec<Effect> {
        let tools = self.tools(session);
        let now = self.clock.now();
        let Some(ActiveReply {
            state: State::Calling(calling),
            calls,
            work,
            ..
        }) = self.replies.get_mut(&session)
        else {
            return vec![];
        };
        if calling.reply != reply {
            return vec![];
        }
        if calls.hold(call) {
            calling.since = now;
            calling.sign_in = Some(SignIn {
                wanted,
                is_started: false,
            });
            let mut effects = Vec::from_iter(work.take().map(Effect::EndStream));
            effects.extend(self.open_as(session).map_or_default(|open| open.grown()));
            return effects;
        }
        match calls.refused(call, &wanted.to_string(), &tools) {
            Some(progress) => self.progressed(session, progress, vec![]),
            None => vec![],
        }
    }

    /// The user answered the card of this held call in the open chat: starts the
    /// sign-in, or goes on without the call.
    pub(super) fn answer_sign_in(
        &mut self,
        reply: MessageId,
        call: &str,
        sign_in: bool,
    ) -> Vec<Effect> {
        let Some(session) = self.open.as_ref().map(|open| open.id) else {
            return vec![];
        };
        let now = self.clock.now();
        let tools = self.tools(session);
        let Some(ActiveReply {
            state: State::Calling(calling),
            calls,
            ..
        }) = self.replies.get_mut(&session)
        else {
            return vec![];
        };
        if calling.reply != reply || calls.held().is_none_or(|held| held.id != call) {
            return vec![];
        }
        let Some(waiting) = &mut calling.sign_in else {
            return vec![];
        };
        if is_too_early(now, calling.since.max(self.moved)) {
            return vec![self.focus()];
        }
        if sign_in {
            // The button for the other answer is there now.
            calling.since = now;
            waiting.is_started = true;
            return vec![Effect::SignIn(waiting.wanted.server.clone()), self.focus()];
        }
        let waited = calling.sign_in.take();
        let reason = waited.as_ref().map(|waited| waited.wanted.to_string());
        let Some(progress) = calls.refused(call, &reason.unwrap_or_default(), &tools) else {
            return vec![];
        };
        let mut effects = self.progressed(session, progress, vec![]);
        effects.extend(self.sign_in_left(waited.as_ref()));
        // The button took the focus.
        effects.push(self.focus());
        effects
    }

    /// A call does not wait for its sign-in any more: ends that if no other one does.
    pub(super) fn sign_in_left(&self, left: Option<&SignIn>) -> Option<Effect> {
        let left = left.filter(|left| left.is_started)?;
        let server = &left.wanted.server;
        let is_wanted = self.waiting_for(server).any(|(_, is_started)| is_started);
        (!is_wanted).then(|| Effect::CancelSignIn(server.clone()))
    }

    /// The sessions whose calls wait for a sign-in to this server, and whether the
    /// user started it there.
    fn waiting_for(&self, server: &ServerId) -> impl Iterator<Item = (SessionId, bool)> {
        self.replies.iter().filter_map(move |(session, active)| {
            let State::Calling(calling) = &active.state else {
                return None;
            };
            let sign_in = calling.sign_in.as_ref()?;
            (sign_in.wanted.server == *server).then_some((*session, sign_in.is_started))
        })
    }

    /// A sign-in to this server ended, perhaps one from Settings. If it failed, only
    /// the calls end that waited for it; `error` says why.
    pub fn sign_in_ended(
        &mut self,
        server: &ServerId,
        is_signed_in: bool,
        error: Option<&str>,
    ) -> Vec<Effect> {
        let waiting = self.waiting_for(server);
        let waiting = waiting.filter(|(_, is_started)| is_signed_in || *is_started);
        let sessions: Vec<_> = waiting.map(|(session, _)| session).collect();
        let mut effects = vec![];
        for session in sessions {
            let tools = self.tools(session);
            let Some(ActiveReply {
                state: State::Calling(calling),
                calls,
                ..
            }) = self.replies.get_mut(&session)
            else {
                continue;
            };
            let progress = if is_signed_in {
                calls.signed_in(&tools)
            } else {
                let sign_in = calling.sign_in.as_ref();
                let held = calls.held().map(|call| call.id.clone());
                sign_in.zip(held).and_then(|(sign_in, call)| {
                    let wanted = sign_in.wanted.to_string();
                    let parts = [Some(wanted.as_str()), error];
                    let reason = parts.into_iter().flatten().collect::<Vec<_>>();
                    calls.refused(&call, &reason.join("\n"), &tools)
                })
            };
            if let Some(progress) = progress {
                effects.extend(self.progressed(session, progress, vec![]));
            }
        }
        effects
    }

    pub(super) fn tool_done(
        &mut self,
        session: SessionId,
        reply: MessageId,
        call: &str,
        result: ToolResult,
    ) -> Vec<Effect> {
        let tools = self.tools(session);
        let ToolResult {
            content,
            files,
            resources,
            is_error,
        } = result;
        let progress = match self.replies.get_mut(&session) {
            Some(ActiveReply {
                state: State::Calling(calling),
                calls,
                ..
            }) if calling.reply == reply => calls.ran(call, content, resources, is_error, &tools),
            _ => None,
        };
        match progress {
            Some(progress) => self.progressed(session, progress, files),
            // Stopped in the meantime.
            None if files.is_empty() => vec![],
            None => vec![Effect::Discard(files.iter().map(|file| file.id).collect())],
        }
    }

    /// Stores new results, with their files, and goes on.
    pub(super) fn progressed(
        &mut self,
        session: SessionId,
        progress: Progress,
        files: Vec<Attachment>,
    ) -> Vec<Effect> {
        let Some(active) = self.replies.get_mut(&session) else {
            return vec![];
        };
        let State::Calling(calling) = &mut active.state else {
            return vec![];
        };
        let Progress { results, next } = progress;
        let ended = active.work.take().map(Effect::EndStream);
        let mut effects = Vec::from_iter(ended);
        let mut shown = None;
        if !results.is_empty() {
            calling.results.parts.extend(results);
            let ids = files.iter().map(|file| file.id);
            calling.results.attachments.extend(ids);
            let results = calling.results.clone();
            effects.push(Effect::SaveToolResults(Box::new(results.clone())));
            shown = Some(results);
        }
        calling.since = self.clock.now();
        calling.sign_in = None;
        match next {
            Next::Ask => {}
            Next::Run(call) => effects.push(Effect::RunTool(Box::new(ToolRun {
                session,
                reply: calling.reply,
                call,
            }))),
            Next::Step => {
                let mut history = std::mem::take(&mut calling.history);
                history.push(calling.results.clone());
                active.state = State::Starting {
                    history,
                    sent: None,
                    stopped: false,
                };
                let turn = NewTurn {
                    model: active.model.clone(),
                    ..NewTurn::default()
                };
                effects.push(Effect::Start(session, Box::new(turn), None));
            }
            Next::End => {
                self.replies.remove(&session);
            }
        }
        let Some(open) = self.open_as(session) else {
            return effects;
        };
        if open.settings.is_none() {
            if shown.is_some() {
                // What is being loaded is behind.
                effects.extend(self.load());
            }
            return effects;
        }
        if let Some(results) = shown {
            open.put(results);
            effects.extend(open.add_files(files));
        }
        // The cards changed.
        effects.extend(open.grown());
        effects
    }
}

/// Finds out which tools there are. Aborting the task gives up.
pub fn prepare_tools(
    session: SessionId,
    reply: MessageId,
    chosen: ToolOverrides,
    tools: Arc<dyn ToolRegistry>,
) -> Task<Message> {
    let prepared = async move {
        let prepared = AssertUnwindSafe(tools.prepare(&chosen));
        if prepared.catch_unwind().await.is_err() {
            tracing::error!("preparing the tools panicked");
        }
    };
    Task::perform(prepared, move |()| {
        Message::ChatEvent(Event::ToolsReady(session, reply))
    })
}

/// Runs the tool. Aborting the task cancels the call.
pub fn run_tool(run: ToolRun, tools: Arc<dyn ToolRegistry>, store: Store) -> Task<Message> {
    let ToolRun {
        session,
        reply,
        call,
    } = run;
    let ToolCall {
        id,
        name,
        input,
        origin,
    } = call;
    let ran = async move {
        // A card must not wait forever for a call that will not end.
        let called = AssertUnwindSafe(tools.call(session, &name, &origin, input));
        let error = match called.catch_unwind().await {
            Ok(Ok(output)) => return Ok(stored(output, &store).await),
            Ok(Err(ToolError::SignInRequired(wanted))) => return Err(wanted),
            Ok(Err(error)) => error.to_string(),
            Err(_) => {
                tracing::error!(tool = name, "the call of a tool panicked");
                "Parley failed while the tool was called. The tool may have run.".into()
            }
        };
        Ok(ToolResult {
            content: vec![text(error)],
            files: vec![],
            resources: vec![],
            is_error: true,
        })
    };
    Task::perform(ran, move |ran| {
        Message::ChatEvent(match ran {
            Ok(result) => Event::ToolDone(session, reply, id, Box::new(result)),
            Err(wanted) => Event::SignInNeeded(session, reply, id, wanted),
        })
    })
}

fn text(text: String) -> ResultContent {
    ResultContent::Text { text }
}

/// Stores the images like attached ones.
async fn stored(output: ToolOutput, store: &Store) -> ToolResult {
    let (mut content, mut files) = (Vec::new(), Vec::new());
    for part in output.content {
        let (media_type, bytes) = match part {
            ToolContent::Text(part) => {
                content.push(text(part));
                continue;
            }
            ToolContent::Image { media_type, bytes } => (media_type, bytes),
        };
        let name = format!("image-{}", files.len() + 1);
        let stored = attachment::ingest_bytes(store, bytes, name, Some(media_type)).await;
        content.push(match stored {
            Ok(file) if file.kind == AttachmentKind::Image => {
                let id = file.id;
                files.push(file);
                ResultContent::Attachment { id }
            }
            Ok(file) => {
                // Left over files are removed at a later start.
                let _ = store.discard_attachments(vec![file.id]).await;
                text("(The tool returned an image that is none.)".into())
            }
            Err(error) => text(format!("(The tool returned an image. {error})")),
        });
    }
    ToolResult {
        content,
        files,
        resources: output.resources,
        is_error: output.is_error,
    }
}
