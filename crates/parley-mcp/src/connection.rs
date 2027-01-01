//! A connected server.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parley_core::mcp::{McpServer, McpTool, ToolCache, Transport};
use parley_core::tools::{ToolError, ToolOutput};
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
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{IntoTransport, StreamableHttpClientTransport};
use rmcp::{ClientHandler, RoleClient};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::output::Output;
use crate::process::{Command, Pipes, Process};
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
pub(crate) const AUTH_REQUIRED: &str = "Authentication required";

/// Why a server does not run; the text is for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub text: String,
    /// Trying again would not help.
    pub is_permanent: bool,
}

impl Failure {
    pub fn permanent(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_permanent: true,
        }
    }

    pub fn passing(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_permanent: false,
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
    ) -> Result<ToolOutput, ToolError>;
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
    /// See [`listen`].
    listener: JoinHandle<()>,
    process: Option<Process>,
}

impl Connection {
    /// `path`: where commands are searched. May take long, e.g. if `npx` downloads
    /// the server.
    pub async fn open(
        server: &McpServer,
        secrets: Secrets,
        path: &OsStr,
        output: &Arc<Output>,
    ) -> Result<Self, Failure> {
        let client = Client {
            tools_changed: Arc::default(),
        };
        let tools_changed = client.tools_changed.clone();
        let opened = match &server.transport {
            Transport::Stdio { .. } => {
                let start = async |mode| {
                    let (process, pipes) = start(server, &secrets, path)?;
                    let reader = (output.clone(), server.id.clone(), secrets.clone());
                    let stderr = pipes.stderr;
                    tokio::spawn(async move {
                        let (output, id, secrets) = reader;
                        output.read(&id, stderr, &secrets).await;
                    });
                    let transport = (pipes.stdout, pipes.stdin);
                    match serve(client.clone(), transport, mode).await {
                        Ok(service) => Ok((Some(process), service)),
                        Err(error) => {
                            process.stop().await;
                            Err(Refused::Serving(Box::new(error)))
                        }
                    }
                };
                match start(newest_first()).await {
                    Err(Refused::Serving(error)) if wants_initialize(&error) => {
                        start(ClientLifecycleMode::Initialize).await
                    }
                    result => result,
                }
            }
            Transport::Http { url, headers } => {
                let connect = async |mode| {
                    let transport = http(url, headers, &secrets)?;
                    let service = serve(client.clone(), transport, mode).await;
                    let service = service.map_err(|error| Refused::Serving(Box::new(error)))?;
                    Ok((None, service))
                };
                match connect(newest_first()).await {
                    Err(Refused::Serving(error)) if is_older(&error) => {
                        connect(ClientLifecycleMode::Initialize).await
                    }
                    result => result,
                }
            }
        };
        let (process, service) = opened.map_err(|refused| match refused {
            Refused::Starting(failure) => failure,
            Refused::Serving(error) if error.is_authorization_required() => {
                Failure::permanent(AUTH_REQUIRED)
            }
            Refused::Serving(error) => Failure::passing(short(&secrets.redact(&reason(&error)))),
        })?;
        let caller = Caller {
            peer: service.peer().clone(),
            secrets,
        };
        let ended = CancellationToken::new();
        let on_end = ended.clone().drop_guard();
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
                let text = short(&self.caller.secrets.redact(&root(&error)));
                Failure::passing(format!("Could not list the tools: {text}"))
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
                input_schema: schema(Value::Object(Arc::unwrap_or_clone(tool.input_schema))),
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
    let is_new = |version: &ProtocolVersion| !version.has_initialize();
    let info = peer.peer_info();
    if !info.is_some_and(|info| is_new(&info.protocol_version)) {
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
            Err(error) => tracing::debug!(target: "mcp", %error, "no news of changed tools"),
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

fn start(server: &McpServer, secrets: &Secrets, path: &OsStr) -> Result<(Process, Pipes), Failure> {
    let Transport::Stdio {
        command,
        args,
        cwd,
        env,
    } = &server.transport
    else {
        return Err(Failure::permanent("This server has no command"));
    };
    let home = || std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let cwd = match cwd {
        Some(cwd) => match cwd.to_str() {
            Some(text) => path::expanded(text).into(),
            None => cwd.clone(),
        },
        None => home(),
    };
    if !cwd.is_dir() {
        let text = format!("Working folder not found: {}", cwd.display());
        return Err(Failure::permanent(text));
    }
    let program = find(command, path, &cwd)?;
    let mut values = Vec::new();
    for var in env {
        let value = var.value.as_deref().or_else(|| secrets.get(&var.name));
        let Some(value) = value else {
            let text = format!("No value is stored for {}", var.name);
            return Err(Failure::permanent(text));
        };
        values.push((var.name.as_str(), value));
    }
    let command = Command {
        program: &program,
        args: args.iter().map(|arg| path::expanded(arg)).collect(),
        cwd: &cwd,
        env: values,
        path,
    };
    Process::spawn(&command).map_err(|error| {
        let text = secrets.redact(&error.to_string());
        Failure::permanent(format!("Cannot start {}: {text}", program.display()))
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

/// The transport has the header values; it follows redirects only to the same
/// origin, so nobody else gets them.
fn http(
    url: &str,
    headers: &[String],
    secrets: &Secrets,
) -> Result<StreamableHttpClientTransport<reqwest::Client>, Failure> {
    let parsed = url::Url::parse(url).map_err(|_| Failure::permanent("The URL is not valid"))?;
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
    let mut client = reqwest::Client::builder()
        .user_agent(concat!("parley/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(CONNECT_TIMEOUT)
        // Otherwise answers stall when a connection is used again (rmcp).
        .pool_max_idle_per_host(0)
        .redirect(same_origin);
    let is_local = match parsed.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if is_local {
        client = client.no_proxy();
    }
    let client = client
        .build()
        .map_err(|error| Failure::permanent(root(&error)))?;
    let config = StreamableHttpClientTransportConfig::with_uri(url).custom_headers(values);
    Ok(StreamableHttpClientTransport::with_client(client, config))
}

/// An object with properties: some providers refuse others.
fn schema(mut schema: Value) -> Value {
    if let Some(object) = schema.as_object_mut() {
        object.insert("type".into(), "object".into());
        let has_properties = object.get("properties").is_some_and(Value::is_object);
        if !has_properties {
            object.insert("properties".into(), Value::Object(serde_json::Map::new()));
        }
    }
    schema
}

/// Calls the tools of a server.
struct Caller {
    peer: Peer<RoleClient>,
    secrets: Secrets,
}

#[async_trait::async_trait]
impl Call for Caller {
    fn is_gone(&self) -> bool {
        self.peer.is_transport_closed()
    }

    async fn call(
        &self,
        server: &str,
        tool: String,
        input: Value,
        limit: Duration,
    ) -> Result<ToolOutput, ToolError> {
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
            Ok(ServerResult::InputRequiredResult(_)) => Err(ToolError::Failed(
                "The tool asks for input, which Parley does not support yet.".into(),
            )),
            Ok(_) => Err(unknown(
                "The server gave an answer that Parley does not understand.",
            )),
            // What the server says about the call.
            Err(ServiceError::McpError(error)) => Err(ToolError::Failed(short(&error.message))),
            Err(error) => Err(self.failed(server, &error)),
        }
    }
}

impl Caller {
    fn failed(&self, server: &str, error: &ServiceError) -> ToolError {
        match error {
            error if error.is_authorization_required() => {
                ToolError::Failed(format!("{server}: {AUTH_REQUIRED}"))
            }
            ServiceError::Timeout { timeout } => {
                unknown(&format!("Tool timed out after {} s.", timeout.as_secs()))
            }
            ServiceError::TransportClosed | ServiceError::Cancelled { .. } => {
                unknown(&format!("{server} stopped before it answered."))
            }
            error => {
                let text = short(&self.secrets.redact(&root(error)));
                unknown(&format!("{server}: {text}."))
            }
        }
    }
}

fn unknown(what: &str) -> ToolError {
    ToolError::Failed(format!("{what} {MAY_HAVE_RUN}"))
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

/// What `rmcp` does not do by itself: some older servers exit on a request they do not
/// know.
fn wants_initialize(error: &ClientInitializeError) -> bool {
    is_closed(error) || is_older(error)
}

/// It knows the newest way to connect, but not its protocol version.
fn is_older(error: &ClientInitializeError) -> bool {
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

/// What is at the bottom of it.
fn root(error: &dyn Error) -> String {
    let mut error = error;
    while let Some(source) = error.source() {
        error = source;
    }
    error.to_string()
}

fn short(text: &str) -> String {
    match text.char_indices().nth(MAX_ERROR) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
        ] {
            assert_eq!(schema(given), expected);
        }
    }
}
