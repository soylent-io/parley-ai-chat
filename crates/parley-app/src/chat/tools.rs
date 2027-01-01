//! The tool calls of a reply: they run one by one after the step that asked for
//! them, each only if the user allows it.

use std::sync::Arc;
use std::time::Duration;

use iced::Task;
use parley_core::attachment;
use parley_core::chat::{self, Decision, Next, Progress, ToolCall};
use parley_core::clock::UnixMillis;
use parley_core::domain::{
    Attachment, AttachmentKind, Message as ChatMessage, MessageId, MessagePart, MessageStatus,
    ResultContent, Role, SessionId, ToolOutcome, Usage,
};
use parley_core::settings::Settings;
use parley_core::store::{NewTurn, Store};
use parley_core::tools::{Approval, ToolContent, ToolDef, ToolRegistry};
use serde_json::Value;

use super::{ActiveReply, Chat, Effect, Event, OpenChat, State, Turn};
use crate::app::Message;
use crate::background::WorkId;

/// Right after a card starts to ask, a click was meant for what was there before:
/// perhaps the second one of a double click on the card above.
pub(super) const TOO_EARLY: UnixMillis = 500;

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
    /// Runs the current call.
    pub work: Option<WorkId>,
}

impl Calling {
    pub fn new(reply: &ChatMessage, history: Vec<ChatMessage>, now: UnixMillis) -> Self {
        Self {
            reply: reply.id,
            history,
            results: results(reply.session_id, vec![], now),
            since: now,
            work: None,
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
    pub arguments: Option<Arguments<'a>>,
    pub state: CardState<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arguments<'a> {
    Valid(&'a Value),
    /// As they came.
    Invalid(&'a str),
}

#[derive(Debug, PartialEq)]
pub enum CardState<'a> {
    /// The model still writes the arguments.
    Writing,
    /// For the calls before it.
    Waiting,
    Asking,
    Running(Duration),
    Ended(ToolOutcome, &'a [ResultContent]),
    /// Nothing is known: Parley ended before.
    NotRun,
}

impl Chat {
    /// Those the chat can use, whatever its model supports.
    pub fn tools(&self, session: SessionId) -> Arc<[ToolDef]> {
        self.tools.tools(session)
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
            .parts
            .iter()
            .filter_map(|part| {
                let MessagePart::ToolUse {
                    id,
                    name,
                    input,
                    invalid_input,
                    ..
                } = part
                else {
                    return None;
                };
                let arguments = match invalid_input {
                    Some(raw) => Arguments::Invalid(raw),
                    None => Arguments::Valid(input),
                };
                let ended = results.and_then(|results| ended(results, id));
                let state = ended.or_else(|| self.state_now(active?, message.id, id));
                Some(Card {
                    id,
                    name: shown_name(name),
                    arguments: Some(arguments),
                    state: state.unwrap_or(CardState::NotRun),
                })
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
                arguments: None,
                state: CardState::Writing,
            }));
        }
        cards
    }

    fn state_now(
        &self,
        active: &ActiveReply,
        reply: MessageId,
        call: &str,
    ) -> Option<CardState<'static>> {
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
        } else {
            CardState::Waiting
        })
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
        let tools = self.tools.tools(session);
        let Some(active) = self.replies.get_mut(&session) else {
            return vec![];
        };
        let State::Calling(calling) = &active.state else {
            return vec![];
        };
        if calling.reply != reply || (0..TOO_EARLY).contains(&(now - calling.since)) {
            return vec![];
        }
        let name = active.calls.asking().map(|call| call.name.clone());
        let Some(progress) = active.calls.decide(call, decision, &tools) else {
            return vec![];
        };
        if let Some(name) = name
            && decision == Decision::AlwaysAllow
        {
            self.tools.set_approval(&name, Approval::AlwaysAllow);
        }
        let mut effects = self.progressed(session, progress, vec![]);
        // The button took the focus.
        effects.push(self.focus());
        effects
    }

    pub(super) fn tool_done(
        &mut self,
        session: SessionId,
        reply: MessageId,
        call: &str,
        result: ToolResult,
    ) -> Vec<Effect> {
        let tools = self.tools.tools(session);
        let ToolResult {
            content,
            files,
            is_error,
        } = result;
        let progress = match self.replies.get_mut(&session) {
            Some(ActiveReply {
                state: State::Calling(calling),
                calls,
                ..
            }) if calling.reply == reply => calls.ran(call, content, is_error, &tools),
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
        let ended = calling.work.take().map(Effect::EndStream);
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

fn ended<'a>(results: &'a ChatMessage, call: &str) -> Option<CardState<'a>> {
    results.parts.iter().find_map(|part| match part {
        MessagePart::ToolResult {
            tool_use_id,
            content,
            outcome,
            ..
        } if tool_use_id == call => Some(CardState::Ended(*outcome, content)),
        _ => None,
    })
}

/// Runs the tool. Aborting the task cancels the call.
pub fn run_tool(run: ToolRun, tools: Arc<dyn ToolRegistry>, store: Store) -> Task<Message> {
    let ToolRun {
        session,
        reply,
        call,
    } = run;
    let ToolCall { id, name, input } = call;
    let result = async move {
        match tools.call(session, &name, input).await {
            Ok(output) => stored(output.content, output.is_error, &store).await,
            Err(error) => ToolResult {
                content: vec![text(error.to_string())],
                files: vec![],
                is_error: true,
            },
        }
    };
    Task::perform(result, move |result| {
        Message::ChatEvent(Event::ToolDone(session, reply, id, Box::new(result)))
    })
}

fn text(text: String) -> ResultContent {
    ResultContent::Text { text }
}

/// Stores the images like attached ones.
async fn stored(parts: Vec<ToolContent>, is_error: bool, store: &Store) -> ToolResult {
    let (mut content, mut files) = (Vec::new(), Vec::new());
    for part in parts {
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
            Ok(pending) if pending.attachment.kind == AttachmentKind::Image => {
                let id = pending.attachment.id;
                files.push(pending.attachment);
                ResultContent::Attachment { id }
            }
            Ok(pending) => {
                // Left over files are removed at a later start.
                let _ = store.discard_attachments(vec![pending.attachment.id]).await;
                text("(The tool returned an image that is none.)".into())
            }
            Err(error) => text(format!("(The tool returned an image. {error})")),
        });
    }
    ToolResult {
        content,
        files,
        is_error,
    }
}
