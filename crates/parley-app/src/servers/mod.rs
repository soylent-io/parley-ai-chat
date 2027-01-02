//! Settings → MCP Servers, and the question before the command of a server runs.
//!
//! [`Servers::update`] changes the settings and returns [`Effect`]s;
//! [`Servers::perform`] runs them. The servers themselves run in [`parley_mcp::Mcp`].

pub mod form;
pub mod import;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::BoxFuture;
use futures::{FutureExt, StreamExt, stream};
use iced::{Task, window};
use parley_core::Redacted;
use parley_core::clock::{Clock, UnixMillis};
use parley_core::mcp::{McpServer, SamplingPolicy, ServerId, ToolCache, Transport};
use parley_core::settings::Settings;
use parley_core::store::{Store, StoreError};
use parley_core::text::visible_line;
use parley_core::tools::Approval;
use parley_mcp::{Event, Mcp, Secrets, ServerStatus};
use parley_platform::opener::Opener;

use crate::chat::is_too_early;
use crate::services::{Services, open_in_background};
use crate::ui::confirm::{Choice, DialogKey};
use form::{Form, FormMessage, SecretChange};
use import::{Import, ImportMessage};

#[derive(Debug, Clone)]
pub enum Message {
    Add,
    Import,
    Edit(ServerId),
    Remove(ServerId),
    ConfirmRemove,
    CancelRemove,
    Enable(ServerId, bool),
    /// Connect and list the tools.
    Test(ServerId),
    Restart(ServerId),
    /// In the browser.
    SignIn(ServerId, Place),
    /// With a place, only one that was started there.
    CancelSignIn(ServerId, Option<Place>),
    SignOut(ServerId),
    /// The address of the page that is open in the browser.
    CopySignInPage(ServerId),
    /// Show this below the server or hide it.
    Show(ServerId, Details),
    /// Tools by the server's names.
    EnableTool(ServerId, String, bool),
    AlwaysAllow(ServerId, String, bool),
    /// All tools the server has now.
    AllowAll(ServerId, bool),
    /// The server uses models without asking.
    AllowSampling(ServerId),
    Form(FormMessage),
    ImportPage(ImportMessage),
    /// Run the command of the question, or do not.
    Answer(bool),

    // Results of effects
    Registry(Event),
    /// What to show of the check with this number; `None`: nothing.
    Checked(ServerId, u64, Option<Result<String, String>>),
    /// The sign-in with this number waits for the browser with this page.
    SignInOpened(ServerId, u64, String),
    SignInEnded(ServerId, u64, Result<(), String>),
    /// The secrets of the page that was open as this number.
    Stored(u64, Result<(), String>),
    /// Something that is not tied to a page failed.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// The store is open: read what the servers offered last, start those that
    /// start with the app and report their events.
    Launch,
    Test(ServerId, u64),
    Restart(ServerId, u64),
    SignIn(ServerId, u64),
    /// Performed by the app.
    SignInEnded(SignInEnd),
    SignOut(ServerId),
    /// Of a server that is removed or changed, with its name.
    ForgetSignIn(ServerId, String),
    /// To show who is signed in.
    LoadSignIns,
    Copy(String),
    /// Of the edited server.
    ChangeSecrets(u64, ServerId, SecretChange),
    /// Of imported servers.
    StoreSecrets(u64, Vec<(ServerId, Secrets)>),
    /// With the name of a server that had some.
    DeleteSecrets(ServerId, Option<String>),
    SaveTools(ServerId, Arc<ToolCache>),
    ForgetTools(ServerId),
    PickFile,
}

/// Where a sign-in was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Settings,
    /// On the card of a call.
    Chat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInEnd {
    pub server: ServerId,
    pub place: Place,
    /// Else it failed or was cancelled.
    pub is_signed_in: bool,
    /// Why it failed.
    pub error: Option<String>,
}

/// A sign-in that waits for the browser.
#[derive(Debug)]
struct SignIn {
    number: u64,
    place: Place,
    /// Dropping it gives up.
    work: Option<iced::task::Handle>,
    url: Option<String>,
}

/// What the section shows.
pub enum Page {
    List,
    Form(Box<Form>),
    Import(Box<Import>),
}

/// Below a server of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Details {
    Tools,
    Log,
}

/// A test or a restart.
#[derive(Debug)]
struct Check {
    number: u64,
    /// Dropping it gives up.
    work: Option<iced::task::Handle>,
    /// What was found, or the error.
    result: Option<Result<String, String>>,
}

/// Whether the command of this server may run.
#[derive(Debug)]
pub struct Question {
    pub server: McpServer,
    identity: String,
    /// Asked in the Settings window, not in the main one.
    pub in_settings: bool,
    /// The button the keyboard presses; none at first, as the user may be typing.
    pub focused: Option<Choice>,
    since: UnixMillis,
}

pub struct Servers {
    services: Services,
    clock: Arc<dyn Clock>,
    pub page: Page,
    /// Something outside of a page failed.
    pub error: Option<String>,
    /// The user is asked whether to remove it.
    pub removing: Option<ServerId>,
    pub shown: Option<(ServerId, Details)>,
    checks: HashMap<ServerId, Check>,
    sign_ins: HashMap<ServerId, SignIn>,
    /// The latest check or sign-in.
    check: u64,
    question: Option<Question>,
    /// Identifies what the page does; a late result has another number.
    operation: u64,
    /// The servers before a change whose secrets are being stored: what to go back
    /// to if that fails.
    before: Vec<(ServerId, Option<McpServer>)>,
}

impl Servers {
    pub fn new(services: Services, clock: Arc<dyn Clock>, settings: &Settings) -> Self {
        services.mcp.configure(&settings.mcp_servers);
        Self {
            services,
            clock,
            page: Page::List,
            error: None,
            removing: None,
            shown: None,
            checks: HashMap::new(),
            sign_ins: HashMap::new(),
            check: 0,
            question: None,
            operation: 0,
            before: vec![],
        }
    }

    pub fn mcp(&self) -> &Mcp {
        &self.services.mcp
    }

    pub fn is_checking(&self, id: &ServerId) -> bool {
        self.checks.get(id).is_some_and(|c| c.result.is_none())
    }

    pub fn is_signing_in(&self, id: &ServerId) -> bool {
        self.sign_ins.contains_key(id)
    }

    /// For a sign-in to any server.
    pub fn waits_for_browser(&self) -> bool {
        !self.sign_ins.is_empty()
    }

    /// The page that is open in the browser.
    pub fn sign_in_page(&self, id: &ServerId) -> Option<&str> {
        self.sign_ins.get(id)?.url.as_deref()
    }

    /// Of the last test, restart or sign-in.
    pub fn check_result(&self, id: &ServerId) -> Option<&Result<String, String>> {
        self.checks.get(id)?.result.as_ref()
    }

    pub fn question(&self) -> Option<&Question> {
        self.question.as_ref()
    }

    /// The question can be seen from now on.
    pub fn question_shown(&mut self) {
        if let Some(question) = &mut self.question {
            question.since = self.clock.now();
            question.focused = None;
        }
    }

    /// A form is open.
    pub fn is_editing(&self) -> bool {
        !matches!(self.page, Page::List)
    }

    /// Nobody sees the results of its tests.
    pub fn settings_closed(&mut self) {
        self.checks.retain(|_, check| check.result.is_some());
    }

    /// Quit: results could no longer be saved.
    pub fn stop(&mut self) {
        self.checks.clear();
        self.sign_ins.clear();
        self.question = None;
        self.operation += 1;
    }

    /// Returns also whether `settings` changed; the caller saves them then.
    pub fn update(&mut self, message: Message, settings: &mut Settings) -> (Vec<Effect>, bool) {
        let before = settings.mcp_servers.clone();
        let effects = self.handle(message, settings);
        let has_changed = before != settings.mcp_servers;
        if has_changed {
            self.services.mcp.configure(&settings.mcp_servers);
        }
        self.look_for_question();
        (effects, has_changed)
    }

    fn handle(&mut self, message: Message, settings: &mut Settings) -> Vec<Effect> {
        match message {
            Message::Add => self.open(Page::Form(Box::new(Form::new()))),
            Message::Import => self.open(Page::Import(Box::default())),
            Message::Edit(id) => {
                if let Some(server) = settings.mcp_server(&id) {
                    self.open(Page::Form(Box::new(Form::of(server))));
                }
            }
            Message::Remove(id) => self.removing = Some(id),
            Message::CancelRemove => self.removing = None,
            Message::ConfirmRemove => return self.remove(settings),
            Message::Enable(id, enabled) => {
                self.checks.remove(&id);
                if let Some(server) = settings.mcp_server_mut(&id) {
                    server.enabled = enabled;
                }
            }
            Message::Test(id) if !self.is_checking(&id) => {
                return vec![Effect::Test(id.clone(), self.start_check(id))];
            }
            Message::Restart(id) if !self.is_checking(&id) => {
                return vec![Effect::Restart(id.clone(), self.start_check(id))];
            }
            Message::SignIn(id, place) if !self.is_signing_in(&id) => {
                self.checks.remove(&id);
                self.check += 1;
                let sign_in = SignIn {
                    number: self.check,
                    place,
                    work: None,
                    url: None,
                };
                self.sign_ins.insert(id.clone(), sign_in);
                return vec![Effect::SignIn(id, self.check)];
            }
            Message::CancelSignIn(id, place) => return self.cancel_sign_in(&id, place),
            Message::SignInOpened(id, number, url) => {
                let sign_in = self.sign_ins.get_mut(&id);
                if let Some(sign_in) = sign_in.filter(|s| s.number == number) {
                    sign_in.url = Some(url);
                }
            }
            Message::SignInEnded(id, number, result) => {
                return self.sign_in_ended(&id, number, result);
            }
            Message::SignOut(id) => {
                self.checks.remove(&id);
                let mut effects = self.cancel_sign_in(&id, None);
                effects.push(Effect::SignOut(id));
                return effects;
            }
            Message::CopySignInPage(id) => {
                let page = self.sign_in_page(&id).map(str::to_owned);
                return page.map(Effect::Copy).into_iter().collect();
            }
            Message::Show(id, details) => {
                let shown = Some((id, details));
                self.shown = if self.shown == shown { None } else { shown };
            }
            Message::EnableTool(id, tool, enabled) => {
                if let Some(server) = settings.mcp_server_mut(&id) {
                    server.enable_tool(&tool, enabled);
                }
            }
            Message::AlwaysAllow(id, tool, allowed) => {
                if let Some(server) = settings.mcp_server_mut(&id) {
                    server.set_approval(&tool, approval(allowed));
                }
            }
            Message::AllowSampling(id) => {
                if let Some(server) = settings.mcp_server_mut(&id) {
                    server.sampling = SamplingPolicy::AlwaysAllow;
                }
            }
            Message::AllowAll(id, allowed) => {
                let cache = self.services.mcp.cache(&id);
                if let Some((server, cache)) = settings.mcp_server_mut(&id).zip(cache) {
                    for tool in &cache.tools {
                        server.set_approval(&tool.name, approval(allowed));
                    }
                }
            }
            Message::Form(message) => return self.update_form(message, settings),
            Message::ImportPage(message) => return self.update_import(message, settings),
            Message::Answer(run) => self.answer(run, settings),
            Message::Registry(event) => return Self::on_event(event, settings),
            Message::Checked(id, number, result) => self.checked(&id, number, result),
            Message::Stored(operation, result) if operation == self.operation => {
                return self.stored(result, settings);
            }
            Message::Test(_) | Message::Restart(_) | Message::SignIn(..) | Message::Stored(..) => {}
            Message::Failed(error) => self.error = Some(error),
        }
        vec![]
    }

    fn open(&mut self, page: Page) {
        self.page = page;
        self.error = None;
        self.removing = None;
        self.operation += 1;
    }

    fn start_check(&mut self, id: ServerId) -> u64 {
        self.check += 1;
        let check = Check {
            number: self.check,
            work: None,
            result: None,
        };
        self.checks.insert(id, check);
        self.check
    }

    fn checked(&mut self, id: &ServerId, number: u64, result: Option<Result<String, String>>) {
        let Some(check) = self.checks.get_mut(id).filter(|c| c.number == number) else {
            return;
        };
        match result {
            // The status says it.
            Some(Err(_)) if self.services.mcp.status(id) == ServerStatus::SignInRequired => {
                self.checks.remove(id);
            }
            Some(result) => check.result = Some(result),
            None => {
                self.checks.remove(id);
            }
        }
    }

    fn sign_in_ended(
        &mut self,
        id: &ServerId,
        number: u64,
        result: Result<(), String>,
    ) -> Vec<Effect> {
        let is_latest = |sign_in: &SignIn| sign_in.number == number;
        if !self.sign_ins.get(id).is_some_and(is_latest) {
            return vec![];
        }
        let is_signed_in = result.is_ok();
        let error = result.err();
        if let Some(error) = error.clone() {
            let check = Check {
                number,
                work: None,
                result: Some(Err(error)),
            };
            self.checks.insert(id.clone(), check);
        }
        self.end_sign_in(id, is_signed_in, error)
    }

    /// `place`: only if it was started there.
    fn cancel_sign_in(&mut self, id: &ServerId, place: Option<Place>) -> Vec<Effect> {
        let started = self.sign_ins.get(id).map(|sign_in| sign_in.place);
        if place.is_some() && place != started {
            return vec![];
        }
        self.end_sign_in(id, false, None)
    }

    /// Stops waiting, if it still does.
    fn end_sign_in(
        &mut self,
        id: &ServerId,
        is_signed_in: bool,
        error: Option<String>,
    ) -> Vec<Effect> {
        let ended = self.sign_ins.remove(id).map(|sign_in| {
            Effect::SignInEnded(SignInEnd {
                server: id.clone(),
                place: sign_in.place,
                is_signed_in,
                error,
            })
        });
        Vec::from_iter(ended)
    }

    fn remove(&mut self, settings: &mut Settings) -> Vec<Effect> {
        let removed = self.removing.take();
        let servers = &mut settings.mcp_servers;
        let index = servers.iter().position(|s| Some(&s.id) == removed.as_ref());
        let Some(server) = index.map(|index| servers.remove(index)) else {
            return vec![];
        };
        self.checks.remove(&server.id);
        self.error = None;
        let had_secrets = !server.secret_names().is_empty();
        let mut effects = self.cancel_sign_in(&server.id, None);
        if server.sign_in_url().is_some() {
            effects.push(Effect::ForgetSignIn(server.id.clone(), server.name.clone()));
        }
        // Also if it has none: a deletion may have failed.
        effects.extend([
            Effect::DeleteSecrets(server.id.clone(), had_secrets.then_some(server.name)),
            Effect::ForgetTools(server.id),
        ]);
        effects
    }

    fn update_form(&mut self, message: FormMessage, settings: &mut Settings) -> Vec<Effect> {
        let Page::Form(form) = &mut self.page else {
            return vec![];
        };
        if form.is_saving {
            return vec![];
        }
        match message {
            FormMessage::Cancel => {
                self.open(Page::List);
                vec![]
            }
            FormMessage::Save => {
                let (server, change) = match form.validated(settings) {
                    Ok(valid) => valid,
                    Err(error) => {
                        form.error = Some(error);
                        return vec![];
                    }
                };
                let id = server.id.clone();
                let before = settings.mcp_server(&id).cloned();
                let old = before.as_ref().map_or_default(McpServer::secret_names);
                let is_same = change.typed.is_empty()
                    && change.kept.len() == old.len()
                    && change.kept.iter().all(|(new, old)| new == old);
                if before
                    .as_ref()
                    .is_some_and(|b| b.transport != server.transport)
                {
                    self.checks.remove(&id);
                }
                // First: a quit must not leave secrets without their server.
                match settings.mcp_server_mut(&id) {
                    Some(saved) => *saved = server,
                    None => settings.mcp_servers.push(server),
                }
                if is_same {
                    self.open(Page::List);
                    return self.forget_sign_ins(vec![(id, before)], settings);
                }
                form.is_saving = true;
                self.before = vec![(id.clone(), before)];
                self.operation += 1;
                vec![Effect::ChangeSecrets(self.operation, id, change)]
            }
            message => {
                if let FormMessage::SamplingEndpoint(chosen) = &message
                    && *chosen != form.sampling_endpoint
                {
                    let endpoint = chosen.as_ref().and_then(|id| settings.endpoint(id));
                    let model = endpoint.and_then(|endpoint| endpoint.default_model.clone());
                    form.sampling_model = model.unwrap_or_default();
                }
                form.edit(message);
                vec![]
            }
        }
    }

    fn update_import(&mut self, message: ImportMessage, settings: &mut Settings) -> Vec<Effect> {
        let Page::Import(import) = &mut self.page else {
            return vec![];
        };
        if import.is_saving {
            return vec![];
        }
        match message {
            ImportMessage::Edit(action) => {
                import.text.perform(action.into_inner());
                import.error = None;
            }
            ImportMessage::PickFile => return vec![Effect::PickFile],
            ImportMessage::FileRead(Ok(None)) => {}
            ImportMessage::FileRead(Ok(Some(text))) => {
                import.text = iced::widget::text_editor::Content::with_text(text.expose());
                import.read(settings);
            }
            ImportMessage::FileRead(Err(error)) => import.error = Some(error),
            ImportMessage::Preview => import.read(settings),
            ImportMessage::Choose(index, chosen) => import.choose(index, chosen),
            ImportMessage::Back => {
                import.entries = None;
                import.error = None;
            }
            ImportMessage::Cancel => self.open(Page::List),
            ImportMessage::Add => {
                let secrets = import.add(settings);
                if secrets.is_empty() {
                    self.open(Page::List);
                    return vec![];
                }
                import.is_saving = true;
                self.before = secrets.iter().map(|(id, _)| (id.clone(), None)).collect();
                self.operation += 1;
                return vec![Effect::StoreSecrets(self.operation, secrets)];
            }
        }
        vec![]
    }

    /// Those of servers that are reached elsewhere now, or as another client.
    fn forget_sign_ins(
        &mut self,
        before: Vec<(ServerId, Option<McpServer>)>,
        settings: &Settings,
    ) -> Vec<Effect> {
        let mut effects = vec![];
        for (id, before) in before {
            let Some((before, now)) = before.zip(settings.mcp_server(&id)) else {
                continue;
            };
            let target = sign_in_target(&before);
            if before.transport != now.transport {
                effects.extend(self.cancel_sign_in(&id, None));
            }
            if target.is_some() && target != sign_in_target(now) {
                effects.push(Effect::ForgetSignIn(id, now.name.clone()));
            }
        }
        effects
    }

    fn stored(&mut self, result: Result<(), String>, settings: &mut Settings) -> Vec<Effect> {
        let before = std::mem::take(&mut self.before);
        let Err(error) = result else {
            self.open(Page::List);
            return self.forget_sign_ins(before, settings);
        };
        for (id, before) in before {
            match (before, settings.mcp_server_mut(&id)) {
                (Some(before), Some(server)) => *server = before,
                (None, _) => settings.mcp_servers.retain(|server| server.id != id),
                // Removed in the meantime.
                (Some(_), None) => {}
            }
        }
        match &mut self.page {
            Page::Form(form) => {
                form.is_saving = false;
                form.error = Some(error);
            }
            // Those without secrets were added.
            Page::Import(_) => {
                self.open(Page::List);
                self.error = Some(format!("Servers with secrets were not added. {error}"));
            }
            Page::List => self.error = Some(error),
        }
        vec![]
    }

    fn on_event(event: Event, settings: &mut Settings) -> Vec<Effect> {
        match event {
            // The app passes on what servers ask for.
            Event::Changed | Event::Output(_) | Event::Input(_) | Event::InputClosed { .. } => {
                vec![]
            }
            // It may have been removed in the meantime.
            Event::Tools(id, _) if settings.mcp_server(&id).is_none() => vec![],
            Event::Tools(id, cache) => vec![Effect::SaveTools(id, cache)],
            Event::Approval {
                server,
                identity,
                tool,
                approval,
            } => {
                let server = settings.mcp_server_mut(&server);
                if let Some(server) = server.filter(|server| server.identity() == identity) {
                    server.set_approval(&tool, approval);
                }
                vec![]
            }
        }
    }

    /// The one that is asked stays as long as something waits for it.
    fn look_for_question(&mut self) {
        let pending = self.services.mcp.pending();
        let current = self.question.as_ref();
        let current = current.and_then(|q| pending.iter().position(|p| p.server.id == q.server.id));
        let next = pending.into_iter().nth(current.unwrap_or(0));
        self.question = next.map(|next| {
            let identity = next.server.identity();
            let known = self.question.take().filter(|question| {
                question.identity == identity
                    && question.server.id == next.server.id
                    && question.in_settings == next.in_settings
            });
            known.unwrap_or_else(|| Question {
                server: next.server,
                identity,
                in_settings: next.in_settings,
                focused: None,
                since: self.clock.now(),
            })
        });
    }

    /// What the question is about, to notice another one.
    pub fn asks(&self) -> Option<(&ServerId, &str, bool)> {
        let question = self.question.as_ref()?;
        let id = &question.server.id;
        Some((id, &question.identity, question.in_settings))
    }

    /// The answer, if the key gives one.
    pub fn on_key(&mut self, key: DialogKey) -> Option<Message> {
        let question = self.question.as_mut()?;
        match key {
            DialogKey::Switch => {
                let other = question.focused.map_or(Choice::Cancel, Choice::other);
                question.focused = Some(other);
                None
            }
            DialogKey::Press => Some(Message::Answer(question.focused? == Choice::Confirm)),
        }
    }

    fn answer(&mut self, run: bool, settings: &mut Settings) {
        let Some(question) = &self.question else {
            return;
        };
        // It was meant for what was there before.
        if is_too_early(self.clock.now(), question.since) {
            return;
        }
        let (id, identity) = (&question.server.id, &question.identity);
        if self.services.mcp.answer(id, identity, run)
            && run
            && let Some(server) = settings.mcp_server_mut(id)
        {
            server.approved_command = Some(identity.clone());
        }
    }

    /// `window`: where a file dialog belongs to.
    pub fn perform(
        &mut self,
        effect: Effect,
        store: Option<&Store>,
        window: Option<window::Id>,
    ) -> Task<Message> {
        let services = self.services.clone();
        let mcp = services.mcp.clone();
        match effect {
            Effect::Launch => {
                let events = services.take_mcp_events();
                let events = events.map(|mut events| {
                    let events = stream::poll_fn(move |context| events.poll_recv(context));
                    Task::stream(events.map(Message::Registry))
                });
                let launch = store.cloned().map(|store| Task::future(launch(mcp, store)));
                let launch = launch.map(Task::discard);
                Task::batch(launch.into_iter().chain(events))
            }
            Effect::Test(id, number) => {
                let server = id.clone();
                let test = async move { Some(mcp.test(&id).await.map(|cache| found(&cache))) };
                self.check_work(server, number, test)
            }
            Effect::Restart(id, number) => {
                let server = id.clone();
                // The status tells how it goes on.
                let restart = async move { mcp.restart(&id).await.err().map(Err) };
                self.check_work(server, number, restart)
            }
            Effect::SignIn(id, number) => {
                let Some(sign_in) = self.sign_ins.get_mut(&id).filter(|s| s.number == number)
                else {
                    return Task::none();
                };
                let (task, handle) =
                    Task::stream(sign_in_with(mcp, services.opener.clone(), id, number))
                        .abortable();
                sign_in.work = Some(handle.abort_on_drop());
                task
            }
            // By the app.
            Effect::SignInEnded(_) => Task::none(),
            Effect::SignOut(id) => sign_out_task(async move { mcp.sign_out(&id).await }, None),
            Effect::ForgetSignIn(id, name) => {
                sign_out_task(async move { mcp.forget_sign_in(&id).await }, Some(name))
            }
            Effect::LoadSignIns => Task::future(async move { mcp.load_sign_ins().await }).discard(),
            Effect::Copy(text) => iced::clipboard::write(text).discard(),
            Effect::ChangeSecrets(operation, id, change) => {
                let changed = change_secrets(services, id, change);
                Task::perform(changed, move |result| Message::Stored(operation, result))
            }
            Effect::StoreSecrets(operation, all) => {
                let stored = store_secrets(services, all);
                Task::perform(stored, move |result| Message::Stored(operation, result))
            }
            Effect::DeleteSecrets(id, name) => {
                let deleted = async move {
                    let deleted = services.change_secrets(move |s| s.delete(&id.account()));
                    deleted.await
                };
                Task::future(deleted).then(move |result| {
                    let Err(error) = result else {
                        return Task::none();
                    };
                    tracing::warn!(%error, "cannot delete the secrets of an MCP server");
                    let Some(name) = &name else {
                        return Task::none();
                    };
                    let error = format!("The secrets of {name} were not deleted. {error}");
                    Task::done(Message::Failed(error))
                })
            }
            Effect::SaveTools(id, cache) => in_store(store, |store| {
                store.save_tool_cache(id, ToolCache::clone(&cache)).boxed()
            }),
            Effect::ForgetTools(id) => in_store(store, |store| store.delete_tool_cache(id).boxed()),
            Effect::PickFile => {
                let Some(window) = window else {
                    return Task::none();
                };
                let dialogs = services.dialogs.clone();
                let picked = window::run(window, move |window| {
                    dialogs.pick_files("Import MCP servers", &window)
                });
                picked.then(Task::future).then(|paths| {
                    Task::perform(read_picked(paths), |read| {
                        Message::ImportPage(ImportMessage::FileRead(read))
                    })
                })
            }
        }
    }

    /// Runs until the check is given up.
    fn check_work(
        &mut self,
        id: ServerId,
        number: u64,
        work: impl Future<Output = Option<Result<String, String>>> + Send + 'static,
    ) -> Task<Message> {
        let Some(check) = self.checks.get_mut(&id).filter(|c| c.number == number) else {
            return Task::none();
        };
        let result = move |result| Message::Checked(id.clone(), number, result);
        let (task, handle) = Task::perform(work, result).abortable();
        check.work = Some(handle.abort_on_drop());
        task
    }
}

/// What tokens are for.
fn sign_in_target(server: &McpServer) -> Option<(&str, Option<&str>)> {
    let (url, client) = server.sign_in_client()?;
    Some((url, client.id.as_deref()))
}

/// Tells only if it fails. `name`: shown before the error.
fn sign_out_task(
    signed_out: impl Future<Output = Result<(), String>> + Send + 'static,
    name: Option<String>,
) -> Task<Message> {
    Task::future(signed_out).then(move |result| {
        let Err(error) = result else {
            return Task::none();
        };
        let prefix = name.as_ref().map_or_default(|name| format!("{name}: "));
        let error = format!("{prefix}The sign-in was not deleted from the keychain. {error}");
        Task::done(Message::Failed(error))
    })
}

/// Stops the server, which may run with the old ones.
async fn change_secrets(
    services: Services,
    id: ServerId,
    change: SecretChange,
) -> Result<(), String> {
    let account = id.account();
    let changed = services.change_secrets(move |store| {
        let old = if change.kept.is_empty() {
            None
        } else {
            store.get(&account)?
        };
        let old = old.map_or_default(|old| Secrets::from_json(old.expose()));
        match change.apply(&old) {
            Some(new) => store.set(&account, &Redacted::new(new.to_json())),
            None => store.delete(&account),
        }
    });
    changed.await.map_err(|error| error.to_string())?;
    services.mcp.stop(&id);
    Ok(())
}

/// All or none.
async fn store_secrets(services: Services, all: Vec<(ServerId, Secrets)>) -> Result<(), String> {
    let stored = services.change_secrets(move |store| {
        for (index, (id, secrets)) in all.iter().enumerate() {
            let item = Redacted::new(secrets.to_json());
            if let Err(error) = store.set(&id.account(), &item) {
                for (id, _) in &all[..index] {
                    let _ = store.delete(&id.account());
                }
                return Err(error);
            }
        }
        Ok(())
    });
    stored.await.map_err(|error| error.to_string())
}

/// Dropping the stream cancels the sign-in.
fn sign_in_with(
    mcp: Mcp,
    opener: Arc<dyn Opener>,
    id: ServerId,
    number: u64,
) -> impl futures::Stream<Item = Message> + Send {
    async_stream::stream! {
        let result = match mcp.sign_in(&id).await {
            Ok(sign_in) => {
                let url = sign_in.url().to_owned();
                yield Message::SignInOpened(id.clone(), number, url.clone());
                open_in_background(opener, url);
                sign_in.finish().await
            }
            Err(error) => Err(error),
        };
        yield Message::SignInEnded(id, number, result);
    }
}

fn approval(allowed: bool) -> Approval {
    if allowed {
        Approval::AlwaysAllow
    } else {
        Approval::Ask
    }
}

/// What a test found out.
fn found(cache: &ToolCache) -> String {
    let server = [cache.server_name.as_str(), cache.server_version.as_str()];
    let server = server.iter().filter(|part| !part.is_empty());
    let mut parts = vec![server.copied().collect::<Vec<_>>().join(" ")];
    parts.retain(|part| !part.is_empty());
    parts.push(tool_count(cache.tools.len()));
    visible_line(&parts.join(" · ")).into_owned()
}

pub fn tool_count(count: usize) -> String {
    match count {
        1 => "1 tool".into(),
        count => format!("{count} tools"),
    }
}

/// For the user.
pub fn status_text(server: &McpServer, status: &ServerStatus) -> &'static str {
    match status {
        _ if !server.enabled => "Turned off",
        ServerStatus::Stopped => "Stopped",
        ServerStatus::Starting => "Starting…",
        ServerStatus::Running => "Running",
        ServerStatus::Failed(_) => "Failed",
        ServerStatus::SignInRequired => "Sign-in required",
        ServerStatus::SignedOut => "Signed out",
    }
}

/// How the server is reached, as one line.
pub fn address(server: &McpServer) -> String {
    let address = match &server.transport {
        Transport::Stdio { command, args, .. } => form::line(command, args),
        Transport::Http { url, .. } => url.clone(),
    };
    visible_line(&address).into_owned()
}

async fn launch(mcp: Mcp, store: Store) {
    match store.tool_caches().await {
        Ok(caches) => mcp.add_caches(caches),
        Err(error) => tracing::warn!(%error, "cannot read the tools of MCP servers"),
    }
    mcp.launch();
}

/// Failures are not worth telling: the tools are listed again at the next start.
fn in_store(
    store: Option<&Store>,
    change: impl FnOnce(&Store) -> BoxFuture<'static, Result<(), StoreError>>,
) -> Task<Message> {
    let Some(store) = store else {
        return Task::none();
    };
    let changed = change(store).map(|result| {
        if let Err(error) = result {
            tracing::warn!(%error, "cannot save the tools of an MCP server");
        }
    });
    Task::future(changed).discard()
}

async fn read_picked(paths: Vec<PathBuf>) -> Result<Option<Redacted<String>>, String> {
    let read = tokio::task::spawn_blocking(move || match paths.first() {
        Some(path) => read_config(path).map(Some),
        None => Ok(None),
    });
    read.await.unwrap_or_else(|error| Err(error.to_string()))
}

/// Files of this kind are small.
const MAX_CONFIG: u64 = 1024 * 1024;

fn read_config(path: &Path) -> Result<Redacted<String>, String> {
    let error = |error: std::io::Error| format!("Cannot read the file: {error}");
    if std::fs::metadata(path).map_err(error)?.len() > MAX_CONFIG {
        return Err("The file is too large.".into());
    }
    std::fs::read_to_string(path)
        .map(Redacted::new)
        .map_err(error)
}

#[cfg(test)]
mod tests;
