//! Runs the servers and offers their tools to chats.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::future::join_all;
use parley_core::attachment::Item;
use parley_core::domain::SessionId;
use parley_core::mcp::{McpServer, ServerId, StartPolicy, ToolCache, ToolOverrides, Transport};
use parley_core::tools::{
    Approval, SignInWanted, ToolDef, ToolError, ToolOutput, ToolRegistry, ToolSpec,
};
use serde_json::Value;
use tokio::sync::{OnceCell, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout};
use tokio_util::sync::CancellationToken;

use crate::connection::{Call, CallError, Connection, Failure, Hidden, Link, Offers};
use crate::input::{Broker, InputAnswer, InputId, InputRequest};
use crate::names;
use crate::oauth::{Challenge, SignIns};
use crate::output::Output;
use crate::path::{self, LoginShell, Shell};
use crate::resources::{Completion, Listed, Prompt, PromptMessage, Resources};
use crate::secrets::{SecretSource, Secrets};

mod sign_in;

pub use sign_in::SignIn;

/// For one attempt, including the list of tools: `npx` may download the server.
const START_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a call waits for its server, without the user's decision.
const CALL_START_LIMIT: Duration = Duration::from_secs(120);
/// The same before a turn.
const PREPARE_LIMIT: Duration = Duration::from_secs(60);
/// Before each restart; one more failure is the last.
const RESTARTS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];
/// Older failures do not count.
const FAILURE_WINDOW: Duration = Duration::from_mins(5);
/// After a failure, calls fail at once for this long.
const CALL_RETRY: Duration = Duration::from_secs(30);
/// For servers that report changes very often.
const LIST_PAUSE: Duration = Duration::from_millis(200);
/// Before a server that writes a lot is reported again.
const OUTPUT_PAUSE: Duration = Duration::from_millis(200);
/// Each has copies of its tools.
const MAX_SNAPSHOTS: usize = 8;
const REMOVED: &str = "The server was removed";
const NOT_APPROVED: &str = "Server not approved";

/// For the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The status of a server or [`Mcp::pending`].
    Changed,
    /// A server wrote something. Not sent again until [`Mcp::output`] is read.
    Output(ServerId),
    /// To be kept in the store.
    Tools(ServerId, Arc<ToolCache>),
    /// The user's choice for a tool of the server with this identity, to be saved.
    Approval {
        server: ServerId,
        identity: String,
        tool: String,
        approval: Approval,
    },
    /// To be answered with [`Mcp::answer_input`].
    Input(Box<InputRequest>),
    /// Nobody waits for the answer any more: the server cancelled the request, or the
    /// call it belongs to was stopped.
    InputClosed { id: InputId, by_server: bool },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ServerStatus {
    #[default]
    Stopped,
    /// Or waiting to be restarted.
    Starting,
    Running,
    Failed(String),
    /// The user has to sign in, perhaps again.
    SignInRequired,
    /// By the user, and not used since.
    SignedOut,
}

/// A server whose command the user has to confirm.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub server: McpServer,
    /// The user just asked for it there; else a chat waits.
    pub in_settings: bool,
}

/// A server as a chat sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatServer {
    pub id: ServerId,
    pub name: String,
    /// Also the prefix of its tools.
    pub slug: String,
    pub status: ServerStatus,
    /// What it may have: known only while it runs.
    pub has_resources: bool,
    pub has_prompts: bool,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Mcp(Arc<Inner>);

struct Inner {
    state: Mutex<State>,
    events: mpsc::UnboundedSender<Event>,
    connector: Box<dyn Connect>,
    sign_ins: Arc<SignIns>,
    broker: Arc<Broker>,
}

#[derive(Default)]
struct State {
    /// In the order of the settings.
    entries: Vec<Entry>,
    /// What each server offered last, possibly as another program.
    caches: HashMap<ServerId, Arc<ToolCache>>,
    /// Servers that were removed but may still be stopping.
    stopping: Vec<JoinHandle<()>>,
    snapshots: HashMap<ToolOverrides, Arc<[ToolDef]>>,
    /// Nothing starts any more.
    is_closed: bool,
}

struct Entry {
    server: McpServer,
    identity: String,
    status: watch::Sender<Status>,
    output: Arc<Output>,
    task: Option<Task>,
    waiters: Vec<Waiter>,
    /// The user did not confirm the command.
    is_refused: bool,
    offered: Vec<Offered>,
    /// What the next sign-in has to achieve, if the server said that.
    challenge: Option<Challenge>,
    /// Of an earlier challenge; for a sign-in after a sign-out.
    pointer: Option<String>,
    is_signed_out: bool,
}

#[derive(Clone, Default)]
enum Status {
    #[default]
    Stopped,
    Starting,
    Running(Arc<dyn Call>),
    Failed {
        failure: Failure,
        at: Instant,
    },
}

/// Runs a server until it is cancelled or the server has failed.
struct Task {
    cancel: CancellationToken,
    done: JoinHandle<()>,
}

/// Waits for the user to confirm a command.
struct Waiter {
    in_settings: bool,
    answer: oneshot::Sender<bool>,
}

/// A tool as chats get it.
struct Offered {
    tool: String,
    spec: ToolSpec,
    display_name: String,
}

/// A server that runs.
struct Used {
    caller: Arc<dyn Call>,
    limit: Duration,
    id: ServerId,
    name: String,
    inner: Arc<Inner>,
}

impl Used {
    /// The result with an error for the user.
    fn named<T>(&self, result: Result<T, CallError>) -> Result<T, String> {
        result.map_err(|error| match error {
            CallError::Failed(error) => format!("{}: {error}", self.name),
            CallError::SignIn(_) if !self.inner.is_current(&self.id, &self.caller) => {
                format!("{}: The connection was replaced. Try again.", self.name)
            }
            CallError::SignIn(challenge) => {
                self.inner.challenged(&self.id, challenge);
                in_settings(&SignInWanted {
                    server: self.id.clone(),
                    name: self.name.clone(),
                })
            }
        })
    }

    /// The same for what the server was asked now.
    fn answered<T>(&self, result: Result<T, CallError>) -> Result<T, String> {
        if result.is_ok() {
            self.inner.accepted(&self.id);
        }
        self.named(result)
    }
}

/// For what has no card with a button.
fn in_settings(wanted: &SignInWanted) -> String {
    format!("{wanted}. Sign in to it in Settings.")
}

/// Starts servers; faked in tests.
#[async_trait::async_trait]
pub(crate) trait Connect: Send + Sync {
    async fn connect(
        &self,
        server: &McpServer,
        output: &Arc<Output>,
    ) -> Result<Box<dyn Link>, Failure>;
}

struct Connector {
    sign_ins: Arc<SignIns>,
    shell: Option<Box<dyn Shell>>,
    path: OnceCell<OsString>,
    /// The identities of servers that do not know the newest protocol.
    older: Mutex<HashSet<String>>,
    broker: Arc<Broker>,
}

impl Connector {
    async fn secrets(&self, server: &McpServer) -> Result<Secrets, Failure> {
        if server.secret_names().is_empty() {
            return Ok(Secrets::default());
        }
        let loaded = self.sign_ins.source().load(&server.id).await;
        loaded.map_err(Failure::permanent)
    }

    async fn path(&self, server: &McpServer) -> &OsStr {
        if matches!(server.transport, Transport::Http { .. }) {
            return OsStr::new("");
        }
        let search = || path::search_path(self.shell.as_deref());
        self.path.get_or_init(search).await
    }
}

/// Where the commands of servers are searched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchPath {
    /// As in a terminal: asks the login shell.
    Shell,
    /// The `PATH` of this process.
    Process,
}

#[async_trait::async_trait]
impl Connect for Connector {
    async fn connect(
        &self,
        server: &McpServer,
        output: &Arc<Output>,
    ) -> Result<Box<dyn Link>, Failure> {
        let older = || self.older.lock().unwrap_or_else(PoisonError::into_inner);
        let identity = server.identity();
        // Found out again if it fails: the server may have been updated.
        let is_older = older().remove(&identity);
        let (secrets, path) = tokio::join!(self.secrets(server), self.path(server));
        let sign_in = server.sign_in_url();
        let sign_in = sign_in.map(|_| self.sign_ins.slot(&server.id));
        let hidden = Hidden {
            secrets: secrets?,
            sign_in,
        };
        let connection =
            Connection::open(server, hidden, path, is_older, output, &self.broker).await?;
        if connection.is_older {
            older().insert(identity);
        }
        Ok(Box::new(connection))
    }
}

impl Mcp {
    /// Without servers. Events must be read.
    pub fn new(
        secrets: Arc<dyn SecretSource>,
        path: SearchPath,
    ) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let asks_shell = cfg!(unix) && path == SearchPath::Shell;
        let sign_ins = Arc::new(SignIns::new(secrets));
        let connector = |broker| Connector {
            sign_ins: sign_ins.clone(),
            shell: asks_shell.then(|| Box::new(LoginShell) as Box<dyn Shell>),
            path: OnceCell::new(),
            older: Mutex::default(),
            broker,
        };
        Self::with_connector(connector, sign_ins.clone())
    }

    fn with_connector<C: Connect + 'static>(
        connector: impl FnOnce(Arc<Broker>) -> C,
        sign_ins: Arc<SignIns>,
    ) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (events, receiver) = mpsc::unbounded_channel();
        let broker = Broker::new(events.clone());
        let inner = Inner {
            state: Mutex::default(),
            events,
            connector: Box::new(connector(broker.clone())),
            sign_ins,
            broker,
        };
        (Self(Arc::new(inner)), receiver)
    }

    /// From now on these servers. Stops those that are gone, disabled or changed.
    pub fn configure(&self, servers: &[McpServer]) {
        self.0.broker.configure(servers);
        let mut state = self.0.state();
        let offers = |entries: &[Entry]| {
            let offer = |entry: &Entry| (entry.server.name.clone(), entry.origin());
            entries.iter().map(offer).collect::<Vec<_>>()
        };
        let before = offers(&state.entries);
        let mut old = std::mem::take(&mut state.entries);
        for server in servers {
            let known = old.iter().position(|entry| entry.server.id == server.id);
            let entry = match known.map(|index| old.swap_remove(index)) {
                Some(mut entry) => {
                    let is_moved = entry.server.transport != server.transport;
                    let is_same = !is_moved && entry.server.offers() == server.offers();
                    let is_turned_off = entry.server.enabled && !server.enabled;
                    if !is_same || is_turned_off {
                        entry.stop();
                    }
                    if is_moved {
                        entry.challenge = None;
                        entry.pointer = None;
                        entry.is_signed_out = false;
                    }
                    let identity = server.identity();
                    let is_other = identity != entry.identity;
                    entry.is_refused &= !is_other;
                    entry.identity = identity;
                    entry.server = server.clone();
                    // Who waits looks again.
                    if is_other || is_turned_off || !server.needs_confirmation() {
                        entry.answer(true);
                    }
                    entry
                }
                None => self.0.entry(server.clone()),
            };
            state.entries.push(entry);
        }
        for mut gone in old {
            gone.stop();
            state.caches.remove(&gone.server.id);
            state.stopping.extend(gone.task.map(|task| task.done));
        }
        state.stopping.retain(|task| !task.is_finished());
        if offers(&state.entries) == before {
            state.snapshots.clear();
        } else {
            state.refresh();
        }
        drop(state);
        self.0.changed();
    }

    /// What the store knows of earlier runs.
    pub fn add_caches(&self, caches: impl IntoIterator<Item = (ServerId, ToolCache)>) {
        let mut state = self.0.state();
        for (id, cache) in caches {
            state.caches.entry(id).or_insert_with(|| Arc::new(cache));
        }
        state.refresh();
    }

    /// Starts the servers that the user wants to run with the app. Must be called
    /// within the runtime.
    pub fn launch(&self) {
        let mut state = self.0.state();
        let ids: Vec<ServerId> = state
            .entries
            .iter()
            .filter(|entry| entry.server.start == StartPolicy::AtLaunch && entry.server.enabled)
            .map(|entry| entry.server.id.clone())
            .collect();
        for id in ids {
            self.0.start(&mut state, &id, None);
        }
        drop(state);
        self.0.changed();
    }

    /// The servers whose commands are to be confirmed, because something waits for
    /// them.
    pub fn pending(&self) -> Vec<Pending> {
        let state = self.0.state();
        let waiting = state.entries.iter().filter(|e| !e.waiters.is_empty());
        let pending = waiting.map(|entry| Pending {
            server: entry.server.clone(),
            in_settings: entry.waiters.iter().any(|waiter| waiter.in_settings),
        });
        pending.collect()
    }

    /// The user's answer for the command with this [`McpServer::identity`]. Returns
    /// whether the server still has it; the app then saves it if `run`.
    pub fn answer(&self, id: &ServerId, identity: &str, run: bool) -> bool {
        let mut state = self.0.state();
        let Some(entry) = state.entry(id).filter(|entry| entry.identity == identity) else {
            return false;
        };
        if run {
            entry.server.approved_command = Some(identity.to_owned());
        }
        entry.is_refused = !run;
        entry.answer(run);
        drop(state);
        self.0.changed();
        true
    }

    pub fn status(&self, id: &ServerId) -> ServerStatus {
        let mut state = self.0.state();
        let Some(entry) = state.entry(id) else {
            return ServerStatus::Stopped;
        };
        entry.status()
    }

    /// Those the chat uses, in the order of the settings. Only reads what is known.
    pub fn servers(&self, chat: &ToolOverrides) -> Vec<ChatServer> {
        let state = self.0.state();
        let slugs = names::slugs(state.entries.iter().map(|e| e.server.name.as_str()));
        let used = state.entries.iter().zip(slugs);
        let used = used.filter(|(entry, _)| entry.is_used(chat));
        let servers = used.map(|(entry, slug)| {
            let offers = entry.offers();
            ChatServer {
                id: entry.server.id.clone(),
                name: entry.server.name.clone(),
                slug,
                status: entry.status(),
                has_resources: offers.resources,
                has_prompts: offers.prompts,
            }
        });
        servers.collect()
    }

    /// A server the chat uses may have resources.
    pub fn has_resources(&self, chat: &ToolOverrides) -> bool {
        let state = self.0.state();
        let mut used = state.entries.iter().filter(|entry| entry.is_used(chat));
        used.any(|entry| entry.offers().resources)
    }

    /// Like the following, starts the server if necessary, which may ask the user;
    /// the error is for them.
    pub async fn resources(&self, id: &ServerId) -> Result<Arc<Resources>, String> {
        let used = self.asked(id).await?;
        used.named(used.caller.resources(used.limit).await)
    }

    pub async fn prompts(&self, id: &ServerId) -> Result<Arc<Listed<Prompt>>, String> {
        let used = self.asked(id).await?;
        used.named(used.caller.prompts(used.limit).await)
    }

    /// Values the server suggests.
    pub async fn complete(&self, id: &ServerId, what: Completion) -> Result<Vec<String>, String> {
        let used = self.used(id).await?;
        used.named(used.caller.complete(what, used.limit).await)
    }

    /// `name`: of the resource. Each of its contents, or why it cannot be used.
    pub async fn read(
        &self,
        id: &ServerId,
        uri: String,
        name: &str,
    ) -> Result<Vec<Result<Item, String>>, String> {
        let used = self.used(id).await?;
        used.answered(used.caller.read(uri, name, used.limit).await)
    }

    pub async fn prompt(
        &self,
        id: &ServerId,
        name: String,
        arguments: Vec<(String, String)>,
    ) -> Result<Vec<PromptMessage>, String> {
        let used = self.used(id).await?;
        used.answered(used.caller.prompt(name, arguments, used.limit).await)
    }

    async fn used(&self, id: &ServerId) -> Result<Used, String> {
        let ready = self.0.ready(id, None, CALL_START_LIMIT, CALL_RETRY);
        self.0.using(id, ready.await)
    }

    /// The user wants it to start, also right after a failure.
    async fn asked(&self, id: &ServerId) -> Result<Used, String> {
        let ready = self.0.ready(id, None, CALL_START_LIMIT, Duration::ZERO);
        self.0.using(id, ready.await)
    }

    /// The tools of the server as it is configured now, if they are known.
    pub fn cache(&self, id: &ServerId) -> Option<Arc<ToolCache>> {
        let state = self.0.state();
        let entry = state.entries.iter().find(|e| e.server.id == *id)?;
        state.valid_cache(entry).cloned()
    }

    /// The last lines the server wrote to stderr.
    pub fn output(&self, id: &ServerId) -> Vec<String> {
        let mut state = self.0.state();
        let entry = state.entry(id);
        entry.map_or_default(|entry| entry.output.read_all())
    }

    /// Connects, lists the tools and stops the server again if it did not run. The
    /// error is for the user.
    pub async fn test(&self, id: &ServerId) -> Result<Arc<ToolCache>, String> {
        self.0.confirmed(id, true, |_| Ok(())).await?;
        let result = {
            let mut state = self.0.state();
            let entry = state.entry(id).ok_or(REMOVED)?;
            if entry.is_up() {
                None
            } else {
                let (sender, receiver) = oneshot::channel();
                self.0.start(&mut state, id, Some(sender));
                Some(receiver)
            }
        };
        self.0.changed();
        if let Some(result) = result {
            let stopped = |_| Err("The server was stopped".into());
            return result.await.unwrap_or_else(stopped);
        }
        let running = self.0.running(id, CALL_START_LIMIT).await;
        running.map_err(|error| error.to_string())?;
        self.cache(id)
            .ok_or_else(|| "The server was changed".into())
    }

    /// Starts it, also if it runs or has failed.
    pub async fn restart(&self, id: &ServerId) -> Result<(), String> {
        self.0.confirmed(id, true, Entry::is_on).await?;
        let mut state = self.0.state();
        if let Some(entry) = state.entry(id) {
            entry.is_on()?;
            entry.stop();
        }
        self.0.start(&mut state, id, None);
        drop(state);
        self.0.changed();
        Ok(())
    }

    /// Until it is used again, e.g. because its secrets are others now.
    pub fn stop(&self, id: &ServerId) {
        if let Some(entry) = self.0.state().entry(id) {
            entry.stop();
        }
        self.0.changed();
    }

    /// The user's answer to a request of a server.
    pub fn answer_input(&self, id: InputId, answer: InputAnswer) {
        self.0.broker.answer(id, answer);
    }

    /// Ends all servers and waits for that. None starts afterwards.
    pub async fn shutdown(&self) {
        let tasks = {
            let mut state = self.0.state();
            state.is_closed = true;
            let mut tasks = std::mem::take(&mut state.stopping);
            for entry in &mut state.entries {
                entry.stop();
                entry.waiters.clear();
                tasks.extend(entry.task.take().map(|task| task.done));
            }
            tasks
        };
        join_all(tasks).await;
        self.0.sign_ins.renewed().await;
    }
}

#[async_trait::async_trait]
impl ToolRegistry for Mcp {
    fn tools(&self, chat: &ToolOverrides) -> Arc<[ToolDef]> {
        let mut state = self.0.state();
        if let Some(known) = state.snapshots.get(chat) {
            return known.clone();
        }
        let used = state.entries.iter().filter(|e| e.is_used(chat));
        let tools: Arc<[ToolDef]> = used
            .flat_map(|entry| {
                let offered = entry.offered.iter();
                let offered = offered.filter(|o| chat.uses_tool(&entry.server, &o.tool));
                offered.map(|offered| ToolDef {
                    spec: offered.spec.clone(),
                    approval: entry.server.approval(&offered.tool, &entry.identity),
                    display_name: offered.display_name.clone(),
                    origin: entry.origin(),
                })
            })
            .collect();
        if state.snapshots.len() == MAX_SNAPSHOTS {
            state.snapshots.clear();
        }
        state.snapshots.insert(chat.clone(), tools.clone());
        tools
    }

    fn must_prepare(&self, chat: &ToolOverrides) -> bool {
        !self.0.state().unknown(chat).is_empty()
    }

    async fn prepare(&self, chat: &ToolOverrides) {
        let unknown = self.0.state().unknown(chat);
        let started = unknown.iter().map(async |id| {
            if let Err(error) = self.0.ready(id, None, PREPARE_LIMIT, CALL_RETRY).await {
                tracing::warn!(target: "mcp", server = %id, %error, "no tools");
            }
        });
        join_all(started).await;
    }

    async fn call(
        &self,
        session: SessionId,
        name: &str,
        origin: &str,
        input: Value,
    ) -> Result<ToolOutput, ToolError> {
        let offered = self.0.state().offered(name, origin);
        let (id, tool, identity) = offered
            .ok_or_else(|| ToolError::Failed(format!("Not run: {name} was changed or removed")))?;
        loop {
            let ready = self
                .0
                .ready(&id, Some(&identity), CALL_START_LIMIT, CALL_RETRY);
            let (caller, server) = ready.await?;
            let (tool, input) = (tool.clone(), input.clone());
            let result = caller.call(&server.name, session, tool, input, server.timeout());
            match result.await {
                Ok(output) => {
                    self.0.accepted(&id);
                    return Ok(output);
                }
                Err(CallError::Failed(error)) => return Err(error.into()),
                // The user may have signed in since: that connection is over.
                Err(CallError::SignIn(_)) if !self.0.is_current(&id, &caller) => {}
                Err(CallError::SignIn(challenge)) => {
                    self.0.challenged(&id, challenge);
                    return Err(ToolError::SignInRequired(SignInWanted {
                        server: id,
                        name: server.name,
                    }));
                }
            }
        }
    }

    fn set_approval(&self, name: &str, origin: &str, approval: Approval) {
        let mut state = self.0.state();
        let Some((id, tool, identity)) = state.offered(name, origin) else {
            return;
        };
        if let Some(entry) = state.entry(&id) {
            entry.server.set_approval(&tool, approval);
        }
        state.snapshots.clear();
        drop(state);
        self.0.send(Event::Approval {
            server: id,
            identity,
            tool,
            approval,
        });
    }
}

impl State {
    fn entry(&mut self, id: &ServerId) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.server.id == *id)
    }

    /// The server, its name of the tool and its identity.
    fn offered(&self, wire_name: &str, origin: &str) -> Option<(ServerId, String, String)> {
        let entry = self.entries.iter().find(|e| e.origin() == origin)?;
        let offered = entry.offered.iter().find(|o| o.spec.name == wire_name)?;
        let id = entry.server.id.clone();
        Some((id, offered.tool.clone(), entry.identity.clone()))
    }

    /// Servers the chat uses whose tools are not known, if starting them may help.
    fn unknown(&self, chat: &ToolOverrides) -> Vec<ServerId> {
        let unknown = self.entries.iter().filter(|entry| {
            let has_failed_lately = match &*entry.status.borrow() {
                Status::Failed { at, .. } => at.elapsed() < FAILURE_WINDOW,
                _ => false,
            };
            entry.is_used(chat)
                && !entry.is_refused
                && !has_failed_lately
                && self.valid_cache(entry).is_none()
        });
        unknown.map(|entry| entry.server.id.clone()).collect()
    }

    fn valid_cache(&self, entry: &Entry) -> Option<&Arc<ToolCache>> {
        let cache = self.caches.get(&entry.server.id)?;
        (cache.identity == entry.identity).then_some(cache)
    }

    /// After servers or their tools changed.
    fn refresh(&mut self) {
        let slugs = names::slugs(self.entries.iter().map(|e| e.server.name.as_str()));
        let mut offered: Vec<Vec<Offered>> = Vec::new();
        for (entry, slug) in self.entries.iter().zip(slugs) {
            let tools = self.valid_cache(entry).map_or(&[][..], |c| &c.tools[..]);
            let tool_names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
            let wire_names = names::wire_names(&slug, &tool_names);
            let tools = tools.iter().zip(wire_names).map(|(tool, name)| Offered {
                tool: tool.name.clone(),
                spec: ToolSpec {
                    name,
                    description: tool.description.clone(),
                    input_schema: tool.input_schema.clone(),
                },
                display_name: names::shown(&entry.server.name, &tool.name),
            });
            offered.push(tools.collect());
        }
        let shown = offered.iter_mut().flatten();
        let shown = shown.map(|o| (&mut o.display_name, o.spec.name.as_str()));
        names::distinguish(&mut shown.collect::<Vec<_>>());
        for (entry, offered) in self.entries.iter_mut().zip(offered) {
            entry.offered = offered;
        }
        self.snapshots.clear();
    }
}

impl Entry {
    /// For [`ToolDef::origin`].
    fn origin(&self) -> String {
        format!("{}/{}", self.server.id, self.identity)
    }

    /// The error is for the user.
    fn is_on(&self) -> Result<(), String> {
        if self.server.enabled {
            Ok(())
        } else {
            Err(format!("{} is turned off", self.server.name))
        }
    }

    fn status(&self) -> ServerStatus {
        match &*self.status.borrow() {
            Status::Stopped if self.is_signed_out => ServerStatus::SignedOut,
            Status::Stopped => ServerStatus::Stopped,
            Status::Starting => ServerStatus::Starting,
            Status::Running(_) if self.is_rejected() => ServerStatus::SignInRequired,
            Status::Running(_) => ServerStatus::Running,
            Status::Failed { failure, .. } if failure.challenge.is_some() => {
                ServerStatus::SignInRequired
            }
            Status::Failed { failure, .. } => ServerStatus::Failed(failure.text.clone()),
        }
    }

    fn is_up(&self) -> bool {
        let status = self.status.borrow();
        matches!(&*status, Status::Starting | Status::Running(_))
    }

    /// The server runs, but does not accept the sign-in any more.
    fn is_rejected(&self) -> bool {
        self.challenge.as_ref().is_some_and(|c| !c.is_step_up)
    }

    /// While it does not run, it may offer anything.
    fn offers(&self) -> Offers {
        match &*self.status.borrow() {
            Status::Running(caller) => caller.offers(),
            _ => Offers {
                resources: true,
                prompts: true,
                completions: false,
            },
        }
    }

    fn is_used(&self, chat: &ToolOverrides) -> bool {
        self.server.enabled && chat.uses(&self.server)
    }

    /// The task ends the server; who starts it again waits for that.
    fn stop(&mut self) {
        if let Some(task) = &self.task {
            task.cancel.cancel();
        }
        self.status.send_replace(Status::Stopped);
    }

    fn answer(&mut self, run: bool) {
        for waiter in self.waiters.drain(..) {
            let _ = waiter.answer.send(run);
        }
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, event: Event) {
        // The app is gone: nobody has to know.
        let _ = self.events.send(event);
    }

    fn changed(&self) {
        self.send(Event::Changed);
    }

    fn entry(&self, server: McpServer) -> Entry {
        let (events, id) = (self.events.clone(), server.id.clone());
        // Called by the task that reads stderr.
        let output = Output::new(move || {
            let (events, id) = (events.clone(), id.clone());
            tokio::spawn(async move {
                tokio::time::sleep(OUTPUT_PAUSE).await;
                let _ = events.send(Event::Output(id));
            });
        });
        Entry {
            identity: server.identity(),
            server,
            status: watch::Sender::default(),
            output: Arc::new(output),
            task: None,
            waiters: vec![],
            is_refused: false,
            offered: vec![],
            challenge: None,
            pointer: None,
            is_signed_out: false,
        }
    }

    /// Waits until the user confirmed the command, if that is needed. Does not ask
    /// if `check` has an error.
    async fn confirmed(
        self: &Arc<Self>,
        id: &ServerId,
        in_settings: bool,
        check: impl Fn(&Entry) -> Result<(), String>,
    ) -> Result<(), String> {
        loop {
            let (_guard, answer) = {
                let mut state = self.state();
                if state.is_closed {
                    return Err("Parley is quitting".into());
                }
                let entry = state.entry(id).ok_or(REMOVED)?;
                check(entry)?;
                if !entry.server.needs_confirmation() {
                    return Ok(());
                }
                let (sender, answer) = oneshot::channel();
                entry.waiters.push(Waiter {
                    in_settings,
                    answer: sender,
                });
                let guard = WaiterGuard {
                    inner: self.clone(),
                    id: id.clone(),
                };
                (guard, answer)
            };
            self.changed();
            match answer.await {
                // Looks again: the command may be another one by now.
                Ok(true) => {}
                Ok(false) => return Err(NOT_APPROVED.into()),
                Err(_) => return Err(REMOVED.into()),
            }
        }
    }

    /// Starts the server if necessary. `identity`: it must still be this one. `pause`:
    /// for this long after a failure it is not tried again.
    async fn ready(
        self: &Arc<Self>,
        id: &ServerId,
        identity: Option<&str>,
        limit: Duration,
        pause: Duration,
    ) -> Result<(Arc<dyn Call>, McpServer), ToolError> {
        let check = |entry: &Entry| {
            entry.is_on()?;
            if identity.is_some_and(|identity| identity != entry.identity) {
                return Err(format!("{} was changed", entry.server.name));
            }
            Ok(())
        };
        let mut left = limit;
        loop {
            self.confirmed(id, false, check).await?;
            {
                let mut state = self.state();
                let entry = state.entry(id).ok_or(REMOVED)?;
                check(entry)?;
                if entry.server.needs_confirmation() {
                    continue;
                }
                let must_start = match &*entry.status.borrow() {
                    Status::Failed { at, failure } if at.elapsed() < pause => {
                        return Err(not_running(&entry.server, failure));
                    }
                    Status::Stopped | Status::Failed { .. } => true,
                    Status::Running(caller) if !caller.is_gone() => {
                        return Ok((caller.clone(), entry.server.clone()));
                    }
                    Status::Running(_) | Status::Starting => false,
                };
                if must_start {
                    self.start(&mut state, id, None);
                    drop(state);
                    self.changed();
                }
            }
            let since = Instant::now();
            self.running(id, left).await?;
            left = left.saturating_sub(since.elapsed());
        }
    }

    /// Waits while the server is starting.
    async fn running(&self, id: &ServerId, limit: Duration) -> Result<(), ToolError> {
        let (mut status, server) = {
            let mut state = self.state();
            let entry = state.entry(id).ok_or(REMOVED)?;
            (entry.status.subscribe(), entry.server.clone())
        };
        let started = status.wait_for(|status| match status {
            Status::Starting => false,
            // Its task will find out in a moment.
            Status::Running(caller) => !caller.is_gone(),
            Status::Stopped | Status::Failed { .. } => true,
        });
        let name = &server.name;
        match timeout(limit, started).await {
            Ok(Ok(status)) => match &*status {
                Status::Failed { failure, .. } => Err(not_running(&server, failure)),
                _ => Ok(()),
            },
            Ok(Err(_)) => Err(format!("{name} was removed").into()),
            Err(_) => Err(format!("{name} did not start in {} s", limit.as_secs()).into()),
        }
    }

    /// What [`Self::ready`] gave. The error is for the user.
    fn using(
        self: &Arc<Self>,
        id: &ServerId,
        ready: Result<(Arc<dyn Call>, McpServer), ToolError>,
    ) -> Result<Used, String> {
        let (caller, server) = ready.map_err(|error| match error {
            ToolError::SignInRequired(wanted) => in_settings(&wanted),
            error => error.to_string(),
        })?;
        Ok(Used {
            caller,
            limit: server.timeout(),
            id: id.clone(),
            name: server.name,
            inner: self.clone(),
        })
    }

    /// Whether calls of the server still go there.
    fn is_current(&self, id: &ServerId, caller: &Arc<dyn Call>) -> bool {
        let mut state = self.state();
        state.entry(id).is_some_and(|entry| {
            matches!(&*entry.status.borrow(), Status::Running(now) if Arc::ptr_eq(now, caller))
        })
    }

    /// The server wants a sign-in.
    fn challenged(&self, id: &ServerId, challenge: Challenge) {
        if let Some(entry) = self.state().entry(id) {
            entry.challenge = Some(challenge);
        }
        self.changed();
    }

    /// The server takes the user as they are signed in.
    fn accepted(&self, id: &ServerId) {
        // That something needs more rights is still so.
        let rejected = |entry: &mut Entry| entry.challenge.take_if(|c| !c.is_step_up);
        let was_rejected = self.state().entry(id).and_then(rejected).is_some();
        if was_rejected {
            self.changed();
        }
    }

    /// Must be called within the runtime. `test`: only to list the tools.
    fn start(
        self: &Arc<Self>,
        state: &mut State,
        id: &ServerId,
        test: Option<oneshot::Sender<Result<Arc<ToolCache>, String>>>,
    ) {
        if state.is_closed {
            return;
        }
        let Some(entry) = state.entry(id) else {
            return;
        };
        if entry.is_up() || entry.server.needs_confirmation() {
            return;
        }
        let previous = entry.task.take().map(|task| {
            task.cancel.cancel();
            task.done
        });
        entry.is_refused = false;
        entry.is_signed_out = false;
        entry.status.send_replace(Status::Starting);
        let cancel = CancellationToken::new();
        let run = Run {
            inner: self.clone(),
            server: entry.server.clone(),
            output: entry.output.clone(),
            cancel: cancel.clone(),
        };
        let done = tokio::spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            match test {
                Some(result) => run.test(result).await,
                None => run.keep_running().await,
            }
        });
        entry.task = Some(Task { cancel, done });
    }
}

/// Removes the waiter when nobody waits any more. To be dropped after the receiver.
struct WaiterGuard {
    inner: Arc<Inner>,
    id: ServerId,
}

impl Drop for WaiterGuard {
    fn drop(&mut self) {
        let mut state = self.inner.state();
        let Some(entry) = state.entry(&self.id) else {
            return;
        };
        let before = entry.waiters.len();
        entry.waiters.retain(|waiter| !waiter.answer.is_closed());
        let is_removed = entry.waiters.len() < before;
        drop(state);
        if is_removed {
            self.inner.changed();
        }
    }
}

/// One task of a server.
struct Run {
    inner: Arc<Inner>,
    server: McpServer,
    output: Arc<Output>,
    cancel: CancellationToken,
}

/// Why calls of the server fail.
fn not_running(server: &McpServer, failure: &Failure) -> ToolError {
    let name = server.name.clone();
    if failure.challenge.is_some() {
        let server = server.id.clone();
        return ToolError::SignInRequired(SignInWanted { server, name });
    }
    ToolError::Failed(format!("{name} does not run: {}", failure.text))
}

impl Run {
    async fn keep_running(self) {
        let mut failures: Vec<Instant> = Vec::new();
        loop {
            let failure = match self.open().await {
                None => return,
                Some(Err(failure)) => failure,
                Some(Ok((link, tools))) => {
                    self.found(Arc::new(tools));
                    self.inner.accepted(&self.server.id);
                    self.set(Status::Running(link.caller()));
                    match self.watch(link).await {
                        None => return,
                        Some(failure) => failure,
                    }
                }
            };
            let now = Instant::now();
            failures.retain(|failure| now.duration_since(*failure) < FAILURE_WINDOW);
            let delay = RESTARTS.get(failures.len());
            failures.push(now);
            let server = &self.server.id;
            let error = &failure.text;
            let Some(delay) = delay.filter(|_| !failure.is_permanent) else {
                tracing::warn!(target: "mcp", %server, %error, "server failed");
                return self.fail(failure);
            };
            tracing::info!(target: "mcp", %server, %error, ?delay, "restarting the server");
            self.set(Status::Starting);
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => return,
                () = tokio::time::sleep(*delay) => {}
            }
        }
    }

    async fn test(self, result: oneshot::Sender<Result<Arc<ToolCache>, String>>) {
        match self.open().await {
            None => {}
            Some(Ok((link, tools))) => {
                let tools = Arc::new(tools);
                self.found(tools.clone());
                self.inner.accepted(&self.server.id);
                link.stop().await;
                self.set(Status::Stopped);
                let _ = result.send(Ok(tools));
            }
            Some(Err(failure)) => {
                let text = failure.text.clone();
                self.fail(failure);
                let _ = result.send(Err(text));
            }
        }
    }

    /// Connects and lists the tools. `None`: cancelled.
    async fn open(&self) -> Option<Result<(Box<dyn Link>, ToolCache), Failure>> {
        let open = async {
            let connector = &self.inner.connector;
            let link = connector.connect(&self.server, &self.output).await?;
            match link.tools().await {
                Ok(tools) => Ok((link, tools)),
                Err(failure) => {
                    link.stop().await;
                    Err(failure)
                }
            }
        };
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => None,
            opened = timeout(START_TIMEOUT, open) => Some(opened.unwrap_or_else(|_| {
                let limit = START_TIMEOUT.as_secs();
                Err(Failure::passing(format!("The server did not answer in {limit} s")))
            })),
        }
    }

    /// Until the server ends. `None`: cancelled.
    async fn watch(&self, link: Box<dyn Link>) -> Option<Failure> {
        loop {
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => {
                    link.stop().await;
                    return None;
                }
                () = link.ended() => break,
                () = link.tools_changed() => {}
            }
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => {}
                listed = async {
                    tokio::time::sleep(LIST_PAUSE).await;
                    timeout(START_TIMEOUT, link.tools()).await
                } => match listed {
                    Ok(Ok(tools)) => self.found(Arc::new(tools)),
                    Ok(Err(failure)) => {
                        let (server, error) = (&self.server.id, failure.text);
                        tracing::warn!(target: "mcp", %server, %error, "cannot update the tools");
                    }
                    Err(_) => {}
                },
            }
        }
        // Calls must not reach it, and what is left of it has to end.
        self.set(Status::Starting);
        link.stop().await;
        Some(Failure::passing("The server stopped unexpectedly"))
    }

    fn found(&self, tools: Arc<ToolCache>) {
        let mut state = self.inner.state();
        let id = self.server.id.clone();
        let is_current = |entry: &mut Entry| entry.identity == tools.identity;
        if !state.entry(&id).is_some_and(is_current) || state.caches.get(&id) == Some(&tools) {
            return;
        }
        state.caches.insert(id.clone(), tools.clone());
        state.refresh();
        drop(state);
        self.inner.send(Event::Tools(id, tools));
    }

    fn fail(&self, failure: Failure) {
        if let Some(challenge) = &failure.challenge
            && !self.cancel.is_cancelled()
        {
            self.inner.challenged(&self.server.id, challenge.clone());
        }
        self.set(Status::Failed {
            failure,
            at: Instant::now(),
        });
    }

    /// Not once it is cancelled: the status is that of a later task then.
    fn set(&self, status: Status) {
        let mut state = self.inner.state();
        if self.cancel.is_cancelled() {
            return;
        }
        let Some(entry) = state.entry(&self.server.id) else {
            return;
        };
        entry.status.send_replace(status);
        drop(state);
        self.inner.changed();
    }
}

#[cfg(test)]
mod tests;
