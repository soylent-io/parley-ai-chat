//! Resources and prompts of MCP servers: the sheet over the chat and the menu above
//! the composer.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures::{StreamExt as _, stream};
use iced::widget::text_editor;
use parley_core::chat::derive_title;
use parley_core::domain::{
    Attachment, McpSource, Message as ChatMessage, MessagePart, Role, SessionId,
};
use parley_core::mcp::ServerId;
use parley_core::settings::Settings;
use parley_core::store::{NewMessage, Store};
use parley_core::text::shortened;
use parley_mcp::{
    ChatServer, Completed, Completion, Listed, Mcp, Prompt, PromptContent, PromptMessage, Resource,
    Resources, ServerStatus, Template,
};

use super::attachments::{Source, discard_files, ingest, no_room, read_and_ingest};
use super::{Chat, Effect, OpenChat, Readiness, Sent, Turn};
use crate::sidebar::Direction;

/// How long the user does not type before values are suggested.
const COMPLETE_AFTER: Duration = Duration::from_millis(250);
/// How many values are suggested at once.
const MAX_SUGGESTED: usize = 8;
/// The text finds the others.
const MAX_ROWS: usize = 200;
/// Of a prompt; the user has to read all of it.
const MAX_MESSAGES: usize = 100;
/// Of all its texts together, in bytes.
const MAX_TEXT: usize = 250_000;
/// Of a URI or a name below a file, in characters.
const MAX_SHOWN: usize = 200;
/// So many linked resources of a prompt are read at once.
const READERS: usize = 4;

/// The first field of the sheet.
pub const SHEET_ID: &str = "sheet-field";
pub const PROMPTS_ID: &str = "prompts";
/// The highlighted one.
pub const PROMPT_ID: &str = "prompt";

/// In the sheet and in the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetAction {
    /// "Add context".
    Open,
    Close,
    /// Lists its resources; starts it if necessary.
    ChooseServer(ServerId),
    Filter(String),
    /// Attach the resource with this URI and name.
    Attach(String, String),
    ChooseTemplate(usize),
    /// From the template to the lists.
    Back,
    /// Into the field with this index.
    Input(usize, String),
    /// Use this suggested value.
    Complete(String),
    /// Of the form.
    Submit,
    /// What the prompt gave.
    Insert,

    StepMenu(Direction),
    /// The row with this index, or Enter: the highlighted one, or send the text if
    /// there is none.
    PickRow(Option<usize>),
    CloseMenu,
}

/// What a server or the store is asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Resources(ServerId),
    Prompts(ServerId),
    /// Sends [`Fetched::CompleteDue`].
    CompleteLater,
    Complete(ServerId, Completion),
    Prompt(ServerId, String, Vec<(String, String)>),
    /// With the title for a session without one, and the attachments of the messages.
    Append(Option<String>, Vec<NewMessage>, Vec<Attachment>),
}

/// Of a server.
type Prompts = Result<Arc<Listed<Prompt>>, String>;

/// The errors are for the user.
#[derive(Debug, Clone)]
pub enum Fetched {
    Resources(Result<Arc<Resources>, String>),
    Prompts(ServerId, Prompts),
    /// [`COMPLETE_AFTER`] is over.
    CompleteDue,
    Completed(Vec<String>),
    Prompt(Result<Review, String>),
    Appended(Result<Vec<ChatMessage>, String>, Vec<Attachment>),
}

/// Covers the chat.
#[derive(Debug)]
pub enum Sheet {
    Context(Box<Context>),
    Prompt(Box<PromptForm>),
    Review(Review),
}

impl Sheet {
    /// The user would have to do something again.
    pub(super) fn is_unsaved(&self) -> bool {
        match self {
            Self::Context(context) => {
                let form = context.template.as_ref();
                form.is_some_and(|(_, form)| form.values().next().is_some())
            }
            Self::Prompt(prompt) => prompt.is_running() || prompt.form.values().next().is_some(),
            Self::Review(_) => true,
        }
    }
}

/// To choose a resource.
#[derive(Debug, Default)]
pub struct Context {
    /// Of the latest request for a list.
    number: u64,
    pub server: Option<ServerId>,
    /// Of the chosen server; `None` until they are there.
    pub listed: Option<Result<Arc<Resources>, String>>,
    pub filter: String,
    pub template: Option<(Template, Form)>,
}

#[derive(Debug)]
pub struct PromptForm {
    pub server: ServerId,
    pub prompt: Prompt,
    pub form: Form,
    /// The number of the request, while it runs.
    running: Option<u64>,
}

impl PromptForm {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

/// For the variables of a template or the arguments of a prompt.
#[derive(Debug)]
pub struct Form {
    of: Completed,
    pub fields: Vec<Field>,
    /// For the field with this index.
    pub suggested: Option<(usize, Vec<String>)>,
    /// The number of the latest request for suggestions, and for which field.
    asked: (u64, usize),
    pub error: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Field {
    /// As the server knows it.
    name: String,
    pub label: String,
    pub description: Option<String>,
    pub is_required: bool,
    pub value: String,
}

impl Form {
    fn new(of: Completed, fields: Vec<Field>) -> Self {
        Self {
            of,
            fields,
            suggested: None,
            asked: (0, 0),
            error: None,
        }
    }

    fn of_template(template: &Template) -> Result<Self, String> {
        let fields = template
            .variables
            .clone()?
            .into_iter()
            .map(|variable| Field {
                label: variable.name.clone(),
                name: variable.name,
                is_required: variable.is_required,
                ..Field::default()
            });
        let of = Completed::Template(template.uri.clone());
        Ok(Self::new(of, fields.collect()))
    }

    fn of_prompt(prompt: &Prompt) -> Self {
        let fields = prompt.arguments.iter().map(|argument| Field {
            name: argument.name.clone(),
            label: argument.shown_name().to_owned(),
            description: argument.description.clone(),
            is_required: argument.is_required,
            value: String::new(),
        });
        Self::new(Completed::Prompt(prompt.name.clone()), fields.collect())
    }

    pub fn is_complete(&self) -> bool {
        let is_missing = |field: &Field| field.is_required && field.value.trim().is_empty();
        !self.fields.iter().any(is_missing)
    }

    /// Those that are filled.
    fn values(&self) -> impl Iterator<Item = (&str, &str)> {
        let filled = self.fields.iter().filter(|field| !field.value.is_empty());
        filled.map(|field| (&*field.name, &*field.value))
    }

    /// False if there is no such field.
    fn input(&mut self, index: usize, value: String, number: u64) -> bool {
        let Some(field) = self.fields.get_mut(index) else {
            return false;
        };
        field.value = value;
        self.suggested = None;
        self.error = None;
        self.asked = (number, index);
        true
    }

    fn completion(&self) -> Option<Completion> {
        let (_, index) = self.asked;
        let field = self.fields.get(index)?;
        let earlier = self.fields[..index].iter();
        let earlier = earlier.filter(|field| !field.value.is_empty());
        Some(Completion {
            of: self.of.clone(),
            argument: field.name.clone(),
            value: field.value.clone(),
            earlier: earlier.map(|f| (f.name.clone(), f.value.clone())).collect(),
        })
    }

    fn completed(&mut self, mut values: Vec<String>) {
        let (_, index) = self.asked;
        let Some(field) = self.fields.get(index) else {
            return;
        };
        values.retain(|value| *value != field.value);
        values.truncate(MAX_SUGGESTED);
        self.suggested = (!values.is_empty()).then_some((index, values));
    }
}

/// What a prompt gave, to be read before it is used.
#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    pub server: ServerId,
    /// Of the prompt.
    pub name: String,
    pub messages: Vec<Reviewed>,
    /// What is missing.
    pub errors: Vec<String>,
    /// The number of the request that stores them.
    storing: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reviewed {
    /// Not [`Role::Tool`].
    pub role: Role,
    pub text: String,
    /// Stored, but no message has them yet.
    pub files: Vec<Attachment>,
}

impl Review {
    /// Goes into the composer, not into the session.
    pub fn is_for_composer(&self) -> bool {
        matches!(&self.messages[..], [only] if only.role == Role::User)
    }

    /// The model answers them.
    fn is_question(&self) -> bool {
        self.messages.last().is_some_and(|m| m.role == Role::User)
    }

    pub fn is_storing(&self) -> bool {
        self.storing.is_some()
    }

    pub fn files(&self) -> impl Iterator<Item = &Attachment> {
        self.messages.iter().flat_map(|message| &message.files)
    }

    /// As they are stored.
    pub(super) fn new_messages(&self) -> Vec<NewMessage> {
        let messages = self.messages.iter().map(|message| {
            let source = McpSource::McpPrompt {
                server_id: self.server.clone(),
                name: self.name.clone(),
            };
            let text = MessagePart::Text {
                text: message.text.clone(),
                source: Some(source),
            };
            let has_text = !message.text.trim().is_empty();
            NewMessage {
                parts: Vec::from_iter(has_text.then_some(text)),
                attachments: message.files.iter().map(|file| file.id).collect(),
                ..NewMessage::text(message.role, "")
            }
        });
        messages.collect()
    }

    fn title(&self) -> Option<String> {
        let mut questions = self.messages.iter().filter(|m| m.role == Role::User);
        questions.find_map(|message| derive_title(&message.text))
    }

    pub(super) fn discard(&self) -> Option<Effect> {
        discard_files(self.files())
    }
}

/// Prompts to choose from, while the text in the composer begins with "/".
#[derive(Debug)]
pub struct Menu {
    number: u64,
    /// May be too large.
    selected: usize,
    /// `None` until they are there.
    listed: HashMap<ServerId, Option<Prompts>>,
}

/// As it is shown.
#[derive(Debug, Default)]
pub struct MenuView {
    pub rows: Vec<Row>,
    pub selected: usize,
    pub notes: Vec<String>,
    is_loading: bool,
}

#[derive(Debug)]
pub enum Row {
    Prompt {
        server: ServerId,
        /// With that of the server.
        name: String,
        prompt: Prompt,
    },
    /// Starts it; the error is that of the last time.
    Start(ChatServer, Option<String>),
}

impl MenuView {
    fn new(menu: &Menu, servers: Vec<ChatServer>, text: &str) -> Self {
        let text = text.strip_prefix('/').unwrap_or(text).trim_end();
        let wanted = text.to_lowercase();
        let (mut view, mut starts) = (Self::default(), vec![]);
        for server in servers.into_iter().filter(|server| server.has_prompts) {
            match menu.listed.get(&server.id) {
                Some(Some(Ok(list))) => {
                    if list.is_cut {
                        let (count, name) = (list.items.len(), &server.name);
                        let note = format!("Only the first {count} prompts of {name} are listed.");
                        view.notes.push(note);
                    }
                    let matching = list.items.iter().filter_map(|prompt| {
                        let name = format!("{}:{}", server.slug, prompt.name);
                        matches(&wanted, [&name, prompt.shown_name()]).then(|| Row::Prompt {
                            server: server.id.clone(),
                            name,
                            prompt: prompt.clone(),
                        })
                    });
                    let room = MAX_ROWS - view.rows.len();
                    view.rows.extend(matching.take(room));
                }
                // With a space it is no longer the name of a prompt.
                None | Some(None | Some(Err(_))) if text.contains(char::is_whitespace) => {}
                Some(None) => {
                    view.is_loading = true;
                    view.notes
                        .push(format!("Loading the prompts of {}…", server.name));
                }
                Some(Some(Err(error))) => starts.push(Row::Start(server, Some(error.clone()))),
                None => starts.push(Row::Start(server, None)),
            }
        }
        view.rows.extend(starts);
        view.selected = menu.selected.min(view.rows.len().saturating_sub(1));
        view
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && !self.is_loading
    }
}

/// `wanted`: in lower case.
fn matches<'a>(wanted: &str, names: impl IntoIterator<Item = &'a str>) -> bool {
    let mut names = names.into_iter();
    wanted.is_empty() || names.any(|name| name.to_lowercase().contains(wanted))
}

impl Context {
    /// Those with the filter's text.
    pub fn resources<'a>(
        &'a self,
        all: &'a Resources,
    ) -> impl Iterator<Item = &'a Resource> + use<'a> {
        let wanted = self.filter.trim().to_lowercase();
        let resources = all.resources.items.iter();
        resources.filter(move |of| matches(&wanted, [&of.name, of.shown_name(), &of.uri]))
    }

    /// As above, with their indexes.
    pub fn templates<'a>(
        &'a self,
        all: &'a Resources,
    ) -> impl Iterator<Item = (usize, &'a Template)> + use<'a> {
        let wanted = self.filter.trim().to_lowercase();
        let templates = all.templates.items.iter().enumerate();
        templates.filter(move |(_, of)| matches(&wanted, [&of.name, of.shown_name(), &of.uri]))
    }
}

impl OpenChat {
    /// The form in the sheet, if it is not sent yet.
    fn form(&mut self) -> Option<(ServerId, &mut Form)> {
        match self.sheet.as_mut()? {
            Sheet::Context(context) => {
                let (_, form) = context.template.as_mut()?;
                Some((context.server.clone()?, form))
            }
            Sheet::Prompt(prompt) if prompt.running.is_none() => {
                Some((prompt.server.clone(), &mut prompt.form))
            }
            Sheet::Prompt(_) | Sheet::Review(_) => None,
        }
    }

    pub(super) fn runs_prompt(&self, number: u64) -> bool {
        matches!(&self.sheet, Some(Sheet::Prompt(prompt)) if prompt.running == Some(number))
    }

    /// The messages in it are being stored: that cannot be undone.
    fn is_storing(&self) -> bool {
        matches!(&self.sheet, Some(Sheet::Review(review)) if review.is_storing())
    }

    /// Nothing else shows what was in it.
    pub(super) fn drop_sheet(&mut self) -> Option<Effect> {
        match self.sheet.take()? {
            Sheet::Review(review) if !review.is_storing() => review.discard(),
            _ => None,
        }
    }

    /// The menu follows the text.
    pub(super) fn text_changed(&mut self) {
        let Some(menu) = &mut self.menu else {
            return;
        };
        menu.selected = 0;
        let text = self.composer.text();
        let text = text.trim_end_matches('\n');
        if !text.starts_with('/') || text.contains('\n') {
            self.menu = None;
        }
    }
}

impl Chat {
    pub(super) fn next_number(&mut self) -> u64 {
        self.requests += 1;
        self.requests
    }

    /// The servers the open chat uses.
    pub fn servers(&self, open: &OpenChat) -> Vec<ChatServer> {
        let chosen = open.tool_choice();
        chosen.map_or_default(|chosen| self.mcp.servers(chosen))
    }

    pub fn has_resources(&self, open: &OpenChat) -> bool {
        let chosen = open.tool_choice();
        chosen.is_some_and(|chosen| self.mcp.has_resources(chosen))
    }

    /// `None` while there is nothing to choose.
    pub fn menu(&self, open: &OpenChat) -> Option<MenuView> {
        let menu = open.menu.as_ref()?;
        let view = MenuView::new(menu, self.servers(open), &open.composer.text());
        (!view.is_empty()).then_some(view)
    }

    /// What [`Self::act`] does with the text in the composer.
    pub(super) fn edit(&mut self, action: text_editor::Action) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let was_empty = open.composer.is_empty();
        open.composer.perform(action);
        open.text_changed();
        if was_empty && open.composer.text().trim_end_matches('\n') == "/" {
            self.open_menu()
        } else {
            vec![]
        }
    }

    fn open_menu(&mut self) -> Vec<Effect> {
        let number = self.next_number();
        let Some(open) = &self.open else {
            return vec![];
        };
        let servers = self.servers(open);
        let mut menu = Menu {
            number,
            selected: 0,
            listed: HashMap::new(),
        };
        let session = open.id;
        let mut effects = vec![];
        for server in servers.into_iter().filter(|server| server.has_prompts) {
            // The others start only if the user wants it.
            if matches!(
                server.status,
                ServerStatus::Running | ServerStatus::Starting
            ) {
                menu.listed.insert(server.id.clone(), None);
                effects.push(Effect::Request(
                    session,
                    number,
                    Request::Prompts(server.id),
                ));
            }
        }
        if let Some(open) = &mut self.open {
            open.menu = Some(menu);
        }
        effects
    }

    pub(super) fn act_on_sheet(&mut self, action: SheetAction, settings: &Settings) -> Vec<Effect> {
        let number = self.next_number();
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let session = open.id;
        match action {
            SheetAction::Open => self.open_context(),
            SheetAction::Close => self.close_sheet(),
            SheetAction::ChooseServer(server) => {
                let Some(Sheet::Context(context)) = &mut open.sheet else {
                    return vec![];
                };
                **context = Context {
                    number,
                    server: Some(server.clone()),
                    ..Context::default()
                };
                vec![
                    Effect::Request(session, number, Request::Resources(server)),
                    Effect::FocusSheet,
                ]
            }
            SheetAction::Filter(text) => {
                if let Some(Sheet::Context(context)) = &mut open.sheet {
                    context.filter = text;
                }
                vec![]
            }
            SheetAction::Attach(uri, name) => self.attach_resource(uri, name),
            SheetAction::ChooseTemplate(index) => {
                if let Some(Sheet::Context(context)) = &mut open.sheet
                    && let Some(Ok(listed)) = &context.listed
                    && let Some(template) = listed.templates.items.get(index)
                    && let Ok(form) = Form::of_template(template)
                {
                    context.template = Some((template.clone(), form));
                }
                vec![Effect::FocusSheet]
            }
            SheetAction::Back => {
                if let Some(Sheet::Context(context)) = &mut open.sheet {
                    context.template = None;
                }
                vec![Effect::FocusSheet]
            }
            SheetAction::Input(index, value) => {
                let Some((_, form)) = open.form() else {
                    return vec![];
                };
                let is_known = form.input(index, value, number);
                let later = Effect::Request(session, number, Request::CompleteLater);
                Vec::from_iter(is_known.then_some(later))
            }
            SheetAction::Complete(value) => {
                if let Some((_, form)) = open.form()
                    && let Some((index, _)) = form.suggested
                {
                    form.input(index, value, number);
                }
                vec![]
            }
            SheetAction::Submit => self.submit(number),
            SheetAction::Insert => self.insert(number, settings),
            SheetAction::StepMenu(direction) => {
                let Some(MenuView { rows, selected, .. }) = self.menu_of_open() else {
                    return vec![];
                };
                let selected = match direction {
                    Direction::Previous => selected.saturating_sub(1),
                    Direction::Next => (selected + 1).min(rows.len().saturating_sub(1)),
                };
                if let Some(menu) = self.open.as_mut().and_then(|open| open.menu.as_mut()) {
                    menu.selected = selected;
                }
                vec![Effect::RevealPrompt]
            }
            SheetAction::PickRow(index) => self.pick_row(index, number, settings),
            SheetAction::CloseMenu => {
                open.menu = None;
                vec![]
            }
        }
    }

    fn menu_of_open(&self) -> Option<MenuView> {
        self.menu(self.open.as_ref()?)
    }

    /// Lists the resources of a server that runs; others start only when chosen.
    fn open_context(&mut self) -> Vec<Effect> {
        let Some(open) = &self.open else {
            return vec![];
        };
        if open.sheet.is_some() {
            return vec![];
        }
        let mut servers = self.servers(open).into_iter();
        let running =
            servers.find(|server| server.has_resources && server.status == ServerStatus::Running);
        let context = Context {
            number: self.next_number(),
            server: running.map(|server| server.id),
            ..Context::default()
        };
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let request = context
            .server
            .clone()
            .map(|server| Effect::Request(open.id, context.number, Request::Resources(server)));
        open.menu = None;
        open.sheet = Some(Sheet::Context(Box::new(context)));
        request.into_iter().chain([Effect::FocusSheet]).collect()
    }

    pub(super) fn close_sheet(&mut self) -> Vec<Effect> {
        let Some(open) = self.open.as_mut().filter(|open| !open.is_storing()) else {
            return vec![];
        };
        let discarded = open.drop_sheet();
        discarded.into_iter().chain([self.focus()]).collect()
    }

    /// Reads it from the server chosen in the sheet, which closes.
    fn attach_resource(&mut self, uri: String, name: String) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let Some(Sheet::Context(context)) = &open.sheet else {
            return vec![];
        };
        let Some(server) = &context.server else {
            return vec![];
        };
        let source = Source::Resource {
            server: server.clone(),
            uri,
            name,
        };
        let session = open.id;
        open.sheet = None;
        let mut effects = self.attach(session, vec![source]);
        effects.push(Effect::FocusComposer);
        effects
    }

    fn submit(&mut self, number: u64) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let session = open.id;
        match open.form() {
            Some((_, form)) if form.is_complete() => {}
            _ => return vec![],
        }
        match &mut open.sheet {
            Some(Sheet::Context(context)) => {
                let Some((template, form)) = &mut context.template else {
                    return vec![];
                };
                match template.expanded(form.values()) {
                    Ok(uri) => {
                        let name = template.name.clone();
                        self.attach_resource(uri, name)
                    }
                    Err(error) => {
                        form.error = Some(error);
                        vec![]
                    }
                }
            }
            Some(Sheet::Prompt(prompt)) => {
                prompt.running = Some(number);
                prompt.form.error = None;
                prompt.form.suggested = None;
                let values = prompt.form.values();
                let values = values.map(|(name, value)| (name.to_owned(), value.to_owned()));
                let (server, name) = (prompt.server.clone(), prompt.prompt.name.clone());
                let request = Request::Prompt(server, name, values.collect());
                vec![Effect::Request(session, number, request)]
            }
            _ => vec![],
        }
    }

    fn pick_row(&mut self, index: Option<usize>, number: u64, settings: &Settings) -> Vec<Effect> {
        let Some(mut menu) = self.menu_of_open() else {
            // Enter in a text that only begins with "/".
            return self.send(settings);
        };
        let index = index.unwrap_or(menu.selected);
        if index >= menu.rows.len() {
            return vec![];
        }
        let row = menu.rows.swap_remove(index);
        let Some(open) = &mut self.open else {
            return vec![];
        };
        match row {
            Row::Start(server, _) => {
                let Some(menu) = &mut open.menu else {
                    return vec![];
                };
                menu.listed.insert(server.id.clone(), None);
                let request = Request::Prompts(server.id);
                // The button took the focus.
                vec![
                    Effect::Request(open.id, menu.number, request),
                    Effect::FocusComposer,
                ]
            }
            Row::Prompt { server, prompt, .. } => {
                open.menu = None;
                open.composer = text_editor::Content::new();
                let form = Form::of_prompt(&prompt);
                let asks = !form.fields.is_empty();
                open.sheet = Some(Sheet::Prompt(Box::new(PromptForm {
                    server,
                    prompt,
                    form,
                    running: None,
                })));
                let mut effects = vec![Effect::FocusSheet];
                if !asks {
                    effects.extend(self.submit(number));
                }
                effects
            }
        }
    }

    /// Whether what the prompt gave can be used now.
    pub fn can_insert(&self, open: &OpenChat, review: &Review, settings: &Settings) -> bool {
        if review.is_storing() || review.messages.is_empty() {
            return false;
        }
        if review.is_for_composer() {
            return true;
        }
        let is_ready = match open.readiness(settings) {
            Readiness::Ready => true,
            Readiness::Loading => false,
            Readiness::NoEndpoint | Readiness::NoModel => !review.is_question(),
        };
        is_ready && !self.is_replying(open.id)
    }

    fn insert(&mut self, number: u64, settings: &Settings) -> Vec<Effect> {
        let Some(open) = &self.open else {
            return vec![];
        };
        let session = open.id;
        match &open.sheet {
            Some(Sheet::Review(review)) if self.can_insert(open, review, settings) => {}
            _ => return vec![],
        }
        let is_first = open.is_untitled();
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let Some(Sheet::Review(mut review)) = open.sheet.take() else {
            return vec![];
        };
        let title = is_first.then(|| review.title()).flatten();
        if review.is_for_composer() {
            return self.insert_into_composer(review);
        }
        if review.is_question() {
            let turn = Turn {
                title,
                sent: Some(Sent::Prompt(review)),
                ..Turn::default()
            };
            return self.start_turn(settings, turn);
        }
        let files = review.files().cloned().collect();
        let request = Request::Append(title, review.new_messages(), files);
        review.storing = Some(number);
        open.sheet = Some(Sheet::Review(review));
        vec![Effect::Request(session, number, request)]
    }

    /// It has one message.
    fn insert_into_composer(&mut self, review: Review) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let session = open.id;
        let mut files = vec![];
        for message in review.messages {
            open.paste(message.text);
            files.extend(message.files);
        }
        let composing = self.composing(session);
        let unused = composing.and_then(|mut composing| composing.add(files));
        unused.into_iter().chain([Effect::FocusComposer]).collect()
    }

    pub(super) fn fetched(
        &mut self,
        session: SessionId,
        number: u64,
        fetched: Fetched,
    ) -> Vec<Effect> {
        let Some(open) = self.open_as(session) else {
            return match fetched {
                Fetched::Prompt(Ok(review)) => Vec::from_iter(review.discard()),
                Fetched::Appended(Ok(_), _) => vec![Effect::Changed(session)],
                Fetched::Appended(Err(_), files) => Vec::from_iter(discard_files(&files)),
                _ => vec![],
            };
        };
        match fetched {
            Fetched::Resources(result) => {
                if let Some(Sheet::Context(context)) = &mut open.sheet
                    && context.number == number
                {
                    context.listed = Some(result);
                }
                vec![]
            }
            Fetched::Prompts(server, result) => {
                if let Some(menu) = open.menu.as_mut().filter(|menu| menu.number == number) {
                    menu.listed.insert(server, Some(result));
                }
                vec![]
            }
            Fetched::CompleteDue => {
                let form = open.form().filter(|(_, form)| form.asked.0 == number);
                let request = form
                    .and_then(|(server, form)| Some(Request::Complete(server, form.completion()?)));
                let request = request.map(|request| Effect::Request(session, number, request));
                Vec::from_iter(request)
            }
            Fetched::Completed(values) => {
                if let Some((_, form)) = open.form().filter(|(_, form)| form.asked.0 == number) {
                    form.completed(values);
                }
                vec![]
            }
            Fetched::Prompt(result) => {
                let prompt = match &mut open.sheet {
                    Some(Sheet::Prompt(prompt)) if prompt.running == Some(number) => prompt,
                    _ => return Vec::from_iter(result.ok().and_then(|review| review.discard())),
                };
                prompt.running = None;
                match result {
                    Ok(review) => open.sheet = Some(Sheet::Review(review)),
                    Err(error) => prompt.form.error = Some(error),
                }
                vec![Effect::FocusSheet]
            }
            Fetched::Appended(result, files) => self.appended(number, result, files),
        }
    }

    fn appended(
        &mut self,
        number: u64,
        result: Result<Vec<ChatMessage>, String>,
        files: Vec<Attachment>,
    ) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        let review = match &mut open.sheet {
            Some(Sheet::Review(review)) if review.storing == Some(number) => Some(review),
            _ => None,
        };
        let messages = match (result, review) {
            (Ok(messages), review) => {
                if review.is_some() {
                    open.sheet = None;
                }
                messages
            }
            (Err(error), Some(review)) => {
                review.storing = None;
                review.errors = vec![error];
                return vec![];
            }
            (Err(error), None) => {
                open.error = Some(error);
                return Vec::from_iter(discard_files(&files));
            }
        };
        let mut effects = vec![Effect::Changed(open.id)];
        // Otherwise they are among those being loaded.
        if open.settings.is_some() {
            for message in messages {
                open.add(message);
            }
            effects.extend(open.add_files(files));
            effects.extend(open.follow());
        }
        effects.push(self.focus());
        effects
    }
}

impl Request {
    pub async fn perform(self, session: SessionId, store: Store, mcp: Mcp) -> Fetched {
        match self {
            Self::Resources(server) => Fetched::Resources(mcp.resources(&server).await),
            Self::Prompts(server) => {
                let prompts = mcp.prompts(&server).await;
                Fetched::Prompts(server, prompts)
            }
            Self::CompleteLater => {
                tokio::time::sleep(COMPLETE_AFTER).await;
                Fetched::CompleteDue
            }
            Self::Complete(server, what) => {
                // It is only a help.
                let values = mcp.complete(&server, what).await;
                Fetched::Completed(values.unwrap_or_else(|error| {
                    tracing::debug!(target: "mcp", %error, "no suggestions");
                    vec![]
                }))
            }
            Self::Prompt(server, name, arguments) => {
                Fetched::Prompt(run_prompt(server, name, arguments, &store, &mcp).await)
            }
            Self::Append(title, messages, files) => {
                let added = store.append_messages(session, title, messages).await;
                let added =
                    added.map_err(|error| format!("The messages could not be stored: {error}"));
                Fetched::Appended(added, files)
            }
        }
    }
}

/// Files are stored, and what is linked is read, so that the user sees what will be
/// sent.
async fn run_prompt(
    server: ServerId,
    name: String,
    arguments: Vec<(String, String)>,
    store: &Store,
    mcp: &Mcp,
) -> Result<Review, String> {
    let given = mcp.prompt(&server, name.clone(), arguments).await?;
    check_size(&given)?;
    let reviewed = given
        .into_iter()
        .map(|message| reviewed(&server, message, store, mcp));
    let reviewed: Vec<_> = stream::iter(reviewed).buffered(READERS).collect().await;
    let (mut messages, errors): (Vec<_>, Vec<_>) = reviewed.into_iter().unzip();
    let errors = errors.concat();
    // Providers refuse messages without content.
    messages.retain(|message| !message.text.trim().is_empty() || !message.files.is_empty());
    if messages.is_empty() {
        let is_known = !errors.is_empty();
        let reason = is_known.then(|| errors.join("\n"));
        return Err(reason.unwrap_or_else(|| "The prompt is empty.".into()));
    }
    Ok(Review {
        server,
        name,
        messages,
        errors,
        storing: None,
    })
}

/// The server may send anything.
fn check_size(given: &[PromptMessage]) -> Result<(), String> {
    if given.len() > MAX_MESSAGES {
        return Err(format!("The prompt has more than {MAX_MESSAGES} messages."));
    }
    let texts = given.iter().map(|message| match &message.content {
        PromptContent::Text(text) => text.len(),
        PromptContent::Item(_) | PromptContent::Link(_) => 0,
    });
    if texts.sum::<usize>() > MAX_TEXT {
        let max = MAX_TEXT / 1000;
        return Err(format!("The prompt has more than {max} KB of text."));
    }
    Ok(())
}

/// With what is missing.
async fn reviewed(
    server: &ServerId,
    message: PromptMessage,
    store: &Store,
    mcp: &Mcp,
) -> (Reviewed, Vec<String>) {
    let (mut text, mut files, mut errors) = (String::new(), vec![], vec![]);
    let stored = match message.content {
        PromptContent::Text(given) => {
            text = given;
            vec![]
        }
        PromptContent::Item(item) => vec![ingest(store, item).await],
        PromptContent::Link(link) => {
            read_and_ingest(store, mcp, server, link.uri, &link.name).await
        }
    };
    for file in stored {
        match file {
            Ok(file) => match no_room(files.len(), files.iter(), &file) {
                None => files.push(file),
                Some(error) => {
                    errors.push(error);
                    // If it fails, it is removed at a later start.
                    let _ = store.discard_attachments(vec![file.id]).await;
                }
            },
            Err(error) => errors.push(error),
        }
    }
    let role = message.role;
    (Reviewed { role, text, files }, errors)
}

/// How a server and its resource or prompt are named below a file.
pub fn source_text(source: &McpSource, settings: &Settings) -> String {
    let what = match source {
        McpSource::McpResource { uri, .. } => uri,
        McpSource::McpPrompt { name, .. } => name,
    };
    with_server(source.server(), what, settings)
}

/// The server may be gone.
pub fn with_server(id: &ServerId, what: &str, settings: &Settings) -> String {
    let server = match settings.mcp_server(id) {
        Some(server) => server.name.clone(),
        None => format!("{} (removed)", id.as_str()),
    };
    format!("{server} · {}", shortened(what, MAX_SHOWN))
}
