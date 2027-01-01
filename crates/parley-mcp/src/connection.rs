//! A connected server.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parley_core::mcp::{EnvVar, McpServer, McpTool, ToolCache, Transport};
use parley_core::net::is_local;
use parley_core::schema::{Removed, keep_referenced, referenced};
use parley_core::text::shortened;
use parley_core::tools::ToolOutput;
use reqwest::header::{HeaderName, HeaderValue};
use rmcp::model::{
    CallToolRequest, CallToolRequestParams, CallToolResult, CancelledNotification,
    CancelledNotificationParam, ClientCapabilities, ClientConfig, ClientRequest, Implementation,
    ProtocolVersion, RequestId, ServerResult, SubscriptionFilter,
};
use rmcp::service::{
    ClientInitializeError, ClientLifecycleMode, ClientServiceExt as _, NotificationContext, Peer,
    PeerRequestOptions, RunningService, RunningServiceCancellationToken, ServiceError,
};
use rmcp::transport::auth::{AuthClient, AuthorizationManager};
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransportConfig, StreamableHttpError,
};
use rmcp::transport::{IntoTransport, StreamableHttpClientTransport};
use rmcp::{ClientHandler, RoleClient};
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::oauth::{self, Challenge, Slot};
use crate::output::Output;
use crate::process::{Command, Process};
use crate::secrets::Secrets;
use crate::{content, path};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// For a connection to be closed in an orderly way.
const CLOSE_TIMEOUT: Duration = Duration::from_millis(500);
/// Between attempts to hear about changed tools.
const LISTEN_AGAIN: Duration = Duration::from_secs(30);
const MAX_ERROR: usize = 500;
/// For errors after which nobody knows.
const MAY_HAVE_RUN: &str = "The tool may have run.";
/// Of a server whose headers are not accepted.
const AUTH_REQUIRED: &str = "Authentication required";
const SIGN_IN_REQUIRED: &str = "Sign-in required";

/// Why a server does not run; the text is for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub text: String,
    /// Trying again would not help.
    pub is_permanent: bool,
    /// The user can help by signing in.
    pub challenge: Option<Challenge>,
}

impl Failure {
    pub fn permanent(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_permanent: true,
            challenge: None,
        }
    }

    pub fn passing(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_permanent: false,
            challenge: None,
        }
    }

    fn sign_in(challenge: Challenge) -> Self {
        Self {
            challenge: Some(challenge),
            ..Self::permanent(SIGN_IN_REQUIRED)
        }
    }
}

/// A server that answers. Dropping it ends the server at once.
#[async_trait::async_trait]
pub(crate) trait Link: Send + Sync {
    fn caller(&self) -> Arc<dyn Call>;
    async fn tools(&self) -> Result<ToolCache, Failure>;
    /// The tools may be others now.
    async fn tools_changed(&self);
    /// The server or the connection is gone.
    async fn ended(&self);
    async fn stop(self: Box<Self>);
}

#[async_trait::async_trait]
pub(crate) trait Call: Send + Sync {
    /// The server is gone; calls would not reach it.
    fn is_gone(&self) -> bool;

    /// `server`: its name for the user. `limit`: without progress. Dropping the
    /// future cancels the call.
    async fn call(
        &self,
        server: &str,
        tool: String,
        input: Value,
        limit: Duration,
    ) -> Result<ToolOutput, CallError>;
}

#[derive(Debug)]
pub(crate) enum CallError {
    /// For the model and the user.
    Failed(String),
    /// The call did not run.
    SignIn(Challenge),
}

/// The server wants to know who the user is.
enum Refusal {
    SignIn(Challenge),
    /// The user cannot sign in to it.
    Unauthorized,
}

/// What errors must not show.
#[derive(Clone)]
struct Hidden {
    secrets: Secrets,
    /// If the user can sign in to the server.
    sign_in: Option<Arc<Slot>>,
}

impl Hidden {
    fn redact(&self, text: &str) -> String {
        let text = self.secrets.redact(text);
        match &self.sign_in {
            Some(slot) => slot.redact(&text),
            None => text,
        }
    }

    fn refusal(&self, error: &(dyn Error + 'static)) -> Option<Refusal> {
        let challenge = Challenge::of(error)?;
        if self.sign_in.is_some() {
            Some(Refusal::SignIn(challenge))
        } else {
            (!challenge.is_step_up).then_some(Refusal::Unauthorized)
        }
    }

    /// The same for a connection.
    fn refused(&self, error: &(dyn Error + 'static)) -> Option<Failure> {
        self.refusal(error).map(|refusal| match refusal {
            Refusal::SignIn(challenge) => Failure::sign_in(challenge),
            Refusal::Unauthorized => Failure::permanent(AUTH_REQUIRED),
        })
    }
}

/// Our side: it offers the server nothing, and hears of changed tools.
#[derive(Clone)]
struct Client {
    tools_changed: Arc<Notify>,
}

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        let info = Implementation::new("Parley", env!("CARGO_PKG_VERSION"));
        ClientConfig::new(ClientCapabilities::default(), info)
    }

    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        self.tools_changed.notify_one();
    }
}

type Service = RunningService<RoleClient, Client>;

/// Dropping it closes the connection and kills the process.
pub(crate) struct Connection {
    caller: Arc<Caller>,
    identity: String,
    tools_changed: Arc<Notify>,
    close: Option<RunningServiceCancellationToken>,
    /// Runs the protocol.
    service: JoinHandle<()>,
    /// Cancelled when that is over.
    ended: CancellationToken,
    /// It speaks only the protocols before the newest one.
    pub is_older: bool,
    /// See [`listen`].
    listener: JoinHandle<()>,
    process: Option<Process>,
}

impl Connection {
    /// `path`: where commands are searched. `is_older`: as it was the last time; saves
    /// asking a server that does not know the newest protocol. May take long, e.g. if
    /// `npx` downloads the server.
    pub async fn open(
        server: &McpServer,
        secrets: Secrets,
        sign_in: Option<Arc<Slot>>,
        path: &OsStr,
        is_older: bool,
        output: &Arc<Output>,
    ) -> Result<Self, Failure> {
        let client = Client {
            tools_changed: Arc::default(),
        };
        let tools_changed = client.tools_changed.clone();
        let attempt = async |mode| match &server.transport {
            Transport::Stdio {
                command,
                args,
                cwd,
                env,
            } => {
                let command = prepared(command, args, cwd.as_deref(), env, &secrets, path)?;
                let (process, pipes) = Process::spawn(&command).map_err(|error| {
                    let text = secrets.redact(&error.to_string());
                    let program = command.program.display();
                    Failure::permanent(format!("Cannot start {program}: {text}"))
                })?;
                let (output, id, secrets) = (output.clone(), server.id.clone(), secrets.clone());
                let stderr = pipes.stderr;
                tokio::spawn(async move { output.read(&id, stderr, &secrets).await });
                let transport = (pipes.stdout, pipes.stdin);
                match serve(client.clone(), transport, mode).await {
                    Ok(service) => Ok((Some(process), service)),
                    Err(error) => {
                        process.stop().await;
                        Err(Refused::Serving(Box::new(error)))
                    }
                }
            }
            Transport::Http { url, headers, .. } => {
                let (http, config) = http(url, headers, &secrets)?;
                let manager = match &sign_in {
                    Some(slot) => signed_in(server, slot).await?,
                    None => None,
                };
                let service = if let Some(manager) = manager {
                    let http = AuthClient::new(http, manager);
                    let transport = StreamableHttpClientTransport::with_client(http, config);
                    serve(client.clone(), transport, mode).await
                } else {
                    let transport = StreamableHttpClientTransport::with_client(http, config);
                    serve(client.clone(), transport, mode).await
                };
                let service = service.map_err(|error| Refused::Serving(Box::new(error)))?;
                Ok((None, service))
            }
        };
        let is_local = matches!(server.transport, Transport::Stdio { .. });
        let opened = if is_older {
            attempt(ClientLifecycleMode::Initialize).await
        } else {
            match attempt(newest_first()).await {
                // What `rmcp` does not do by itself: some older servers exit on a
                // request they do not know.
                Err(Refused::Serving(error))
                    if supports_initialize(&error) || (is_local && is_closed(&error)) =>
                {
                    attempt(ClientLifecycleMode::Initialize).await
                }
                result => result,
            }
        };
        let hidden = Hidden { secrets, sign_in };
        let (process, service) = opened.map_err(|refused| match refused {
            Refused::Starting(failure) => failure,
            Refused::Serving(error) => {
                let refused = transport_error(&error).and_then(|error| hidden.refused(error));
                refused.unwrap_or_else(|| Failure::passing(short(&hidden.redact(&reason(&error)))))
            }
        })?;
        let caller = Caller {
            peer: service.peer().clone(),
            hidden,
            was_closed: AtomicBool::new(false),
        };
        let ended = CancellationToken::new();
        let on_end = ended.clone().drop_guard();
        let info = caller.peer.peer_info();
        let is_older = info.is_some_and(|info| info.protocol_version.has_initialize());
        let listener = tokio::spawn(listen(caller.peer.clone(), tools_changed.clone()));
        Ok(Self {
            caller: Arc::new(caller),
            identity: server.identity(),
            tools_changed,
            close: Some(service.cancellation_token()),
            service: tokio::spawn(async move {
                let _ended = on_end;
                let _ = service.waiting().await;
            }),
            ended,
            is_older,
            listener,
            process,
        })
    }
}

#[async_trait::async_trait]
impl Link for Connection {
    fn caller(&self) -> Arc<dyn Call> {
        self.caller.clone()
    }

    async fn tools(&self) -> Result<ToolCache, Failure> {
        let peer = &self.caller.peer;
        let info = peer.peer_info();
        let offers_tools = info.as_ref().is_none_or(|i| i.capabilities.tools.is_some());
        let listed = if offers_tools {
            peer.list_all_tools().await.map_err(|error| {
                let hidden = &self.caller.hidden;
                hidden.refused(&error).unwrap_or_else(|| {
                    let text = short(&hidden.redact(&root(&error)));
                    Failure::passing(format!("Could not list the tools: {text}"))
                })
            })?
        } else {
            vec![]
        };
        let mut names = HashSet::new();
        let tools = listed.into_iter().filter_map(|tool| {
            let name = tool.name.into_owned();
            let is_new = !name.is_empty() && names.insert(name.clone());
            let hints = tool.annotations.unwrap_or_default();
            is_new.then(|| McpTool {
                name,
                description: tool.description.unwrap_or_default().into_owned(),
                input_schema: schema(Arc::unwrap_or_clone(tool.input_schema)),
                read_only: hints.read_only_hint,
                destructive: hints.destructive_hint,
            })
        });
        let tools = tools.collect();
        let implementation = info.and_then(|info| info.server_info.clone());
        let (server_name, server_version) =
            implementation.map_or_default(|info| (info.name, info.version));
        Ok(ToolCache {
            identity: self.identity.clone(),
            server_name,
            server_version,
            tools,
        })
    }

    async fn tools_changed(&self) {
        self.tools_changed.notified().await;
    }

    async fn ended(&self) {
        self.ended.cancelled().await;
    }

    async fn stop(mut self: Box<Self>) {
        if let Some(close) = self.close.take() {
            close.cancel();
        }
        if timeout(CLOSE_TIMEOUT, self.ended.cancelled())
            .await
            .is_err()
        {
            self.service.abort();
        }
        if let Some(process) = self.process.take() {
            process.stop().await;
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.listener.abort();
        if let Some(close) = self.close.take() {
            close.cancel();
        }
    }
}

/// Newer servers tell of changed tools only if asked.
async fn listen(peer: Peer<RoleClient>, tools_changed: Arc<Notify>) {
    let tells = peer.peer_info().is_some_and(|info| {
        let tools = info.capabilities.tools.as_ref();
        !info.protocol_version.has_initialize()
            && tools.is_some_and(|tools| tools.list_changed == Some(true))
    });
    if !tells {
        return;
    }
    loop {
        let filter = SubscriptionFilter::builder().tools_list_changed().build();
        match peer.listen(filter).await {
            Ok(mut changes) => {
                while let Ok(Some(_)) = changes.next().await {
                    tools_changed.notify_one();
                }
            }
            Err(error) => {
                tracing::debug!(target: "mcp", %error, "no news of changed tools");
                if matches!(error, ServiceError::McpError(_)) {
                    return;
                }
            }
        }
        tokio::time::sleep(LISTEN_AGAIN).await;
    }
}

enum Refused {
    Starting(Failure),
    Serving(Box<ClientInitializeError>),
}

impl From<Failure> for Refused {
    fn from(failure: Failure) -> Self {
        Self::Starting(failure)
    }
}

fn newest_first() -> ClientLifecycleMode {
    ClientLifecycleMode::Auto {
        preferred_versions: vec![ProtocolVersion::LATEST],
        legacy_version: None,
    }
}

#[expect(clippy::result_large_err, reason = "looked at once per start")]
async fn serve<T, E, A>(
    client: Client,
    transport: T,
    mode: ClientLifecycleMode,
) -> Result<Service, ClientInitializeError>
where
    T: IntoTransport<RoleClient, E, A>,
    E: Error + Send + Sync + 'static,
{
    client.serve_with_lifecycle(transport, mode).await
}

/// The command as it is to be run.
fn prepared<'a>(
    command: &str,
    args: &[String],
    cwd: Option<&Path>,
    env: &'a [EnvVar],
    secrets: &'a Secrets,
    path: &'a OsStr,
) -> Result<Command<'a>, Failure> {
    let cwd = match cwd {
        Some(cwd) => match cwd.to_str() {
            Some(text) => path::expanded(text).into(),
            None => cwd.to_owned(),
        },
        None => std::env::home_dir().unwrap_or_else(|| PathBuf::from("/")),
    };
    if !cwd.is_dir() {
        let text = format!("Working folder not found: {}", cwd.display());
        return Err(Failure::permanent(text));
    }
    let mut values = Vec::new();
    for var in env {
        let value = var.value.as_deref().or_else(|| secrets.get(&var.name));
        let Some(value) = value else {
            let text = format!("No value is stored for {}", var.name);
            return Err(Failure::permanent(text));
        };
        values.push((var.name.as_str(), value));
    }
    let program = match env.iter().find_map(EnvVar::search_path) {
        Some(own) => {
            let path = path::joined(Some(own.as_ref()), Some(path), vec![]);
            find(command, &path, &cwd)?
        }
        None => find(command, path, &cwd)?,
    };
    Ok(Command {
        program,
        args: args.iter().map(|arg| path::expanded(arg)).collect(),
        cwd,
        env: values,
        path,
    })
}

fn find(command: &str, path: &OsStr, cwd: &Path) -> Result<PathBuf, Failure> {
    path::find(command, path, cwd).ok_or_else(|| {
        let searched = path.to_string_lossy();
        Failure::permanent(format!(
            "Command not found: {command}\nSearched in {searched}"
        ))
    })
}

/// The user's sign-in, if there is one.
async fn signed_in(
    server: &McpServer,
    sign_in: &Arc<Slot>,
) -> Result<Option<AuthorizationManager>, Failure> {
    match sign_in.open(server).await {
        Ok((Some(item), handle)) => oauth::authorized(item, handle).await.map(Some),
        Ok((None, _)) => Ok(None),
        // Most servers need none.
        Err(error) => {
            tracing::warn!(target: "mcp", server = %server.id, %error, "cannot read the sign-in");
            Ok(None)
        }
    }
}

/// It has the header values, and follows redirects only to the same origin, so nobody
/// else gets them or a token.
fn http(
    url: &str,
    headers: &[String],
    secrets: &Secrets,
) -> Result<(reqwest::Client, StreamableHttpClientTransportConfig), Failure> {
    let mut values = HashMap::new();
    for name in headers {
        let Some(value) = secrets.get(name) else {
            let text = format!("No value is stored for the header {name}");
            return Err(Failure::permanent(text));
        };
        let parsed = HeaderName::try_from(name.as_str()).ok();
        let value = HeaderValue::try_from(value).ok();
        let Some((header, mut value)) = parsed.zip(value) else {
            return Err(Failure::permanent(format!(
                "The header {name} is not valid"
            )));
        };
        value.set_sensitive(true);
        values.insert(header, value);
    }
    let same_origin = reqwest::redirect::Policy::custom(|attempt| {
        let keeps_body = matches!(attempt.status().as_u16(), 307 | 308);
        let first = attempt.previous().first();
        let is_same = first.is_some_and(|first| first.origin() == attempt.url().origin());
        if keeps_body && is_same && attempt.previous().len() <= 10 {
            attempt.follow()
        } else {
            attempt.stop()
        }
    });
    let client = http_client(url, same_origin)
        // Otherwise answers stall when a connection is used again (rmcp).
        .pool_max_idle_per_host(0)
        .build()
        .map_err(|error| Failure::permanent(root(&error)))?;
    let config = StreamableHttpClientTransportConfig::with_uri(url).custom_headers(values);
    Ok((client, config))
}

/// For requests to this server.
pub(crate) fn http_client(
    url: &str,
    redirect: reqwest::redirect::Policy,
) -> reqwest::ClientBuilder {
    let client = reqwest::Client::builder()
        .user_agent(concat!("parley/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(redirect);
    if is_local(url) {
        client.no_proxy()
    } else {
        client
    }
}

/// Some providers refuse a request if the schema of a tool has one of these at its root.
const REFUSED_AT_ROOT: [&str; 5] = ["oneOf", "anyOf", "allOf", "not", "enum"];

/// An object with properties, as providers want it. A union becomes one object with
/// the properties of all its branches: the server still checks the arguments.
fn schema(mut schema: Map<String, Value>) -> Value {
    schema.insert("type".into(), "object".into());
    let mut properties = match schema.remove("properties") {
        Some(Value::Object(properties)) => properties,
        _ => Map::new(),
    };
    let root = Value::Object(schema);
    let mut found = BTreeMap::new();
    collect_branches(&root, &root, &mut HashSet::new(), &mut found);
    for (name, mut variants) in found {
        let is_one = variants.len() == 1;
        let variant = if is_one {
            variants.remove(0)
        } else {
            json!({"anyOf": variants})
        };
        // What the root says holds for all branches.
        properties.entry(name).or_insert(variant);
    }
    let mut schema = root;
    let mut removed = vec![];
    if let Value::Object(schema) = &mut schema {
        for keyword in REFUSED_AT_ROOT {
            let value = schema.remove(keyword);
            removed.extend(value.map(|value| Removed::keyword(keyword, value)));
        }
        schema.insert("properties".into(), properties.into());
    }
    keep_referenced(&mut schema, removed);
    schema
}

/// Adds the different schemas of each property in the unions of `schema`.
fn collect_branches<'a>(
    schema: &'a Value,
    root: &'a Value,
    seen: &mut HashSet<&'a str>,
    found: &mut BTreeMap<String, Vec<Value>>,
) {
    let unions = ["oneOf", "anyOf", "allOf"].into_iter();
    let unions = unions.filter_map(|union| schema.get(union)?.as_array());
    for mut branch in unions.flatten() {
        if let Some(reference) = branch.get("$ref").and_then(Value::as_str) {
            let target = referenced(root, reference);
            // They may refer to each other.
            let Some(target) = target.filter(|_| seen.insert(reference)) else {
                continue;
            };
            branch = target;
        }
        let properties = branch.get("properties").and_then(Value::as_object);
        for (name, property) in properties.into_iter().flatten() {
            let variants = found.entry(name.clone()).or_default();
            if !variants.contains(property) {
                variants.push(property.clone());
            }
        }
        collect_branches(branch, root, seen, found);
    }
}

/// Calls the tools of a server.
struct Caller {
    peer: Peer<RoleClient>,
    hidden: Hidden,
    /// A call found out. The peer may say so only a moment later.
    was_closed: AtomicBool,
}

#[async_trait::async_trait]
impl Call for Caller {
    fn is_gone(&self) -> bool {
        self.was_closed.load(Ordering::Relaxed) || self.peer.is_transport_closed()
    }

    async fn call(
        &self,
        server: &str,
        tool: String,
        input: Value,
        limit: Duration,
    ) -> Result<ToolOutput, CallError> {
        let mut params = CallToolRequestParams::new(tool);
        if let Value::Object(input) = input {
            params.arguments = Some(input);
        }
        let options = PeerRequestOptions::with_timeout(limit)
            .reset_timeout_on_progress()
            .with_max_total_timeout(McpServer::MAX_CALL_TIME);
        let request = ClientRequest::CallToolRequest(CallToolRequest::new(params));
        let request = self.peer.send_request_with_option(request, options).await;
        let request = request.map_err(|error| self.failed(server, &error))?;
        let mut cancel = CancelOnDrop {
            peer: self.peer.clone(),
            id: Some(request.id.clone()),
            runtime: Handle::current(),
        };
        let result = request.await_response().await;
        cancel.id = None;
        match result {
            Ok(ServerResult::CallToolResult(result)) => Ok(content::output(result)),
            Ok(ServerResult::EmptyResult(_)) => {
                Ok(content::output(CallToolResult::success(vec![])))
            }
            Ok(ServerResult::InputRequiredResult(_)) => Err(CallError::Failed(
                "The tool asks for input, which Parley does not support yet.".into(),
            )),
            Ok(_) => Err(CallError::Failed(unknown(
                "The server gave an answer that Parley does not understand.",
            ))),
            // What the server says about the call.
            Err(ServiceError::McpError(error)) => {
                let text = short(&self.hidden.redact(&error.message));
                Err(CallError::Failed(text))
            }
            Err(error) => Err(self.failed(server, &error)),
        }
    }
}

impl Caller {
    fn failed(&self, server: &str, error: &ServiceError) -> CallError {
        let text = match error {
            error if let Some(refusal) = self.hidden.refusal(error) => match refusal {
                Refusal::SignIn(challenge) => return CallError::SignIn(challenge),
                Refusal::Unauthorized => format!("{server}: {AUTH_REQUIRED}"),
            },
            ServiceError::Timeout { timeout } => {
                unknown(&format!("Tool timed out after {} s.", timeout.as_secs()))
            }
            ServiceError::TransportClosed | ServiceError::Cancelled { .. } => {
                if matches!(error, ServiceError::TransportClosed) {
                    self.was_closed.store(true, Ordering::Relaxed);
                }
                unknown(&format!("{server} stopped before it answered."))
            }
            error => {
                let text = short(&self.hidden.redact(&root(error)));
                unknown(&format!("{server}: {text}."))
            }
        };
        CallError::Failed(text)
    }
}

fn unknown(what: &str) -> String {
    format!("{what} {MAY_HAVE_RUN}")
}

/// Tells the server that nobody waits for the call.
struct CancelOnDrop {
    peer: Peer<RoleClient>,
    id: Option<RequestId>,
    runtime: Handle,
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        let Some(id) = self.id.take() else {
            return;
        };
        let peer = self.peer.clone();
        self.runtime.spawn(async move {
            let params =
                CancelledNotificationParam::new(Some(id), Some("Stopped by the user".into()));
            let _ = peer
                .send_notification(CancelledNotification::new(params).into())
                .await;
        });
    }
}

/// It knows the newest way to connect, but not its protocol version.
fn supports_initialize(error: &ClientInitializeError) -> bool {
    let ClientInitializeError::NoCompatibleProtocolVersion {
        server_supported, ..
    } = error
    else {
        return false;
    };
    server_supported.iter().any(ProtocolVersion::has_initialize)
}

fn is_closed(error: &ClientInitializeError) -> bool {
    match error {
        ClientInitializeError::ConnectionClosed(_) => true,
        ClientInitializeError::TransportError { error, .. } => {
            error.error.downcast_ref::<std::io::Error>().is_some()
        }
        ClientInitializeError::LegacyFallbackFailed { fallback, .. } => is_closed(fallback),
        _ => false,
    }
}

fn transport_error(error: &ClientInitializeError) -> Option<&(dyn Error + 'static)> {
    match error {
        ClientInitializeError::TransportError { error, .. } => Some(error),
        ClientInitializeError::LegacyFallbackFailed { fallback, .. } => transport_error(fallback),
        _ => None,
    }
}

/// For the user.
fn reason(error: &ClientInitializeError) -> String {
    match error {
        ClientInitializeError::LegacyFallbackFailed { fallback, .. } => reason(fallback),
        ClientInitializeError::JsonRpcError(error) => error.message.to_string(),
        error if is_closed(error) => "The server stopped while it was starting".into(),
        ClientInitializeError::TransportError { error, .. } => root(&*error.error),
        ClientInitializeError::ExpectedInitResponse(_)
        | ClientInitializeError::ExpectedInitResult(_) => {
            "The server does not answer like an MCP server".into()
        }
        error => error.to_string(),
    }
}

/// What is at the bottom of it, without the URL: that may have a key.
pub(crate) fn root(error: &(dyn Error + 'static)) -> String {
    let mut error = error;
    loop {
        // It does not name this one as its source.
        let http = error.downcast_ref::<StreamableHttpError<reqwest::Error>>();
        if let Some(StreamableHttpError::Client(client)) = http {
            error = client;
        }
        let Some(source) = error.source() else {
            break;
        };
        error = source;
    }
    let url = error
        .downcast_ref::<reqwest::Error>()
        .and_then(reqwest::Error::url);
    match url {
        Some(url) => error.to_string().replace(&format!(" for url ({url})"), ""),
        None => error.to_string(),
    }
}

pub(crate) fn short(text: &str) -> String {
    shortened(text, MAX_ERROR).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_of_the_server_is_searched_first() {
        let (own, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let name = if cfg!(windows) { "tool.exe" } else { "tool" };
        for dir in [&own, &other] {
            let program = std::env::current_exe().unwrap();
            std::fs::hard_link(&program, dir.path().join(name))
                .or_else(|_| std::fs::copy(&program, dir.path().join(name)).map(drop))
                .unwrap();
        }
        let env = |name: &str, dir: &Path| EnvVar {
            name: name.into(),
            value: Some(dir.to_string_lossy().into_owned()),
        };
        let found = |env: &[EnvVar], path: &Path| {
            let secret = [("PATH".to_owned(), own.path().display().to_string())];
            let secrets = Secrets::new(secret.into());
            let command = prepared(name, &[], None, env, &secrets, path.as_os_str());
            command.map(|command| command.program).ok()
        };
        let secret = [EnvVar {
            name: "PATH".into(),
            value: None,
        }];
        // Its changes would go unnoticed.
        let expected = other.path().join(name);
        assert_eq!(found(&secret, other.path()), Some(expected));
        let (own, other, none) = (own.path(), other.path(), Path::new("/none"));
        assert_eq!(found(&[env("PATH", own)], other), Some(own.join(name)));
        assert_eq!(found(&[env("PATH", none)], other), Some(other.join(name)));
        assert_eq!(found(&[env("MY_PATH", own)], other), Some(other.join(name)));
        assert_eq!(found(&[env("MY_PATH", own)], none), None);
    }

    #[tokio::test]
    async fn errors_do_not_have_the_url() {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let refused = client.get("http://127.0.0.1:1/mcp?key=abc").send().await;
        let refused = refused.unwrap_err();
        assert!(refused.to_string().contains("abc"));
        let text = root(&StreamableHttpError::Client(refused));
        assert!(text.contains("refused"), "{text}");

        let web = wiremock::MockServer::start().await;
        let answer = client.get(format!("{}/?key=abc", web.uri())).send().await;
        let status = answer.unwrap().error_for_status().unwrap_err();
        assert!(status.to_string().contains("abc"));
        let text = root(&StreamableHttpError::Client(status));
        assert!(text.contains("404") && !text.contains("abc"), "{text}");
    }

    #[test]
    fn schemas_are_objects_with_properties() {
        let empty = json!({"type": "object", "properties": {}});
        for (given, expected) in [
            (json!({}), empty.clone()),
            (json!({"type": "object"}), empty.clone()),
            (
                json!({"type": ["object", "null"], "properties": null}),
                empty,
            ),
            (
                json!({"properties": {"a": {}}, "required": ["a"]}),
                json!({"type": "object", "properties": {"a": {}}, "required": ["a"]}),
            ),
            (
                json!({"oneOf": [
                    {"properties": {"a": {"type": "string"}}},
                    {"properties": {"b": {"$ref": "#/oneOf/0/properties/a"}}},
                ]}),
                json!({
                    "type": "object",
                    "properties": {
                        "a": {"type": "string"},
                        "b": {"$ref": "#/$defs/part_1/oneOf/0/properties/a"},
                    },
                    "$defs": {"part_1": {"oneOf": [
                        {"properties": {"a": {"type": "string"}}},
                        {"properties": {"b": {"$ref": "#/$defs/part_1/oneOf/0/properties/a"}}},
                    ]}},
                }),
            ),
            (
                json!({
                    "properties": {"a": {"type": "string"}},
                    "required": ["a"],
                    "anyOf": [
                        {"properties": {"a": {}, "kind": {"const": "x"}, "b": {"anyOf": [{}]}}},
                        {"$ref": "#/$defs/y"},
                        {"$ref": "#/$defs/none"},
                        {"required": ["a"]},
                    ],
                    "not": {"required": ["b", "c"]},
                    "$defs": {"y": {
                        "allOf": [{"properties": {"c": {}}}, {"$ref": "#/$defs/y"}],
                        "properties": {"kind": {"const": "y"}},
                    }},
                }),
                json!({
                    "type": "object",
                    "properties": {
                        "a": {"type": "string"},
                        "b": {"anyOf": [{}]},
                        "c": {},
                        "kind": {"anyOf": [{"const": "x"}, {"const": "y"}]},
                    },
                    "required": ["a"],
                    "$defs": {"y": {
                        "allOf": [{"properties": {"c": {}}}, {"$ref": "#/$defs/y"}],
                        "properties": {"kind": {"const": "y"}},
                    }},
                }),
            ),
        ] {
            assert_eq!(schema(given.as_object().unwrap().clone()), expected);
        }
    }
}
