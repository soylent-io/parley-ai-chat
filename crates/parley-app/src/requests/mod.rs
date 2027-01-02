//! What MCP servers ask for while they work: the reply of a model, a form or a visit to
//! a web page. Nothing is sent, opened or requested before the user agrees.
//!
//! [`Requests::update`] returns [`Effect`]s; [`Requests::perform`] runs them.

mod address;
pub mod sampling;

use std::sync::Arc;

use iced::Task;
use iced::widget::image::Handle;
use iced::widget::text_editor;
use parley_core::Redacted;
use parley_core::attachment::decode_scaled;
use parley_core::clock::{Clock, UnixMillis};
use parley_core::domain::{Role, SessionId, ToolInput};
use parley_core::endpoint::{Endpoint, EndpointId};
use parley_core::llm::{self, ChatRequest, EndpointContext, ModelInfo};
use parley_core::mcp::{SamplingPolicy, ServerId};
use parley_core::settings::Settings;
use parley_mcp::form::{FieldErrors, FieldValue, FormSpec, validate};
use parley_mcp::sampling::{Completion, collect};
use parley_mcp::{CANCELLED_BY_SERVER, Event, InputAnswer, InputId, InputKind, InputRequest};
use serde_json::{Map, Value};

pub use address::Address;
use sampling::{Field, Sampling, Step, Text};

use crate::chat::{Chat, THUMBNAIL_SIZE, image_handle, is_too_early};
use crate::models::Models;
use crate::services::Services;

pub const UNSUPPORTED_FORM: &str = "This server asked for a form Parley cannot show";

#[derive(Debug, Clone)]
pub enum Message {
    /// Of a server.
    Asked(Box<InputRequest>),
    /// Nobody waits for the answer any more.
    Closed {
        id: InputId,
        by_server: bool,
    },
    Act(InputId, Action),

    // Results of effects
    /// The error is for the user.
    Replied(InputId, Redacted<Result<(Completion, llm::Usage), String>>),
    ImageDecoded(InputId, usize, usize, Option<Handle>),
    /// Whether the browser was told.
    Opened(InputId, bool),
}

impl Message {
    /// What the server tells, unless it is not about its requests.
    pub fn of(event: Event) -> Result<Self, Event> {
        match event {
            Event::Input(request) => Ok(Self::Asked(request)),
            Event::InputClosed { id, by_server } => Ok(Self::Closed { id, by_server }),
            event => Err(event),
        }
    }

    pub fn is_escape(&self) -> bool {
        matches!(self, Self::Act(_, Action::Escape))
    }

    /// The user pressed a button or Escape.
    pub fn is_press(&self) -> bool {
        matches!(self, Self::Act(_, action) if !action.is_edit())
    }
}

/// What the user does with a request.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    // Sampling
    Edit(Field, Redacted<text_editor::Action>),
    Role(usize, Role),
    MaxTokens(String),
    Endpoint(Option<EndpointId>),
    Model(String),
    Approve,
    /// Also later requests of the server, and without a look at the replies.
    AlwaysAllow,
    Deny,
    Send,
    Discard,
    // Forms, by the index of the field
    Enter(usize, Redacted<FieldValue>),
    /// An option of a field with several.
    Toggle(usize, usize),
    Accept,
    // Web pages
    Open,
    Continue,
    // Any
    Decline,
    /// Ends also the request to a model.
    Cancel,
    /// The key; cancels or dismisses.
    Escape,
    /// A notice.
    Dismiss,
}

impl Action {
    fn is_edit(&self) -> bool {
        matches!(
            self,
            Self::Edit(..)
                | Self::Role(..)
                | Self::MaxTokens(_)
                | Self::Endpoint(_)
                | Self::Model(_)
                | Self::Enter(..)
                | Self::Toggle(..)
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Answer(InputId, InputAnswer),
    /// Ask the model. Sends [`Message::Replied`] unless it is ended before.
    Run(InputId, Box<Run>),
    DecodeImage(InputId, usize, usize, Redacted<Arc<Vec<u8>>>),
    OpenUrl(InputId, String),
    /// From now on without asking.
    AllowSampling(ServerId),
    /// For the card of the chat's running call.
    Note(SessionId, ToolInput),
    /// The models of this endpoint are shown.
    ShowModels(EndpointId),
    /// The user may be elsewhere.
    Attention,
}

#[derive(Clone, PartialEq)]
pub struct Run {
    pub endpoint: Endpoint,
    pub request: ChatRequest,
}

/// Not for the log.
impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run")
            .field("endpoint", &self.endpoint.id)
            .field("model", &self.request.model)
            .finish_non_exhaustive()
    }
}

/// An open request, or what became of one.
pub struct Item {
    pub id: InputId,
    pub server: ServerId,
    pub server_name: String,
    /// It is shown on the running call of this chat.
    pub session: Option<SessionId>,
    pub state: State,
    /// When its buttons changed.
    since: UnixMillis,
}

pub enum State {
    Sampling(Box<Sampling>),
    Form(Form),
    Url(Visit),
    /// Nothing to answer.
    Notice(String),
}

pub struct Form {
    pub message: String,
    pub spec: FormSpec,
    pub values: Vec<FieldValue>,
    /// What the server gets of them.
    checked: Result<Map<String, Value>, FieldErrors>,
    /// Errors of empty fields are shown only once they are changed.
    touched: Vec<bool>,
}

impl Form {
    fn new(message: String, spec: FormSpec) -> Self {
        let values = spec.values();
        Self {
            message,
            touched: vec![false; values.len()],
            checked: validate(&spec, &values),
            values,
            spec,
        }
    }

    fn set(&mut self, index: usize, value: FieldValue) {
        if let Some(old) = self.values.get_mut(index) {
            *old = value;
            self.touched[index] = true;
            self.checked = validate(&self.spec, &self.values);
        }
    }

    pub fn is_valid(&self) -> bool {
        self.checked.is_ok()
    }

    /// What is wrong with what the user entered, or with the default of the server.
    pub fn error(&self, index: usize) -> Option<&str> {
        let is_empty = match self.values.get(index)? {
            FieldValue::Text(text) => text.is_empty(),
            FieldValue::Switch(_) => false,
            FieldValue::One(chosen) => chosen.is_none(),
            FieldValue::Many(chosen) => chosen.is_empty(),
        };
        let is_shown = self.touched[index] || !is_empty;
        let errors = self.checked.as_ref().err().filter(|_| is_shown)?;
        errors.get(&index).map(String::as_str)
    }
}

/// To a web page.
pub struct Visit {
    pub message: String,
    pub address: Address,
    /// See [`parley_mcp::UrlRequest`].
    is_awaited: bool,
    pub step: VisitStep,
    /// The browser could not be opened.
    pub has_failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisitStep {
    Asking,
    Opening,
    /// The user tells when they are done there.
    Opened,
}

impl Item {
    /// The user has to do something, or the model replies.
    fn is_open(&self) -> bool {
        !matches!(self.state, State::Notice(_))
    }

    /// Differs if its buttons may be elsewhere.
    fn layout(&self) -> (InputId, u8, Vec<bool>) {
        let (step, lines) = match &self.state {
            State::Sampling(sampling) => {
                let step = match sampling.step {
                    Step::Review => 0,
                    Step::Running { .. } => 1,
                    Step::Replied { .. } => 2,
                };
                let lines = [sampling.error.is_some(), sampling.has_hidden_characters()];
                (step, lines.to_vec())
            }
            State::Form(form) => {
                let fields = 0..form.values.len();
                (3, fields.map(|index| form.error(index).is_some()).collect())
            }
            State::Url(visit) => (4 + visit.step as u8, vec![visit.has_failed]),
            State::Notice(_) => (7, vec![]),
        };
        (self.id, step, lines)
    }

    /// Nobody has to see it.
    fn is_silent(&self) -> bool {
        matches!(
            &self.state,
            State::Sampling(sampling)
                if matches!(sampling.step, Step::Running { is_allowed: true, .. })
        )
    }
}

/// See [`Item::layout`].
pub type Layout = Vec<(InputId, u8, Vec<bool>)>;

/// What the decisions depend on.
pub struct Context<'a> {
    pub settings: &'a Settings,
    pub models: &'a Models,
    pub chat: &'a Chat,
}

pub struct Requests {
    clock: Arc<dyn Clock>,
    items: Vec<Item>,
    /// When something last moved or covered the sheet.
    moved: UnixMillis,
    /// The app quits: nothing starts any more.
    is_over: bool,
}

impl Requests {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            items: vec![],
            moved: 0,
            is_over: false,
        }
    }

    /// Those on the card of this chat's running call.
    pub fn of_chat(&self, session: SessionId) -> impl Iterator<Item = &Item> {
        let items = self.items.iter();
        items.filter(move |item| item.session == Some(session))
    }

    /// Of those on the card of this chat's running call.
    pub fn layout(&self, session: Option<SessionId>) -> Layout {
        let items = session
            .into_iter()
            .flat_map(|session| self.of_chat(session));
        items.map(Item::layout).collect()
    }

    /// Those that belong to no chat.
    pub fn in_sheet(&self) -> impl Iterator<Item = &Item> {
        let items = self.items.iter();
        items.filter(|item| item.session.is_none() && !item.is_silent())
    }

    /// A server waits for an answer.
    pub fn is_open(&self) -> bool {
        self.items.iter().any(Item::is_open)
    }

    /// This one does.
    pub fn is_asked_by(&self, server: &ServerId) -> bool {
        let mut items = self.items.iter();
        items.any(|item| item.server == *server && item.is_open())
    }

    /// The sheet is elsewhere or no longer covered.
    pub fn sheet_moved(&mut self) {
        self.moved = self.clock.now();
    }

    /// What Escape does: with the first request of the chat, or of the sheet. A reply that
    /// was paid for does not go away so easily.
    pub fn escape(&self, session: Option<SessionId>) -> Option<Message> {
        let mut items = self.items.iter();
        let item = items.find(|item| item.session == session && !item.is_silent())?;
        let is_sampling = matches!(item.state, State::Sampling(_));
        (!is_sampling).then_some(Message::Act(item.id, Action::Escape))
    }

    /// Quit: ends what runs.
    pub fn stop(&mut self) {
        self.items.clear();
        self.is_over = true;
    }

    pub fn update(&mut self, message: Message, context: &Context<'_>) -> Vec<Effect> {
        let sheet = |requests: &Self| requests.in_sheet().map(Item::layout).collect::<Layout>();
        let before = sheet(self);
        let effects = self.handle(message, context);
        if sheet(self) != before {
            self.sheet_moved();
        }
        effects
    }

    fn handle(&mut self, message: Message, context: &Context<'_>) -> Vec<Effect> {
        match message {
            Message::Asked(request) => self.asked(*request, context),
            Message::Closed { id, by_server } => self.closed(id, by_server),
            Message::Act(id, action) => self.act(id, action, context),
            Message::Replied(id, result) => self.replied(id, result.into_inner()),
            Message::ImageDecoded(id, message, part, image) => {
                if let Some(sampling) = self.sampling(id)
                    && let Some(image) = image
                {
                    sampling.show_image(message, part, image);
                }
                vec![]
            }
            Message::Opened(id, is_told) => self.opened(id, is_told),
        }
    }

    fn item(&mut self, id: InputId) -> Option<&mut Item> {
        self.items.iter_mut().find(|item| item.id == id)
    }

    fn sampling(&mut self, id: InputId) -> Option<&mut Sampling> {
        match &mut self.item(id)?.state {
            State::Sampling(sampling) => Some(sampling),
            _ => None,
        }
    }

    fn remove(&mut self, id: InputId) -> Option<Item> {
        let index = self.items.iter().position(|item| item.id == id)?;
        Some(self.items.remove(index))
    }

    fn finish(&mut self, id: InputId, answer: InputAnswer) -> Vec<Effect> {
        self.remove(id);
        vec![Effect::Answer(id, answer)]
    }

    fn asked(&mut self, request: InputRequest, context: &Context<'_>) -> Vec<Effect> {
        let InputRequest {
            id,
            server,
            session,
            kind,
        } = request;
        let asking = context.settings.mcp_server(&server);
        let Some(asking) = asking.filter(|_| !self.is_over) else {
            return vec![Effect::Answer(id, InputAnswer::Cancelled)];
        };
        let mut is_allowed = false;
        let state = match kind {
            InputKind::Sampling(request) => {
                let choice = sampling::propose(&request, asking, session, context);
                is_allowed = asking.sampling == SamplingPolicy::AlwaysAllow;
                State::Sampling(Box::new(Sampling::new(request, asking, choice)))
            }
            InputKind::Form { message, form } => State::Form(Form::new(message, form)),
            InputKind::Url(request) => State::Url(Visit {
                address: Address::from(&request.url),
                message: request.message,
                is_awaited: request.is_awaited,
                step: VisitStep::Asking,
                has_failed: false,
            }),
            InputKind::UnsupportedForm => {
                // Before the answer: the call may end with it.
                let told = match session {
                    Some(session) => vec![Effect::Note(session, ToolInput::UnsupportedForm)],
                    None => self.tell(id, server, asking.name.clone(), UNSUPPORTED_FORM),
                };
                let answer = Effect::Answer(id, InputAnswer::Declined);
                return told.into_iter().chain([answer]).collect();
            }
        };
        let now = self.clock.now();
        self.items.push(Item {
            id,
            server,
            server_name: asking.name.clone(),
            session,
            state,
            since: now,
        });
        if is_allowed {
            return self.run(id, true, context);
        }
        self.show(id)
    }

    /// A notice in the sheet. The same again tells nothing new and must not move it.
    fn tell(
        &mut self,
        id: InputId,
        server: ServerId,
        server_name: String,
        text: &str,
    ) -> Vec<Effect> {
        let is_told = self.items.iter().any(|item| {
            item.server == server && matches!(&item.state, State::Notice(old) if old == text)
        });
        if is_told {
            return vec![];
        }
        self.items.push(Item {
            id,
            server,
            server_name,
            session: None,
            state: State::Notice(text.to_owned()),
            since: self.clock.now(),
        });
        vec![Effect::Attention]
    }

    /// The user has to look at it.
    fn show(&mut self, id: InputId) -> Vec<Effect> {
        let mut effects = vec![Effect::Attention];
        if let Some(sampling) = self.sampling(id) {
            let images = sampling.images().into_iter();
            effects.extend(images.map(|(message, part, bytes)| {
                Effect::DecodeImage(id, message, part, Redacted::new(bytes))
            }));
            effects.extend(sampling.endpoint.clone().map(Effect::ShowModels));
        }
        effects
    }

    fn closed(&mut self, id: InputId, by_server: bool) -> Vec<Effect> {
        // A notice stays until the user has read it.
        if self.item(id).is_some_and(|item| !item.is_open()) {
            return vec![];
        }
        let Some(item) = self.remove(id) else {
            return vec![];
        };
        if !by_server || item.is_silent() {
            return vec![];
        }
        if let Some(session) = item.session {
            return vec![Effect::Note(session, ToolInput::CancelledByServer)];
        }
        self.tell(id, item.server, item.server_name, CANCELLED_BY_SERVER);
        vec![]
    }

    fn act(&mut self, id: InputId, action: Action, context: &Context<'_>) -> Vec<Effect> {
        let now = self.clock.now();
        let Some(item) = self.items.iter().find(|item| item.id == id) else {
            return vec![];
        };
        if !action.is_edit() {
            // It was meant for what was there before.
            let moved = match item.session {
                // A key is not pressed at a place.
                Some(_) if action == Action::Escape => 0,
                Some(_) => context.chat.moved_at(),
                None => self.moved,
            };
            if is_too_early(now, item.since.max(moved)) {
                return vec![];
            }
        }
        let action = match (action, &item.state) {
            (Action::Escape, State::Notice(_)) => Action::Dismiss,
            (Action::Escape, _) => Action::Cancel,
            (action, _) => action,
        };
        match &item.state {
            State::Sampling(_) => self.act_on_sampling(id, action, context),
            State::Form(_) => self.act_on_form(id, action),
            State::Url(_) => self.act_on_visit(id, &action),
            State::Notice(_) => {
                if action == Action::Dismiss {
                    self.remove(id);
                }
                vec![]
            }
        }
    }

    fn act_on_sampling(
        &mut self,
        id: InputId,
        action: Action,
        context: &Context<'_>,
    ) -> Vec<Effect> {
        let Some(sampling) = self.sampling(id) else {
            return vec![];
        };
        let refused = |reason: &str| InputAnswer::Refused(reason.into());
        match (action, &mut sampling.step) {
            (Action::Edit(Field::Reply, action), Step::Replied { text, .. }) => {
                text.perform(action.into_inner());
            }
            (Action::Edit(field, action), Step::Review) => {
                if let Some(text) = sampling.field_mut(field) {
                    text.perform(action.into_inner());
                }
            }
            (Action::Role(index, role), Step::Review) => {
                if let Some(message) = sampling.messages.get_mut(index) {
                    message.role = role;
                }
            }
            (Action::MaxTokens(tokens), Step::Review) => sampling.max_tokens = tokens,
            (Action::Endpoint(endpoint), Step::Review) => {
                let chosen = endpoint.as_ref();
                let chosen = chosen.and_then(|id| context.settings.endpoint(id));
                let model = chosen.and_then(|chosen| chosen.default_model.clone());
                sampling.model = model.unwrap_or_default();
                sampling.endpoint.clone_from(&endpoint);
                sampling.error = None;
                return Vec::from_iter(endpoint.map(Effect::ShowModels));
            }
            (Action::Model(model), Step::Review) => {
                sampling.model = model;
                sampling.error = None;
            }
            (Action::Approve, Step::Review) => return self.run(id, false, context),
            (Action::AlwaysAllow, Step::Review) => {
                let mut effects = self.run(id, true, context);
                // Not if it cannot run.
                if effects.iter().any(|e| matches!(e, Effect::Run(..))) {
                    let server = self.item(id).map(|item| item.server.clone());
                    effects.extend(server.map(Effect::AllowSampling));
                }
                return effects;
            }
            (Action::Deny, Step::Review) => {
                return self.finish(id, refused("User rejected sampling request"));
            }
            (Action::Cancel, Step::Running { .. }) => {
                return self.finish(id, InputAnswer::Cancelled);
            }
            (
                Action::Send,
                Step::Replied {
                    text,
                    model,
                    stop_reason,
                },
            ) => {
                let completion = Completion {
                    text: text.text(),
                    model: model.clone(),
                    stop_reason: stop_reason.clone(),
                };
                return self.finish(id, InputAnswer::Completion(completion));
            }
            (Action::Discard, Step::Replied { .. }) => {
                return self.finish(id, refused("User rejected sampling result"));
            }
            _ => {}
        }
        vec![]
    }

    /// Asks the model.
    fn run(&mut self, id: InputId, is_allowed: bool, context: &Context<'_>) -> Vec<Effect> {
        let now = self.clock.now();
        let Some(Item {
            since,
            state: State::Sampling(sampling),
            ..
        }) = self.item(id)
        else {
            return vec![];
        };
        let endpoint = sampling.endpoint.as_ref();
        let endpoint = endpoint.and_then(|id| context.settings.endpoint(id));
        let model = sampling.model.trim();
        let request = match (endpoint, sampling.request()) {
            (Some(endpoint), Some(request)) if !model.is_empty() => {
                let capabilities = context.models.capabilities(endpoint, model);
                let request = request.to_chat(model, &capabilities);
                request.map(|request| (endpoint.clone(), request))
            }
            (_, None) => Err(format!(
                "Enter 1 to {} for the tokens",
                sampling.token_limit
            )),
            _ => Err("Choose a model".into()),
        };
        match request {
            Ok((endpoint, request)) => {
                *since = now;
                sampling.error = None;
                sampling.step = Step::Running {
                    is_allowed,
                    work: None,
                };
                vec![Effect::Run(id, Box::new(Run { endpoint, request }))]
            }
            Err(error) => {
                sampling.error = Some(error);
                // The user has to change something, also if they are not asked otherwise.
                self.show(id)
            }
        }
    }

    fn replied(
        &mut self,
        id: InputId,
        result: Result<(Completion, llm::Usage), String>,
    ) -> Vec<Effect> {
        let now = self.clock.now();
        let Some(item) = self.item(id) else {
            return vec![];
        };
        let State::Sampling(sampling) = &mut item.state else {
            return vec![];
        };
        let Step::Running { is_allowed, .. } = sampling.step else {
            return vec![];
        };
        item.since = now;
        let (completion, usage) = match result {
            Ok(reply) => reply,
            Err(error) => {
                // The user may try again or choose another model.
                sampling.step = Step::Review;
                sampling.error = Some(error);
                return self.show(id);
            }
        };
        tracing::info!(
            target: "mcp",
            server = %item.server,
            model = completion.model,
            input_tokens = usage.input_tokens,
            output_tokens = usage.output_tokens,
            "a model replied to a server"
        );
        // It was paid for, whether the server gets it or not.
        let note = item.session.map(|session| {
            let model = completion.model.clone();
            let usage = usage.into();
            Effect::Note(session, ToolInput::Sampling { model, usage })
        });
        let mut effects = Vec::from_iter(note);
        if is_allowed {
            effects.extend(self.finish(id, InputAnswer::Completion(completion)));
        } else {
            sampling.step = Step::Replied {
                text: Text::new(completion.text),
                model: completion.model,
                stop_reason: completion.stop_reason,
            };
            effects.push(Effect::Attention);
        }
        effects
    }

    fn act_on_form(&mut self, id: InputId, action: Action) -> Vec<Effect> {
        let Some(State::Form(form)) = self.item(id).map(|item| &mut item.state) else {
            return vec![];
        };
        let answer = match action {
            Action::Enter(index, value) => {
                form.set(index, value.into_inner());
                return vec![];
            }
            Action::Toggle(index, option) => {
                if let Some(FieldValue::Many(chosen)) = form.values.get(index) {
                    let mut chosen = chosen.clone();
                    if !chosen.remove(&option) {
                        chosen.insert(option);
                    }
                    form.set(index, FieldValue::Many(chosen));
                }
                return vec![];
            }
            Action::Accept => match &form.checked {
                Ok(content) => InputAnswer::Accepted(Some(content.clone())),
                Err(_) => return vec![],
            },
            Action::Decline => InputAnswer::Declined,
            Action::Cancel => InputAnswer::Cancelled,
            _ => return vec![],
        };
        self.finish(id, answer)
    }

    fn act_on_visit(&mut self, id: InputId, action: &Action) -> Vec<Effect> {
        let Some(State::Url(visit)) = self.item(id).map(|item| &mut item.state) else {
            return vec![];
        };
        let answer = match (action, visit.step) {
            (Action::Open, VisitStep::Asking) => {
                visit.step = VisitStep::Opening;
                visit.has_failed = false;
                return vec![Effect::OpenUrl(id, visit.address.url.clone())];
            }
            (Action::Continue, VisitStep::Opened) => InputAnswer::Accepted(None),
            (Action::Decline, VisitStep::Asking) => InputAnswer::Declined,
            (Action::Cancel, _) => InputAnswer::Cancelled,
            _ => return vec![],
        };
        self.finish(id, answer)
    }

    fn opened(&mut self, id: InputId, is_told: bool) -> Vec<Effect> {
        let now = self.clock.now();
        let Some(Item {
            since,
            state: State::Url(visit),
            ..
        }) = self.item(id)
        else {
            return vec![];
        };
        if visit.step != VisitStep::Opening {
            return vec![];
        }
        *since = now;
        visit.has_failed = !is_told;
        visit.step = match (is_told, visit.is_awaited) {
            (false, _) => VisitStep::Asking,
            (true, true) => VisitStep::Opened,
            // The server finds out on its own.
            (true, false) => return self.finish(id, InputAnswer::Accepted(None)),
        };
        vec![]
    }

    /// Only the effects that are not the app's. `listed`: see [`Models::known`].
    pub fn perform(
        &mut self,
        effect: Effect,
        services: &Services,
        listed: Option<Vec<ModelInfo>>,
    ) -> Task<Message> {
        match effect {
            Effect::Answer(id, answer) => {
                services.mcp.answer_input(id, answer);
                Task::none()
            }
            Effect::Run(id, run) => {
                let reply = ask_model(*run, services.clone(), listed);
                let task = Task::perform(reply, move |result| {
                    Message::Replied(id, Redacted::new(result))
                });
                let (task, handle) = task.abortable();
                if let Some(sampling) = self.sampling(id)
                    && let Step::Running { work, .. } = &mut sampling.step
                {
                    *work = Some(handle.abort_on_drop());
                    return task;
                }
                Task::none()
            }
            Effect::DecodeImage(id, message, part, bytes) => {
                let decoded = decode_scaled(bytes.into_inner(), THUMBNAIL_SIZE);
                Task::perform(decoded, move |image| {
                    Message::ImageDecoded(id, message, part, image.map(image_handle))
                })
            }
            Effect::OpenUrl(id, url) => {
                let services = services.clone();
                let opened = async move { services.open_url(&url).await };
                Task::perform(opened, move |is_told| Message::Opened(id, is_told))
            }
            Effect::AllowSampling(_)
            | Effect::Note(..)
            | Effect::ShowModels(_)
            | Effect::Attention => Task::none(),
        }
    }
}

async fn ask_model(
    run: Run,
    services: Services,
    listed: Option<Vec<ModelInfo>>,
) -> Result<(Completion, llm::Usage), String> {
    let Run { endpoint, request } = run;
    let protocol = services.protocol(&endpoint, listed).await;
    let protocol = protocol.map_err(|error| error.to_string())?;
    let model = request.model.clone();
    let reply = collect(&model, protocol.stream(request)).await;
    reply.map_err(|error| {
        let context = EndpointContext {
            endpoint: &endpoint,
            model: &model,
        };
        error.user_message(&context)
    })
}
