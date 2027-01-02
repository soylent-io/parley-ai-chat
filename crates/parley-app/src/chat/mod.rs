//! State of the chat pane and of the replies being streamed.
//!
//! [`Chat::act`] and [`Chat::on_event`] are pure and return [`Effect`]s; the app
//! performs them ([`perform`], [`stream_reply`]). Replies are independent of the
//! open session: they continue while another one or none is shown.

mod attachments;
mod editor;
mod highlight;
mod math;
mod message_view;
mod scroll;
mod sheet;
mod tools;

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, BoxStream};
use futures::{StreamExt, TryFutureExt};
use iced::widget::image::Handle;
use iced::widget::operation::Animation;
use iced::widget::operation::scrollable::{AbsoluteOffset, scroll_by, scroll_to, snap_to_end};
use iced::widget::text_editor;
use iced::{Task, window};
use jiff::ZonedDateTime;
use parley_core::attachment;
use parley_core::chat::{self, Batch, Decision, Target, ToolLoop};
use parley_core::clock::{Clock, UnixMillis};
use parley_core::domain::{
    Attachment, AttachmentId, AttachmentKind, Message as ChatMessage, MessageId, MessageStatus,
    ResourceRef, Role, Session, SessionId, SessionSettings,
};
use parley_core::endpoint::Endpoint;
use parley_core::llm::{ChatEvent, EndpointContext, ModelInfo, Params};
use parley_core::markdown::is_allowed_link;
use parley_core::mcp::{ServerId, ToolOverrides};
use parley_core::settings::Settings;
use parley_core::store::{
    BegunTurn, MessageEdit, MessageUpdate, NewMessage, NewTurn, Store, StoreError,
};
use parley_core::tools::{SignInWanted, ToolRegistry, ToolSpec};
use parley_mcp::Mcp;

use crate::app::Message;
use crate::background::WorkId;
use crate::models::{Models, Pick};
use crate::reveal::{Place, reveal};
use crate::services::Services;

pub use attachments::{
    Check, Chip, ImageSize, Pasted, Preview, SentFile, Shown, Source, THUMBNAIL_SIZE, Thumbnail,
    image_handle, opened,
};
use attachments::{
    Composing, Unsent, all_stored, discard, discard_files, load_image, load_text, read_shown,
    stored,
};
pub use editor::Editor;
pub use highlight::{CodeTheme, HighlightCache};
use math::FormulaKey;
pub use math::{Answer, Formula, Formulas, MakeRenderer, MathWorker, Picture};
pub use message_view::MessageView;
pub use scroll::{Position, Scroll};
pub use sheet::{
    Context, Fetched, Field, Form, Menu, MenuView, PROMPT_ID, PROMPTS_ID, PromptForm, Request,
    Review, Reviewed, Row, SHEET_ID, Sheet, SheetAction, source_text, with_server,
};
use tools::Calling;
pub use tools::{
    Card, CardPart, CardState, TOO_EARLY, ToolResult, ToolRun, is_too_early, prepare_tools,
    run_tool,
};

/// How often a reply is saved while it streams.
const SAVE_INTERVAL: Duration = Duration::from_secs(3);
/// How long the message found by a search is highlighted.
const HIGHLIGHT_TIME: Duration = Duration::from_secs(2);
/// The space above it.
const MATCH_MARGIN: f32 = 12.0;

pub const CHAT_MENU_ID: &str = "chat-menu";
pub const REPLY_MENU_ID: &str = "reply-menu";
pub const MESSAGES_ID: &str = "chat-messages";
pub const COMPOSER_ID: &str = "composer";
pub const EDITOR_ID: &str = "message-editor";
/// The highlighted message.
pub const MATCH_ID: &str = "matching-message";

/// What the user does.
#[derive(Debug, Clone)]
pub enum Action {
    Edit(text_editor::Action),
    Send,
    Stop,
    /// With Escape in the field. See [`Chat::takes_escape`].
    StopByKey,
    /// As above.
    CancelEditByKey,
    /// Replace the reply at the end, failed or not.
    Retry,
    /// Go on after the tool calls at the end.
    Continue,
    /// For the call with this id in this reply.
    DecideCall(MessageId, String, Decision),
    /// For the held call with this id in this reply: sign in to its server, or go on
    /// without it.
    AnswerSignIn(MessageId, String, bool),
    /// Show or hide a part of the card of this call.
    ToggleCard(MessageId, String, CardPart),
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
    /// On a card: a server must not move it below the pointer. See
    /// [`Chat::has_new_cards`].
    OpenLinkOfCard(String),
    JumpToLatest,
    /// Choose files to attach.
    PickFiles,
    /// Insert what was copied: files, an image or text.
    Paste,
    RemoveChip(u64),
    /// Files are dragged over the window, or no longer.
    DragOver(bool),
    Drop(PathBuf),
    /// Show the image larger, or the text.
    OpenPreview(AttachmentId),
    /// Show this text with this name.
    ShowText(String, String),
    /// Read a resource and show it.
    OpenResource(Box<ResourceRef>),
    ClosePreview,
    /// A resource of a tool's result.
    Attach(Source),
    Sheet(SheetAction),

    // In the header
    Pick(Pick),
    /// Show this or hide it.
    TogglePanel(Panel),

    // In the Tools panel
    /// Whether the chat uses this server, or this tool (by the server's name) while it
    /// uses the server.
    Use(ServerId, Option<String>, bool),
    /// Show or hide the tools of this server.
    ExpandServer(ServerId),
}

/// Above the messages, whatever chat is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Params,
    Tools,
}

/// What is stored of a session.
pub type Contents = (Session, Vec<ChatMessage>, Vec<Attachment>);

/// Answers to effects, and changes of the message list's viewport.
#[derive(Debug, Clone)]
pub enum Event {
    /// For the opening with this number.
    Loaded(u64, Result<Contents, String>),
    /// The messages of a turn are stored: the user's, unless it is a retry, and
    /// the empty reply.
    Started(SessionId, Box<BegunTurn>),
    NotStarted(SessionId, String),
    /// As many tools are known for this reply as will be.
    ToolsReady(SessionId, MessageId),
    Reply(SessionId, MessageId, Batch),
    /// The request could not be made; the text is for the user.
    ReplyFailed(SessionId, MessageId, String),
    /// The call with this id in this reply ended.
    ToolDone(SessionId, MessageId, String, Box<ToolResult>),
    /// The call with this id in this reply did not run.
    SignInNeeded(SessionId, MessageId, String, SignInWanted),
    /// [`SAVE_INTERVAL`] is over.
    SaveDue(SessionId, MessageId),
    /// The user chose these files.
    Picked(SessionId, Vec<PathBuf>),
    Pasted(SessionId, Pasted),
    /// For the chip with this number; the errors are for the user.
    Attached(SessionId, u64, Vec<Result<Attachment, String>>),
    /// `None` if it cannot be read.
    ImageLoaded(SessionId, AttachmentId, ImageSize, Option<Handle>),
    /// For the preview with this number.
    PreviewLoaded(SessionId, u64, Shown),
    /// For the request with this number.
    Fetched(SessionId, u64, Fetched),
    /// The model does not get everything; the text is for the user.
    LeftOut(SessionId, String),
    /// [`HIGHLIGHT_TIME`] is over for the highlight with this number.
    HighlightOver(u64),
    /// Something about this session failed; the text is for the user.
    Failed(SessionId, String),
    Scrolled(Position),
    /// Text is selected beyond the edge of the message list, which scrolls by this.
    SelectedBeyond(f32),
    /// These formulas are typeset, or cannot be.
    FormulasRendered(Vec<Answer>),
    /// This formula of the message is or will soon be in view.
    FormulaShown(MessageId, usize),
    /// The message list has this height.
    ListResized(f32),
    /// All messages together have this height.
    ContentResized(f32),
}

impl Event {
    /// Whether it may uncover or move the cards although the user did nothing just
    /// now. Others set the time themselves ([`Chat::cards_moved`]) or come while no
    /// card asks. The sizes follow every change, whose message counts.
    pub fn may_move_cards(&self) -> bool {
        matches!(
            self,
            Self::Picked(..)
                | Self::Pasted(..)
                | Self::Attached(..)
                | Self::Failed(..)
                | Self::ImageLoaded(_, _, ImageSize::Thumbnail, None)
                // The menu is over the cards.
                | Self::Fetched(
                    _,
                    _,
                    Fetched::Prompts(..) | Fetched::Prompt(_) | Fetched::Appended(..)
                )
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Load(u64, SessionId),
    /// The check comes first.
    Start(SessionId, Box<NewTurn>, Option<Box<Check>>),
    /// Runs until it is aborted or done, then sends [`Event::ToolsReady`].
    PrepareTools(SessionId, MessageId, Box<ToolOverrides>),
    /// Runs until it is aborted or its last batch ([`stream_reply`]).
    Stream(Box<Step>),
    /// Runs until it is aborted or done ([`run_tool`]).
    RunTool(Box<ToolRun>),
    SignIn(ServerId),
    /// If a chat started it.
    CancelSignIn(ServerId),
    /// Forget the stream or the call; cancels it if it still runs.
    EndStream(WorkId),
    SaveLater(SessionId, MessageId),
    Save(Box<ChatMessage>),
    /// The message may be new.
    SaveToolResults(Box<ChatMessage>),
    SaveSettings(SessionId, Box<SessionSettings>),
    /// Sends [`Message::SessionChanged`].
    Changed(SessionId),
    Copy(String),
    OpenLink(SessionId, String),
    PickFiles(SessionId),
    Paste(SessionId),
    /// For the chip with this number.
    Attach(SessionId, u64, Source),
    /// Delete attachments that will not be sent.
    Discard(Vec<AttachmentId>),
    LoadImage(SessionId, Attachment, ImageSize),
    LoadText(SessionId, u64, Attachment),
    /// For the preview with this number.
    ReadResource(SessionId, u64, Box<ResourceRef>),
    /// With its number.
    Request(SessionId, u64, Request),
    /// Typeset these first ([`Event::FormulasRendered`]).
    RenderFormulas(Vec<FormulaKey>),
    /// Forget those still waiting.
    StopFormulas,
    ScrollToEnd,
    ScrollTo(f32),
    ScrollBy(f32),
    /// Scroll to the highlighted message.
    ScrollToMatch,
    /// Sends [`Event::HighlightOver`].
    EndHighlightLater(u64),
    FocusComposer,
    FocusEditor,
    /// Its first field; without one only the composer loses the focus.
    FocusSheet,
    /// Scroll to the highlighted prompt.
    RevealPrompt,
    /// Ask whether to delete this many messages after the edited one.
    AskResend {
        edited: MessageId,
        deleted: usize,
    },
}

impl Effect {
    pub fn takes_focus(&self) -> bool {
        matches!(
            self,
            Self::FocusComposer | Self::FocusEditor | Self::FocusSheet
        )
    }
}

/// What the user sent.
enum Sent {
    New(Unsent),
    Edit(MessageEdit),
    /// What a prompt gave.
    Prompt(Review),
}

/// What a new turn begins with.
#[derive(Default)]
struct Turn {
    /// For a session without one.
    title: Option<String>,
    /// Removes this message and those after it.
    delete_from: Option<MessageId>,
    sent: Option<Sent>,
}

/// One request to the provider.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    session: SessionId,
    reply: MessageId,
    endpoint: Endpoint,
    model: String,
    settings: SessionSettings,
    tools: Arc<[ToolSpec]>,
    history: Arc<Vec<ChatMessage>>,
}

impl Step {
    pub fn session(&self) -> SessionId {
        self.session
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    pub fn model(&self) -> &str {
        &self.model
    }
}

/// Whether the composer can send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    /// The messages are not loaded.
    Loading,
    NoEndpoint,
    /// None is chosen, and the endpoint has no default.
    NoModel,
    Ready,
}

/// The turn being answered: from sending until the last step ended.
struct ActiveReply {
    endpoint: Endpoint,
    model: String,
    settings: SessionSettings,
    /// For the next step, if the user chose others meanwhile.
    next_tools: Option<ToolOverrides>,
    /// Only once per turn: servers that do not start would delay each step.
    is_prepared: bool,
    calls: ToolLoop,
    state: State,
    /// Prepares the tools, streams the reply or runs a tool. Set as soon as the effect is performed.
    work: Option<WorkId>,
}

enum State {
    /// The messages are being stored.
    Starting {
        history: Vec<ChatMessage>,
        /// Goes back to where it was written if that fails.
        sent: Option<Sent>,
        /// Stop was pressed.
        stopped: bool,
    },
    Streaming(Streaming),
    Calling(Calling),
}

struct Streaming {
    message: ChatMessage,
    /// The messages before it.
    history: Arc<Vec<ChatMessage>>,
    /// Nothing is sent yet: servers are started to ask for their tools.
    is_preparing: bool,
    /// Id and name of the calls that began.
    announced: Vec<(String, String)>,
    thinking: ThinkingTime,
    /// [`Event::SaveDue`] is on its way.
    save_scheduled: bool,
}

impl Streaming {
    /// The reply as it stays, with the effect that saves it.
    fn end(
        mut self,
        status: MessageStatus,
        now: UnixMillis,
    ) -> (ChatMessage, ThinkingTime, Effect) {
        self.message.status = status;
        self.thinking.update(&self.message, true, now);
        let save = Effect::Save(Box::new(self.message.clone()));
        (self.message, self.thinking, save)
    }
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
    load_failed: bool,
    pub messages: Vec<MessageView>,
    pub composer: text_editor::Content,
    pub chips: Vec<Chip>,
    /// Pastes on their way.
    pastes: u32,
    /// Enter was pressed meanwhile.
    send_pasted: bool,
    /// The attachments of the messages.
    pub files: HashMap<AttachmentId, SentFile>,
    pub preview: Option<Preview>,
    /// Below the preview.
    pub sheet: Option<Sheet>,
    menu: Option<Menu>,
    /// What the model did not get with the last request.
    pub notice: Option<String>,
    pub error: Option<String>,
    pub scroll: Scroll,
    /// To show once the messages are loaded, with the number for its highlight.
    match_to_show: Option<(MessageId, u64)>,
    /// The match being shown and the number of its highlight.
    highlighted: Option<(MessageId, u64)>,
}

impl OpenChat {
    fn stored(&self) -> impl DoubleEndedIterator<Item = &ChatMessage> {
        self.messages.iter().map(|view| &view.message)
    }

    fn view_mut(&mut self, id: MessageId) -> Option<&mut MessageView> {
        // The one that changes is the last.
        self.messages.iter_mut().rev().find(|m| m.message.id == id)
    }

    /// What messages are sent to; `None` without an endpoint or until loaded.
    pub fn target<'a>(&'a self, settings: &'a Settings) -> Option<Target<'a>> {
        chat::resolve_target(settings, self.settings.as_ref()?)
    }

    pub fn params(&self) -> Params {
        self.settings.as_ref().map_or_default(|s| s.params)
    }

    /// Which tools the user chose; `None` until loaded.
    pub fn tool_choice(&self) -> Option<&ToolOverrides> {
        self.settings.as_ref().map(|settings| &settings.tools)
    }

    pub fn readiness(&self, settings: &Settings) -> Readiness {
        if self.settings.is_none() {
            return Readiness::Loading;
        }
        match self.target(settings) {
            None => Readiness::NoEndpoint,
            Some(Target { model: None, .. }) => Readiness::NoModel,
            Some(_) => Readiness::Ready,
        }
    }

    /// Scrolls to the match and highlights it, if it is still there.
    fn show_match(&mut self) -> Option<Vec<Effect>> {
        let (message, number) = self.match_to_show.take()?;
        self.view_mut(message)?;
        // New text must not move it away.
        self.scroll.show_match();
        self.highlighted = Some((message, number));
        Some(vec![
            Effect::ScrollToMatch,
            Effect::EndHighlightLater(number),
        ])
    }

    pub fn is_highlighted(&self, message: MessageId) -> bool {
        self.highlighted.is_some_and(|(id, _)| id == message)
    }

    /// To load it again; what is being written stays.
    fn unloaded(self) -> Self {
        Self {
            settings: None,
            load_failed: false,
            messages: Vec::new(),
            preview: None,
            error: None,
            scroll: self.scroll.reset(),
            ..self
        }
    }

    /// There is something to send, and all of it is there.
    pub fn is_complete(&self) -> bool {
        (has_text(&self.composer) || !self.chips.is_empty()) && all_stored(&self.chips)
    }

    /// The user wrote nothing yet.
    fn is_untitled(&self) -> bool {
        self.stored().all(|message| message.role != Role::User)
    }

    /// Empties the composer.
    fn take_unsent(&mut self) -> Unsent {
        self.menu = None;
        Unsent {
            text: std::mem::take(&mut self.composer).text(),
            chips: std::mem::take(&mut self.chips),
        }
    }

    /// Adds attachments of messages; returns the effects that load the images.
    fn add_files(&mut self, attachments: impl IntoIterator<Item = Attachment>) -> Vec<Effect> {
        let mut effects = Vec::new();
        for attachment in attachments {
            if let Entry::Vacant(entry) = self.files.entry(attachment.id) {
                let (file, load) = SentFile::new(self.id, attachment);
                entry.insert(file);
                effects.extend(load);
            }
        }
        effects
    }

    /// Those of these that are known.
    pub fn attachments(&self, ids: &[AttachmentId]) -> impl Iterator<Item = &Attachment> {
        let files = ids.iter().filter_map(|id| self.files.get(id));
        files.map(|file| &file.attachment)
    }

    fn image_loaded(&mut self, id: AttachmentId, size: ImageSize, image: Option<Handle>) {
        match size {
            ImageSize::Thumbnail => {
                if let Some(file) = self.files.get_mut(&id) {
                    file.thumbnail = image.map_or(Thumbnail::None, Thumbnail::Ready);
                }
            }
            ImageSize::Preview => {
                let preview = self.preview.as_mut().filter(|preview| preview.is_of(id));
                let Some(preview) = preview else {
                    return;
                };
                if let Some(image) = image {
                    preview.shown = Shown::Image(image);
                } else if matches!(preview.shown, Shown::Loading) {
                    preview.shown = Shown::Nothing("The image cannot be read.".into());
                }
            }
        }
    }

    fn paste(&mut self, text: String) {
        // An empty one would delete what is selected.
        if !text.is_empty() {
            let paste = text_editor::Edit::Paste(Arc::new(text));
            self.composer.perform(text_editor::Action::Edit(paste));
            self.text_changed();
        }
    }

    fn show_in_preview(&mut self, number: u64, shown: Shown) {
        if let Some(preview) = self.preview.as_mut().filter(|p| p.number == number) {
            preview.shown = shown;
        }
    }

    /// One that is sent, in the composer or in the sheet.
    fn file(&self, id: AttachmentId) -> Option<&Attachment> {
        let sent = self.files.get(&id).map(|file| &file.attachment);
        let reviewed = match &self.sheet {
            Some(Sheet::Review(review)) => Some(review.files()),
            _ => None,
        };
        let mut unsent = stored(&self.chips).chain(reviewed.into_iter().flatten());
        sent.or_else(|| unsent.find(|file| file.id == id))
    }

    fn open_preview(&mut self, id: AttachmentId, number: u64) -> Option<Effect> {
        let file = self.file(id)?.clone();
        let (shown, load) = match file.kind {
            AttachmentKind::Image => {
                let shown = match self.files.get(&id).map(|file| &file.thumbnail) {
                    Some(Thumbnail::Ready(image)) => Shown::Image(image.clone()),
                    // Not readable.
                    Some(Thumbnail::None) => return None,
                    Some(Thumbnail::Loading) | None => Shown::Loading,
                };
                let load = Effect::LoadImage(self.id, file.clone(), ImageSize::Preview);
                (shown, load)
            }
            AttachmentKind::Text => (
                Shown::Loading,
                Effect::LoadText(self.id, number, file.clone()),
            ),
            AttachmentKind::Pdf | AttachmentKind::Other => return None,
        };
        self.preview = Some(Preview {
            name: file.file_name.clone(),
            file: Some(file),
            number,
            shown,
        });
        Some(load)
    }

    /// The settings after a choice in the header, if it changes them. They apply
    /// from the next message: a running reply has its own.
    fn changed_settings(&self, pick: Pick, settings: &Settings) -> Option<SessionSettings> {
        let session = self.settings.as_ref()?;
        let target = self.target(settings);
        let new = match pick {
            Pick::Endpoint(id) => {
                // Choosing the same one again must not reset the model.
                let is_other = target.is_none_or(|target| target.endpoint.id != id);
                let endpoint = settings.endpoint(&id).filter(|_| is_other)?;
                let model = endpoint.default_model.as_deref();
                Target { endpoint, model }.applied_to(session.clone())
            }
            Pick::Model(id) => {
                let model = Some(id.as_str());
                Target { model, ..target? }.applied_to(session.clone())
            }
            Pick::Params(params) => SessionSettings {
                params,
                ..session.clone()
            },
        };
        (new != *session).then_some(new)
    }

    /// Adds the message unless it was loaded with the others.
    fn add(&mut self, message: ChatMessage) {
        if self.view_mut(message.id).is_none() {
            self.messages.push(MessageView::new(message));
        }
    }

    /// Shows results of tools.
    fn put(&mut self, message: ChatMessage) {
        match self.view_mut(message.id) {
            Some(view) => view.message = message,
            None => self.messages.push(MessageView::new(message)),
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

/// What was written in a session that is not open.
#[derive(Default)]
struct Draft {
    unsent: Unsent,
    error: Option<String>,
}

pub struct Chat {
    clock: Arc<dyn Clock>,
    tools: Arc<dyn ToolRegistry>,
    mcp: Mcp,
    open: Option<OpenChat>,
    /// At most one per session.
    replies: HashMap<SessionId, ActiveReply>,
    /// See [`Self::escaped`].
    escaped: UnixMillis,
    /// When something last covered or moved the cards.
    moved: UnixMillis,
    /// Of the other sessions.
    drafts: HashMap<SessionId, Draft>,
    /// Messages being edited, at most one per session.
    editors: HashMap<SessionId, Editor>,
    /// Files are dragged over the window.
    pub is_drop_target: bool,
    loads: u64,
    /// The latest one's number.
    last_chip: u64,
    /// The latest one's number, of those for the sheet, the menu and the preview.
    requests: u64,
    pub panel: Option<Panel>,
    /// Whose tools the Tools panel shows.
    pub expanded: HashSet<ServerId>,
    /// How often a text field was given the focus, which ends the selection of
    /// text: Cmd-C is for the field then.
    pub focused: u64,
    /// The latest one's number.
    highlights: u64,
    /// The pictures of formulas.
    pub formulas: Formulas,
}

impl Chat {
    pub fn new(clock: Arc<dyn Clock>, tools: Arc<dyn ToolRegistry>, mcp: Mcp) -> Self {
        Self {
            clock,
            tools,
            mcp,
            open: None,
            replies: HashMap::new(),
            escaped: 0,
            moved: 0,
            drafts: HashMap::new(),
            editors: HashMap::new(),
            is_drop_target: false,
            loads: 0,
            last_chip: 0,
            requests: 0,
            panel: None,
            expanded: HashSet::new(),
            focused: 0,
            highlights: 0,
            formulas: Formulas::default(),
        }
    }

    pub fn open_chat(&self) -> Option<&OpenChat> {
        self.open.as_ref()
    }

    /// A reply is on its way in this session: Stop instead of Send.
    pub fn is_replying(&self, session: SessionId) -> bool {
        self.replies.contains_key(&session)
    }

    /// A turn is under way in some chat. It may wait for the user to allow a call.
    pub fn is_working(&self) -> bool {
        !self.replies.is_empty()
    }

    /// Something was written and not sent in some chat; it is kept only in memory.
    pub fn has_unsent(&self) -> bool {
        let is_composing = self.open.as_ref().is_some_and(|open| {
            has_text(&open.composer)
                || !open.chips.is_empty()
                || open.pastes > 0
                || open.sheet.as_ref().is_some_and(Sheet::is_unsaved)
        });
        is_composing
            || !self.editors.is_empty()
            || self.drafts.values().any(|draft| !draft.unsent.is_empty())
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
        let mut effects = Vec::new();
        if let Some(open) = self.open.take_if(|open| Some(open.id) == session) {
            self.open = Some(open.unloaded());
        } else {
            effects.extend(self.formulas.stop().then_some(Effect::StopFormulas));
            let mut scroll = Scroll::default();
            if let Some(mut previous) = self.open.take() {
                scroll = std::mem::take(&mut previous.scroll).reset();
                effects.extend(previous.drop_sheet());
                self.keep_draft(previous);
            }
            let Some(id) = session else {
                return effects;
            };
            let Draft { unsent, error } = self.drafts.remove(&id).unwrap_or_default();
            self.open = Some(OpenChat {
                id,
                load: 0,
                settings: None,
                load_failed: false,
                messages: Vec::new(),
                composer: typed(&unsent.text),
                chips: unsent.chips,
                pastes: 0,
                send_pasted: false,
                files: HashMap::new(),
                preview: None,
                sheet: None,
                menu: None,
                notice: None,
                error,
                scroll,
                match_to_show: None,
                highlighted: None,
            });
        }
        effects.extend(self.load());
        // An editor is drawn only once the messages are loaded, perhaps out of
        // view.
        effects.push(Effect::FocusComposer);
        effects
    }

    /// Opens a search result: shows this message, or the session as usual if there
    /// is none.
    pub fn open_match(&mut self, session: SessionId, message: Option<MessageId>) -> Vec<Effect> {
        let mut effects = Vec::new();
        let open = self.open_as(session);
        // Loads again if that failed.
        if open.is_none_or(|open| open.load_failed) {
            effects = self.open(Some(session));
        }
        self.highlights += 1;
        let Some(open) = &mut self.open else {
            return effects;
        };
        open.preview = None;
        effects.extend(open.drop_sheet());
        open.match_to_show = message.map(|message| (message, self.highlights));
        if open.settings.is_some() {
            if let Some(shown) = open.show_match() {
                effects.extend(shown);
            } else if message.is_some() {
                open.scroll.follow();
                effects.push(Effect::ScrollToEnd);
            }
            // Otherwise the new messages' height is not known yet.
            open.scroll.check_fit();
        }
        effects
    }

    /// Asks for the open chat's formulas that are not known in this colour, those at the
    /// end first.
    pub fn request_formulas(&mut self, color: [u8; 3]) -> Option<Effect> {
        let messages = self.open.iter_mut().flat_map(|open| &mut open.messages);
        let formulas = messages
            .rev()
            .flat_map(|view| view.formulas.iter_mut().rev());
        let wanted = self.formulas.ahead(formulas, color);
        (!wanted.is_empty()).then_some(Effect::RenderFormulas(wanted))
    }

    fn formulas_rendered(&mut self, answers: Vec<Answer>) -> Vec<Effect> {
        let known = self.formulas.rendered(answers);
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let mut has_changed = false;
        for formula in open.messages.iter_mut().flat_map(|view| &mut view.formulas) {
            if let Some(known) = known.get(&formula.source)
                && formula.known != Some(*known)
            {
                formula.known = Some(*known);
                has_changed = true;
            }
        }
        if !has_changed {
            return vec![];
        }
        // They have other heights than their sources had.
        self.moved = self.clock.now();
        if open.highlighted.is_some() {
            vec![Effect::ScrollToMatch]
        } else {
            open.grown()
        }
    }

    fn keep_draft(&mut self, mut open: OpenChat) {
        let unsent = open.take_unsent();
        if !unsent.is_empty() {
            let error = open.error;
            self.drafts.insert(open.id, Draft { unsent, error });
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

    /// Its window was opened: the widgets are new.
    pub fn shown(&mut self) -> Vec<Effect> {
        self.is_drop_target = false;
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let scroll = match open.scroll.restore() {
            Some(offset) => Effect::ScrollTo(offset),
            None => Effect::ScrollToEnd,
        };
        vec![scroll, self.focus()]
    }

    /// Nothing else is in use.
    pub fn refocus(&mut self) -> Vec<Effect> {
        Vec::from_iter(self.open.is_some().then(|| self.focus()))
    }

    /// Back to where the user writes.
    fn focus(&self) -> Effect {
        match &self.open {
            Some(open) if open.sheet.is_some() => Effect::FocusSheet,
            Some(open) if self.editors.contains_key(&open.id) => Effect::FocusEditor,
            _ => Effect::FocusComposer,
        }
    }

    /// Closes what covers the messages, if anything does.
    pub fn dismiss(&mut self) -> Option<Vec<Effect>> {
        let open = self.open.as_mut()?;
        if open.preview.take().is_some() {
            return Some(vec![self.focus()]);
        }
        if open.sheet.is_some() {
            return Some(self.close_sheet());
        }
        // The composer may not have the focus.
        open.menu.take()?;
        Some(vec![self.focus()])
    }

    /// The user has not given it up, and it is not done.
    pub fn waits_for(&self, errand: Errand) -> bool {
        let open = self.open.as_ref();
        match errand {
            Errand::Attach(id) => {
                let drafts = self.drafts.values().map(|draft| &draft.unsent.chips);
                let mut chips = drafts.chain(open.map(|open| &open.chips)).flatten();
                chips.any(|chip| chip.id == id && chip.stored.is_none())
            }
            Errand::Read(number) => open
                .and_then(|open| open.preview.as_ref())
                .is_some_and(|preview| preview.number == number && preview.is_loading()),
            Errand::Prompt(number) => open.is_some_and(|open| open.runs_prompt(number)),
        }
    }

    /// Something covers the messages and the composer.
    pub fn is_covered(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.preview.is_some() || open.sheet.is_some())
    }

    /// The effect gives the focus to something that is covered.
    pub fn covers_target(&self, effect: &Effect) -> bool {
        match effect {
            Effect::FocusComposer | Effect::FocusEditor => self.is_covered(),
            Effect::FocusSheet => {
                let open = self.open.as_ref();
                open.is_some_and(|open| open.preview.is_some())
            }
            _ => false,
        }
    }

    /// The session was deleted.
    pub fn forget(&mut self, session: SessionId) -> Vec<Effect> {
        let draft = self.drafts.remove(&session).map(|draft| draft.unsent.chips);
        self.editors.remove(&session);
        let mut open = self.open.take_if(|open| open.id == session);
        let sheet = open.as_mut().and_then(OpenChat::drop_sheet);
        let chips = draft.or(open.map(|open| open.chips)).unwrap_or_default();
        let mut effects = Vec::from_iter(discard(&chips));
        effects.extend(sheet);
        if let Some(active) = self.replies.remove(&session) {
            effects.extend(active.work.map(Effect::EndStream));
            match active.state {
                // Perhaps not stored yet.
                State::Starting {
                    sent: Some(sent), ..
                } => effects.extend(match sent {
                    Sent::New(unsent) => discard(&unsent.chips),
                    Sent::Prompt(review) => review.discard(),
                    Sent::Edit(_) => None,
                }),
                State::Calling(calling) => {
                    effects.extend(self.sign_in_left(calling.sign_in.as_ref()));
                }
                _ => {}
            }
        }
        effects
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

    /// Which task streams the session's reply or runs its tool.
    pub fn working_as(&mut self, session: SessionId, id: WorkId) {
        if let Some(active) = self.replies.get_mut(&session) {
            active.work = Some(id);
        }
    }

    pub fn act(&mut self, action: Action, settings: &Settings) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let id = open.id;
        match action {
            Action::Edit(action) => self.edit(action),
            Action::Send => self.send(settings),
            Action::Retry => self.retry(settings),
            Action::Continue => self.continue_turn(settings),
            Action::DecideCall(reply, call, decision) => self.decide(reply, &call, decision),
            Action::AnswerSignIn(reply, call, yes) => self.answer_sign_in(reply, &call, yes),
            Action::ToggleCard(message, call, part) => {
                let Some(view) = open.view_mut(message) else {
                    return vec![];
                };
                view.toggle_card(call, part);
                vec![Effect::ScrollTo(open.scroll.hold())]
            }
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
            Action::CancelEdit | Action::CancelEditByKey => {
                self.editors.remove(&id);
                vec![Effect::FocusComposer]
            }
            Action::SaveEdit => self.save_edit(settings, None),
            Action::ConfirmEdit(message) => self.save_edit(settings, Some(message)),
            Action::Stop | Action::StopByKey => {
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
            Action::OpenLink(url) | Action::OpenLinkOfCard(url) if is_allowed_link(&url) => {
                vec![Effect::OpenLink(id, url)]
            }
            Action::OpenLink(_) | Action::OpenLinkOfCard(_) => vec![],
            Action::JumpToLatest => open.follow(),
            Action::TogglePanel(panel) => {
                self.panel = (self.panel != Some(panel)).then_some(panel);
                vec![]
            }
            Action::Use(server, tool, used) => {
                self.choose_tools(settings, &server, tool.as_deref(), used)
            }
            Action::ExpandServer(server) => self.expand(server),
            Action::Pick(pick) => {
                let is_picked = !matches!(pick, Pick::Params(_));
                let mut effects = Vec::new();
                if let Some(new) = open.changed_settings(pick, settings) {
                    open.settings = Some(new.clone());
                    effects.push(Effect::SaveSettings(id, Box::new(new)));
                }
                if is_picked {
                    effects.push(self.focus());
                }
                effects
            }
            Action::PickFiles => vec![Effect::PickFiles(id)],
            Action::Paste => {
                open.pastes += 1;
                vec![Effect::Paste(id)]
            }
            Action::RemoveChip(_)
            | Action::DragOver(_)
            | Action::Drop(_)
            | Action::OpenPreview(_)
            | Action::ShowText(..)
            | Action::OpenResource(_)
            | Action::ClosePreview
            | Action::Attach(_) => self.act_on_files(action),
            Action::Sheet(action) => self.act_on_sheet(action, settings),
        }
    }

    /// Attachments and what is shown of them.
    fn act_on_files(&mut self, action: Action) -> Vec<Effect> {
        let number = self.next_number();
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let id = open.id;
        match action {
            Action::RemoveChip(chip) => {
                let removed = self.composing(id).and_then(|mut c| c.remove(chip));
                // The button took the focus.
                removed.into_iter().chain([Effect::FocusComposer]).collect()
            }
            Action::DragOver(is_over) => {
                self.is_drop_target = is_over;
                vec![]
            }
            Action::Drop(path) => {
                self.is_drop_target = false;
                self.attach(id, vec![Source::File(path)])
            }
            Action::OpenPreview(image) => open.open_preview(image, number).into_iter().collect(),
            Action::ShowText(name, text) => {
                open.preview = Some(Preview {
                    file: None,
                    number,
                    name,
                    shown: Shown::text(&text),
                });
                vec![]
            }
            Action::OpenResource(resource) => {
                open.preview = Some(Preview {
                    file: None,
                    number,
                    name: resource.name.clone(),
                    shown: Shown::Loading,
                });
                vec![Effect::ReadResource(id, number, resource)]
            }
            Action::ClosePreview => {
                open.preview = None;
                vec![self.focus()]
            }
            Action::Attach(source) => {
                let mut effects = self.attach(id, vec![source]);
                effects.push(Effect::FocusComposer);
                effects
            }
            _ => vec![],
        }
    }

    /// Shows or hides the tools of this server.
    fn expand(&mut self, server: ServerId) -> Vec<Effect> {
        if !self.expanded.remove(&server) {
            self.expanded.insert(server);
        }
        vec![]
    }

    /// Saves the change for the open chat. A running turn has it from its next step.
    fn choose_tools(
        &mut self,
        settings: &Settings,
        server: &ServerId,
        tool: Option<&str>,
        used: bool,
    ) -> Vec<Effect> {
        let open = self.open.as_mut();
        let Some((open, server)) = open.zip(settings.mcp_server(server)) else {
            return vec![];
        };
        let Some(chosen) = &mut open.settings else {
            return vec![];
        };
        match tool {
            Some(tool) => chosen.tools.set_tool(server, tool, used),
            None => chosen.tools.set_server(server, used),
        }
        if let Some(active) = self.replies.get_mut(&open.id) {
            active.next_tools = Some(chosen.tools.clone());
        }
        vec![Effect::SaveSettings(open.id, Box::new(chosen.clone()))]
    }

    /// The message being written in this session. If it is not open, only if there
    /// is a draft.
    fn composing(&mut self, session: SessionId) -> Option<Composing<'_>> {
        let (chips, error) = match &mut self.open {
            Some(open) if open.id == session => (&mut open.chips, &mut open.error),
            _ => {
                let draft = self.drafts.get_mut(&session)?;
                (&mut draft.unsent.chips, &mut draft.error)
            }
        };
        Some(Composing {
            session,
            chips,
            error,
            last_chip: &mut self.last_chip,
        })
    }

    fn attach(&mut self, session: SessionId, sources: Vec<Source>) -> Vec<Effect> {
        let composing = self.composing(session);
        composing.map_or_else(Vec::new, |mut composing| composing.attach(sources))
    }

    fn pasted(&mut self, session: SessionId, pasted: Pasted, settings: &Settings) -> Vec<Effect> {
        let Some(open) = self.open_as(session) else {
            return vec![];
        };
        open.pastes = open.pastes.saturating_sub(1);
        let send = open.pastes == 0 && std::mem::take(&mut open.send_pasted);
        match pasted {
            Pasted::Text(text) => {
                open.paste(text);
                if send { self.send(settings) } else { vec![] }
            }
            // Enter pressed meanwhile is ignored: the files have to be read first.
            Pasted::Attachments(sources) => self.attach(session, sources),
        }
    }

    fn send(&mut self, settings: &Settings) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        if open.pastes > 0 {
            open.send_pasted = true;
            return vec![];
        }
        if !open.is_complete() || open.sheet.is_some() {
            return vec![];
        }
        if open.readiness(settings) != Readiness::Ready || self.replies.contains_key(&open.id) {
            return vec![];
        }
        let user = open.take_unsent();
        let title = if open.is_untitled() {
            let file = stored(&user.chips).next().map(|file| &file.file_name);
            chat::derive_title(&user.text).or_else(|| file.cloned())
        } else {
            None
        };
        let turn = Turn {
            title,
            sent: Some(Sent::New(user)),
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

    /// Begins a turn in the open session, which has to be ready.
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
        let mut sent_files = Vec::new();
        let (messages, edit) = match &turn.sent {
            Some(Sent::New(user)) => {
                sent_files.extend(stored(&user.chips).cloned());
                let ids = sent_files.iter().map(|file| file.id).collect();
                (vec![NewMessage::from_user(&user.text, ids)], None)
            }
            Some(Sent::Edit(edit)) => {
                sent_files.extend(open.attachments(&edit.attachments).cloned());
                if let Some(view) = open.view_mut(edit.id) {
                    view.message.parts = edit.parts();
                    view.message.attachments.clone_from(&edit.attachments);
                }
                (vec![], Some(edit.clone()))
            }
            Some(Sent::Prompt(review)) => {
                sent_files.extend(review.files().cloned());
                (review.new_messages(), None)
            }
            None => (vec![], None),
        };
        let new = NewTurn {
            settings: (resolved != session).then(|| resolved.clone()),
            title: turn.title,
            delete_from: turn.delete_from,
            edit,
            messages,
            model: model.clone(),
        };
        let check = Check::new(target.endpoint, &model, sent_files).map(Box::new);
        reply.insert(ActiveReply {
            endpoint: target.endpoint.clone(),
            model,
            settings: resolved.clone(),
            next_tools: None,
            is_prepared: false,
            calls: ToolLoop::new(settings.tools.max_calls_per_turn),
            work: None,
            state: State::Starting {
                history: open.stored().cloned().collect(),
                sent: turn.sent,
                stopped: false,
            },
        });
        open.settings = Some(resolved);
        open.error = None;
        open.notice = None;
        let mut effects = vec![Effect::Start(open.id, Box::new(new), check)];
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

    pub fn on_event(&mut self, event: Event, settings: &Settings) -> Vec<Effect> {
        match event {
            Event::Loaded(load, result) => self.loaded(load, result),
            Event::Started(session, begun) => self.started(session, *begun),
            Event::NotStarted(session, error) => self.not_started(session, error),
            Event::ToolsReady(session, reply) => self.tools_ready(session, reply),
            Event::Reply(session, reply, batch) => self.receive(session, reply, batch),
            Event::ReplyFailed(session, reply, error) => {
                if self.streaming(session, reply).is_some() {
                    self.finish(session, MessageStatus::Failed { error })
                } else {
                    vec![]
                }
            }
            Event::ToolDone(session, reply, call, result) => {
                self.tool_done(session, reply, &call, *result)
            }
            Event::SignInNeeded(session, reply, call, wanted) => {
                self.sign_in_needed(session, reply, &call, wanted)
            }
            Event::SaveDue(session, reply) => match self.streaming(session, reply) {
                Some(streaming) => {
                    streaming.save_scheduled = false;
                    vec![Effect::Save(Box::new(streaming.message.clone()))]
                }
                None => vec![],
            },
            Event::HighlightOver(number) => self.highlight_over(number),
            Event::Picked(session, paths) => {
                let sources = paths.into_iter().map(Source::File).collect();
                let mut effects = self.attach(session, sources);
                effects.push(Effect::FocusComposer);
                effects
            }
            Event::Pasted(session, pasted) => self.pasted(session, pasted, settings),
            Event::Attached(session, chip, results) => self.attached(session, chip, results),
            Event::PreviewLoaded(session, number, shown) => {
                if let Some(open) = self.open_as(session) {
                    open.show_in_preview(number, shown);
                }
                vec![]
            }
            Event::Fetched(session, number, fetched) => self.fetched(session, number, fetched),
            Event::ImageLoaded(session, id, size, image) => {
                if let Some(open) = self.open_as(session) {
                    open.image_loaded(id, size, image);
                }
                vec![]
            }
            Event::LeftOut(session, notice) => {
                if let Some(open) = self.open_as(session) {
                    open.notice = Some(notice);
                }
                vec![]
            }
            Event::Failed(session, error) => {
                if let Some(open) = self.open_as(session) {
                    open.error = Some(error);
                }
                vec![]
            }
            Event::FormulasRendered(answers) => self.formulas_rendered(answers),
            Event::FormulaShown(message, index) => {
                let open = self.open.as_mut();
                let view = open.and_then(|open| open.view_mut(message));
                let formula = view.and_then(|view| view.formulas.get(index));
                let wanted = formula.and_then(|formula| self.formulas.shown(formula));
                let wanted = wanted.map(|key| Effect::RenderFormulas(vec![key]));
                wanted.into_iter().collect()
            }
            Event::SelectedBeyond(by) => vec![Effect::ScrollBy(by)],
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
                    self.cards_moved();
                    // Then the end also stays in view when the window is resized.
                    vec![Effect::ScrollToEnd]
                } else {
                    vec![]
                }
            }
        }
    }

    fn highlight_over(&mut self, number: u64) -> Vec<Effect> {
        if let Some(open) = &mut self.open
            && open.highlighted.take_if(|(_, n)| *n == number).is_some()
        {
            open.scroll.match_shown();
        }
        vec![]
    }

    fn attached(
        &mut self,
        session: SessionId,
        chip: u64,
        results: Vec<Result<Attachment, String>>,
    ) -> Vec<Effect> {
        let unused = match self.composing(session) {
            Some(mut composing) => composing.attached(chip, results),
            None => discard_files(results.iter().filter_map(|file| file.as_ref().ok())),
        };
        unused.into_iter().collect()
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

    fn loaded(&mut self, load: u64, result: Result<Contents, String>) -> Vec<Effect> {
        let Some(open) = self.open.as_mut().filter(|open| open.load == load) else {
            return vec![];
        };
        let (session, mut messages, attachments) = match result {
            Ok(loaded) => loaded,
            Err(error) => {
                open.error = Some(format!("Could not load the chat: {error}"));
                open.load_failed = true;
                return vec![];
            }
        };
        let active = self.replies.get(&open.id);
        match active.map(|active| &active.state) {
            // The store may not have the turn yet; `started` adds its messages.
            Some(State::Starting { history, .. }) => messages.clone_from(history),
            Some(State::Calling(calling)) => {
                messages.clone_from(&calling.history);
                let results = &calling.results;
                messages.extend((!results.parts.is_empty()).then(|| results.clone()));
            }
            Some(State::Streaming(_)) | None => {}
        }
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
        open.load_failed = false;
        self.moved = self.clock.now();
        let mut effects = open.add_files(attachments);
        let end = open.follow();
        effects.extend(open.show_match().unwrap_or(end));
        effects
    }

    fn started(&mut self, session: SessionId, begun: BegunTurn) -> Vec<Effect> {
        let Some(active) = self.replies.get_mut(&session) else {
            return vec![];
        };
        let State::Starting {
            history,
            sent,
            stopped,
        } = &mut active.state
        else {
            return vec![];
        };
        let stopped = *stopped;
        let is_prepared = std::mem::replace(&mut active.is_prepared, true);
        let must_prepare = !is_prepared && self.tools.must_prepare(&active.settings.tools);
        let reply = begun.reply.id;
        let unprepared = must_prepare.then(|| Box::new(active.settings.tools.clone()));
        let files: Vec<_> = match sent.take() {
            Some(Sent::New(sent)) => stored(&sent.chips).cloned().collect(),
            Some(Sent::Prompt(review)) => review.files().cloned().collect(),
            Some(Sent::Edit(_)) | None => vec![],
        };
        let mut history = std::mem::take(history);
        history.extend(begun.messages.iter().cloned());
        active.state = State::Streaming(Streaming {
            message: begun.reply.clone(),
            history: Arc::new(history),
            is_preparing: must_prepare,
            announced: Vec::new(),
            thinking: ThinkingTime::default(),
            save_scheduled: false,
        });
        let mut effects = Vec::new();
        if let Some(open) = self.open_as(session) {
            if open.settings.is_none() {
                // What is being loaded may be behind.
                effects.extend(self.load());
            } else {
                for message in begun.messages.into_iter().chain([begun.reply]) {
                    open.add(message);
                }
                effects.extend(open.add_files(files));
                effects.extend(open.grown());
            }
        }
        if stopped {
            effects.extend(self.finish(session, MessageStatus::Stopped));
        } else {
            effects.extend(match unprepared {
                Some(tools) => Some(Effect::PrepareTools(session, reply, tools)),
                None => self.start_step(session),
            });
            effects.push(Effect::Changed(session));
        }
        effects
    }

    fn tools_ready(&mut self, session: SessionId, reply: MessageId) -> Vec<Effect> {
        match self.streaming(session, reply) {
            Some(streaming) if streaming.is_preparing => streaming.is_preparing = false,
            // Stopped in the meantime.
            _ => return vec![],
        }
        let done = self.replies.get_mut(&session).and_then(|r| r.work.take());
        let done = done.map(Effect::EndStream);
        done.into_iter().chain(self.start_step(session)).collect()
    }

    /// The tools of the next step, as the user sees them in the Tools panel.
    pub fn chosen_tools(&self, open: &OpenChat) -> Arc<[parley_core::tools::ToolDef]> {
        let chosen = open.tool_choice();
        chosen.map_or_default(|chosen| self.tools.tools(chosen))
    }

    /// The model of the running turn.
    pub fn replying(&self, session: SessionId) -> Option<(&Endpoint, &str)> {
        let active = self.replies.get(&session)?;
        Some((&active.endpoint, &active.model))
    }

    /// Tool servers are being started for the reply at the end.
    pub fn is_preparing(&self, open: &OpenChat) -> bool {
        let active = self.replies.get(&open.id).map(|active| &active.state);
        matches!(active, Some(State::Streaming(s)) if s.is_preparing)
    }

    /// Sends one request of the session's turn.
    fn start_step(&mut self, session: SessionId) -> Option<Effect> {
        let active = self.replies.get_mut(&session)?;
        if let Some(tools) = active.next_tools.take() {
            active.settings.tools = tools;
        }
        let tools = self.tools(session);
        let tools: Arc<[_]> = tools.iter().map(|tool| tool.spec.clone()).collect();
        let active = self.replies.get_mut(&session)?;
        let State::Streaming(streaming) = &active.state else {
            return None;
        };
        active.calls.step_started(tools.clone());
        Some(Effect::Stream(Box::new(Step {
            session,
            reply: streaming.message.id,
            endpoint: active.endpoint.clone(),
            model: active.model.clone(),
            settings: active.settings.clone(),
            tools,
            history: streaming.history.clone(),
        })))
    }

    fn not_started(&mut self, session: SessionId, error: String) -> Vec<Effect> {
        let Some(ActiveReply {
            state: State::Starting { sent, .. },
            ..
        }) = self.replies.remove(&session)
        else {
            // Deleted.
            return vec![];
        };
        let unsent = match sent {
            Some(Sent::New(unsent)) => unsent,
            Some(Sent::Edit(edit)) => {
                self.editors.insert(session, Editor::new(edit));
                Unsent::default()
            }
            Some(Sent::Prompt(review)) => return self.not_inserted(session, review, error),
            None => Unsent::default(),
        };
        let Some(open) = self.open_as(session) else {
            let draft = self.drafts.entry(session).or_default();
            draft.unsent = unsent.followed_by(std::mem::take(&mut draft.unsent));
            draft.error = Some(error);
            return vec![];
        };
        open.error = Some(error);
        if !unsent.is_empty() {
            let unsent = unsent.followed_by(open.take_unsent());
            open.composer = typed(&unsent.text);
            open.chips = unsent.chips;
        }
        // Shows a reply again that should have been replaced.
        self.load()
    }

    /// Back to the sheet, if the chat is still shown.
    fn not_inserted(
        &mut self,
        session: SessionId,
        mut review: Review,
        error: String,
    ) -> Vec<Effect> {
        match self.open_as(session) {
            Some(open) if open.sheet.is_none() => {
                review.errors = vec![error];
                open.sheet = Some(Sheet::Review(review));
                self.load()
            }
            Some(open) => {
                open.error = Some(error);
                review.discard().into_iter().chain(self.load()).collect()
            }
            None => {
                let draft = self.drafts.entry(session).or_default();
                draft.error = Some(error);
                Vec::from_iter(review.discard())
            }
        }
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
            if let ChatEvent::ToolCallStart { id, name } = &event {
                streaming.announced.push((id.clone(), name.clone()));
            }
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
        let tools = self.tools(session);
        let Some(active) = self.replies.get_mut(&session) else {
            return vec![];
        };
        let State::Streaming(streaming) = &active.state else {
            return vec![];
        };
        let Some(progress) = active.calls.step_ended(&streaming.message, &tools) else {
            return self.finish(session, MessageStatus::Complete);
        };
        let Some(mut active) = self.replies.remove(&session) else {
            return vec![];
        };
        let State::Streaming(streaming) = active.state else {
            return vec![];
        };
        let now = self.clock.now();
        let history = streaming.history.clone();
        let (reply, thinking, save) = streaming.end(MessageStatus::Complete, now);
        let mut effects = Vec::from_iter(active.work.take().map(Effect::EndStream));
        effects.push(save);
        let mut history = Arc::unwrap_or_clone(history);
        history.push(reply.clone());
        active.state = State::Calling(Calling::new(&reply, history, now));
        self.replies.insert(session, active);
        if let Some(open) = self.open_as(session) {
            effects.extend(open.show(&reply, thinking));
        }
        effects.extend(self.progressed(session, progress, vec![]));
        effects
    }

    /// Ends the turn, however it went. A turn whose messages are not stored yet
    /// is only forgotten.
    fn finish(&mut self, session: SessionId, status: MessageStatus) -> Vec<Effect> {
        let Some(mut active) = self.replies.remove(&session) else {
            return vec![];
        };
        let now = self.clock.now();
        let mut effects = Vec::from_iter(active.work.map(Effect::EndStream));
        let (reply, results) = match active.state {
            State::Starting { .. } => return vec![],
            State::Streaming(streaming) => {
                let (reply, thinking, save) = streaming.end(status, now);
                effects.push(save);
                let stopped = if reply.status == MessageStatus::Stopped {
                    chat::stopped_results(&reply)
                } else {
                    vec![]
                };
                let results = (!stopped.is_empty()).then(|| tools::results(session, stopped, now));
                (Some((reply, thinking)), results)
            }
            State::Calling(mut calling) => {
                effects.extend(self.sign_in_left(calling.sign_in.as_ref()));
                calling.results.parts.extend(active.calls.stop());
                (None, Some(calling.results))
            }
        };
        if let Some(results) = &results {
            effects.push(Effect::SaveToolResults(Box::new(results.clone())));
        }
        let Some(open) = self.open_as(session) else {
            return effects;
        };
        if open.settings.is_none() {
            // What is being loaded is behind.
            effects.extend(self.load());
            return effects;
        }
        if let Some((reply, thinking)) = reply {
            effects.extend(open.show(&reply, thinking));
        }
        if let Some(results) = results {
            open.put(results);
            effects.extend(open.grown());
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

fn down(y: f32) -> AbsoluteOffset {
    AbsoluteOffset { x: 0.0, y }
}

/// Turns an effect into a task. Store calls are made here, in order. Streams are
/// for [`stream_reply`].
pub fn perform(
    effect: Effect,
    store: &Store,
    services: &Services,
    models: &Models,
) -> Task<Message> {
    match effect {
        Effect::Load(load, id) => {
            let (session, messages) = (store.session(id), store.list_messages(id));
            let attachments = store.list_attachments(id);
            let loaded = async move { Ok((session.await?, messages.await?, attachments.await?)) };
            Task::perform(loaded, move |result: Result<_, StoreError>| {
                Message::ChatEvent(Event::Loaded(load, result.map_err(|e| e.to_string())))
            })
        }
        Effect::Start(session, turn, None) => {
            Task::perform(store.begin_turn(session, *turn), move |result| {
                Message::ChatEvent(begun(session, result))
            })
        }
        Effect::Start(session, mut turn, Some(check)) => {
            let listed = models.known(&check.endpoint.id, &check.model);
            // At once: the user may choose others during the check.
            let saved = turn.settings.take();
            let saved = saved.map(|new| store.update_session_settings(session, new));
            let (store, services) = (store.clone(), services.clone());
            let start = async move {
                if let Some(saved) = saved
                    && let Err(error) = saved.await
                {
                    return begun(session, Err(error));
                }
                match check.refusal(listed, &services).await {
                    Some(refusal) => Event::NotStarted(session, refusal),
                    None => begun(session, store.begin_turn(session, *turn).await),
                }
            };
            Task::perform(start, Message::ChatEvent)
        }
        Effect::SaveLater(session, reply) => {
            after(SAVE_INTERVAL, move || Event::SaveDue(session, reply))
        }
        Effect::Save(message) => save(*message, store),
        Effect::SaveToolResults(message) => save_tool_results(*message, store),
        Effect::SaveSettings(session, new) => {
            Task::future(store.update_session_settings(session, *new))
                .then(move |result| saved(result, session, "the chat's settings"))
        }
        Effect::Changed(session) => Task::done(Message::SessionChanged(session)),
        Effect::Copy(text) => iced::clipboard::write(text).discard(),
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
        Effect::Paste(session) => {
            let services = services.clone();
            Task::future(async move { services.read_clipboard().await })
                .then(|clip| match clip {
                    Some(clip) => Task::done(Pasted::from_clip(clip, &ZonedDateTime::now())),
                    None => iced::clipboard::read_text()
                        .map(|text| Pasted::Text(text.map_or_default(Arc::unwrap_or_clone))),
                })
                .map(move |pasted| Message::ChatEvent(Event::Pasted(session, pasted)))
        }
        Effect::Discard(ids) => discard_stored(store, ids),
        effect @ (Effect::Attach(..)
        | Effect::LoadImage(..)
        | Effect::LoadText(..)
        | Effect::ReadResource(..)
        | Effect::Request(..)) => fetch(effect, store, services),
        Effect::ScrollToEnd => snap_to_end(MESSAGES_ID, Animation::Instant),
        Effect::ScrollTo(y) => scroll_to(MESSAGES_ID, down(y), Animation::Instant),
        Effect::ScrollBy(y) => scroll_by(MESSAGES_ID, down(y), Animation::Instant),
        Effect::ScrollToMatch => reveal(MESSAGES_ID, MATCH_ID, Place::Top(MATCH_MARGIN)),
        Effect::EndHighlightLater(number) => {
            after(HIGHLIGHT_TIME, move || Event::HighlightOver(number))
        }
        Effect::FocusComposer => crate::ui::focus(COMPOSER_ID),
        Effect::FocusEditor => crate::ui::focus(EDITOR_ID),
        Effect::FocusSheet => crate::ui::focus(SHEET_ID),
        Effect::RevealPrompt => reveal(PROMPTS_ID, PROMPT_ID, Place::InView),
        // Handled by the app, which owns the running tasks, the dialog and the window.
        Effect::Stream(_)
        | Effect::RenderFormulas(_)
        | Effect::StopFormulas
        | Effect::PrepareTools(..)
        | Effect::RunTool(_)
        | Effect::SignIn(_)
        | Effect::CancelSignIn(_)
        | Effect::EndStream(_)
        | Effect::AskResend { .. }
        | Effect::PickFiles(_) => Task::none(),
    }
}

fn discard_stored(store: &Store, ids: Vec<AttachmentId>) -> Task<Message> {
    let discarded = store.discard_attachments(ids).inspect_err(|error| {
        // They are removed at a later start.
        tracing::warn!(%error, "could not remove attachments");
    });
    Task::future(discarded).discard()
}

/// What an MCP server works on for the user. They may give it up; then the server must
/// not ask them for anything, nor for a reply of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Errand {
    /// For the chip with this number.
    Attach(u64),
    /// For the preview or the prompt with the number of its request.
    Read(u64),
    Prompt(u64),
}

impl Errand {
    pub fn of(effect: &Effect) -> Option<Self> {
        Some(match effect {
            Effect::Attach(_, chip, Source::Resource { .. }) => Self::Attach(*chip),
            Effect::ReadResource(_, number, _) => Self::Read(*number),
            Effect::Request(_, number, Request::Prompt(..)) => Self::Prompt(*number),
            _ => return None,
        })
    }
}

/// Reads files, and asks the MCP servers.
fn fetch(effect: Effect, store: &Store, services: &Services) -> Task<Message> {
    match effect {
        Effect::Attach(session, chip, source) => {
            let stored = source.store(store.clone(), services.mcp.clone());
            Task::perform(stored, move |result| {
                Message::ChatEvent(Event::Attached(session, chip, result))
            })
        }
        Effect::LoadImage(session, attachment, size) => {
            let id = attachment.id;
            let image = load_image(store.attachment_path(&attachment), size);
            Task::perform(image, move |image| {
                Message::ChatEvent(Event::ImageLoaded(session, id, size, image))
            })
        }
        Effect::LoadText(session, number, file) => {
            let text = load_text(store.attachment_path(&file));
            Task::perform(text, move |shown| {
                Message::ChatEvent(Event::PreviewLoaded(session, number, shown))
            })
        }
        Effect::ReadResource(session, number, resource) => {
            let read = read_shown(services.mcp.clone(), *resource);
            Task::perform(read, move |shown| {
                Message::ChatEvent(Event::PreviewLoaded(session, number, shown))
            })
        }
        Effect::Request(session, number, request) => {
            let fetched = request.perform(session, store.clone(), services.mcp.clone());
            Task::perform(fetched, move |fetched| {
                Message::ChatEvent(Event::Fetched(session, number, fetched))
            })
        }
        _ => Task::none(),
    }
}

fn after(time: Duration, event: impl FnOnce() -> Event + Send + 'static) -> Task<Message> {
    Task::perform(tokio::time::sleep(time), |()| Message::ChatEvent(event()))
}

/// Lets the user choose files to attach.
pub fn pick_files(session: SessionId, window: window::Id, services: &Services) -> Task<Message> {
    let dialogs = services.dialogs.clone();
    window::run(window, move |window| {
        dialogs.pick_files("Attach files", &window)
    })
    .then(Task::future)
    .map(move |paths| Message::ChatEvent(Event::Picked(session, paths)))
}

fn begun(session: SessionId, result: Result<BegunTurn, StoreError>) -> Event {
    match result {
        Ok(begun) => Event::Started(session, Box::new(begun)),
        Err(error) => Event::NotStarted(session, format!("Could not store the message: {error}")),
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
        result => saved(result, session, "the reply"),
    })
}

fn save_tool_results(message: ChatMessage, store: &Store) -> Task<Message> {
    let session = message.session_id;
    Task::future(store.save_tool_results(message)).then(move |result| match result {
        // Its last activity changed.
        Ok(()) => Task::done(Message::SessionChanged(session)),
        result => saved(result, session, "the result of a tool"),
    })
}

fn saved(result: Result<(), StoreError>, session: SessionId, what: &str) -> Task<Message> {
    match result {
        // The session was deleted.
        Ok(()) | Err(StoreError::NotFound) => Task::none(),
        Err(error) => {
            tracing::warn!(%error, "could not save {what}");
            let error = format!("Could not save {what}: {error}");
            Task::done(Message::ChatEvent(Event::Failed(session, error)))
        }
    }
}

/// Sends the request and reports the reply. `listed`: see [`Models::known`].
/// Dropping the stream cancels the request.
pub fn stream_reply(
    step: Step,
    listed: Option<Vec<ModelInfo>>,
    services: Services,
    store: Store,
) -> BoxStream<'static, Message> {
    let Step {
        session,
        reply,
        endpoint,
        model,
        settings,
        tools,
        history,
    } = step;
    let events = async move {
        let protocol = services.protocol(&endpoint, listed).await;
        let protocol = protocol.map_err(|error| error.to_string())?;
        let loaded = attachment::load(&store, &*protocol, &model, &history).await;
        let loaded = loaded.map_err(|error| format!("Could not load the attachments: {error}"))?;
        let capabilities = protocol.capabilities(&model);
        let request = chat::build_request(
            &model,
            &settings,
            &capabilities,
            &tools,
            &history,
            &loaded.parts,
        );
        // The files are large, and the request has what it needs.
        drop(loaded.parts);
        Ok((loaded.notice, protocol.stream(request)))
    };
    stream::once(events)
        .flat_map(move |events: Result<_, String>| match events {
            Ok((notice, events)) => {
                let notice = notice.map(|notice| Event::LeftOut(session, notice));
                let batches =
                    chat::coalesce(events).map(move |batch| Event::Reply(session, reply, batch));
                stream::iter(notice).chain(batches).boxed()
            }
            Err(error) => {
                let failed = Event::ReplyFailed(session, reply, error);
                stream::once(std::future::ready(failed)).boxed()
            }
        })
        .map(Message::ChatEvent)
        .boxed()
}

#[cfg(test)]
mod tests;
