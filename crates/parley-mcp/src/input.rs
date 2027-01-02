//! What servers ask for while they work: the reply of a model or input of the user. The
//! app shows each request and answers it.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use parley_core::domain::SessionId;
use parley_core::mcp::{McpServer, Offers, ServerId};
use parley_core::net::is_web;
use rmcp::model::{
    ClientCapabilities, ElicitationCapability, FormElicitationCapability, UrlElicitationCapability,
};
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::form::{FormSpec, form_spec};
use crate::manager::Event;
use crate::sampling::{Completion, SamplingRequest};

pub(crate) const SAMPLING: &str = "sampling/createMessage";
pub(crate) const ELICITATION: &str = "elicitation/create";
/// Of one server.
const MAX_SAMPLED: usize = 10;
const WINDOW: Duration = Duration::from_mins(1);
/// Of one tool call.
const MAX_SAMPLED_IN_CALL: usize = 5;
/// Of each server in [`WINDOW`], of any kind.
const MAX_ASKED: usize = 30;
/// Of one server: the user has to answer them.
const MAX_OPEN: usize = 10;
const MAX_MESSAGE: usize = 20 * 1024;
const MAX_URL: usize = 8 * 1024;
pub const CANCELLED_BY_SERVER: &str = "The server cancelled the request";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InputId(pub u64);

/// A request of a server. Not for the log: it has texts of chats.
#[derive(Clone, PartialEq)]
pub struct InputRequest {
    pub id: InputId,
    pub server: ServerId,
    /// The chat whose tool call made the server ask, if that is known.
    pub session: Option<SessionId>,
    pub kind: InputKind,
}

impl std::fmt::Debug for InputRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputRequest")
            .field("id", &self.id)
            .field("server", &self.server)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub enum InputKind {
    Sampling(SamplingRequest),
    Form {
        message: String,
        form: FormSpec,
    },
    /// Declined already: Parley cannot show the form.
    UnsupportedForm,
    Url(UrlRequest),
}

#[derive(Clone, PartialEq, Eq)]
pub struct UrlRequest {
    pub message: String,
    /// Shown and opened in this form, which has no hidden characters.
    pub url: url::Url,
    /// The server goes on only with the answer, so the user should be done in the
    /// browser before it is given.
    pub is_awaited: bool,
}

/// The user's.
#[derive(Clone, PartialEq)]
pub enum InputAnswer {
    Completion(Completion),
    /// No completion, for this reason.
    Refused(String),
    /// With the values of a form.
    Accepted(Option<Map<String, Value>>),
    Declined,
    Cancelled,
}

/// Not for the log either.
impl std::fmt::Debug for InputAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Completion(_) => "Completion",
            Self::Refused(_) => "Refused",
            Self::Accepted(_) => "Accepted",
            Self::Declined => "Declined",
            Self::Cancelled => "Cancelled",
        })
    }
}

impl InputAnswer {
    /// As the result of the request, or its error.
    pub(crate) fn to_result(&self, is_sampling: bool) -> Result<Value, String> {
        if is_sampling {
            return match self {
                Self::Completion(completion) => Ok(completion.to_result()),
                Self::Refused(reason) => Err(reason.clone()),
                Self::Accepted(_) | Self::Declined | Self::Cancelled => Err("Cancelled".into()),
            };
        }
        Ok(match self {
            Self::Accepted(Some(content)) => json!({"action": "accept", "content": content}),
            Self::Accepted(None) => json!({"action": "accept"}),
            Self::Declined => json!({"action": "decline"}),
            Self::Completion(_) | Self::Refused(_) | Self::Cancelled => {
                json!({"action": "cancel"})
            }
        })
    }
}

/// What the server is told that it may ask for.
pub(crate) fn capabilities(offers: Offers) -> ClientCapabilities {
    let mut capabilities = ClientCapabilities::default();
    if offers.sampling {
        capabilities.sampling = Some(rmcp::model::SamplingCapability::default());
    }
    if offers.elicitation {
        let modes = ElicitationCapability::new()
            .with_form(FormElicitationCapability::new())
            .with_url(UrlElicitationCapability::new());
        capabilities.elicitation = Some(modes);
    }
    capabilities
}

/// A tool call, read or prompt that runs.
#[derive(Debug)]
pub(crate) struct Scope {
    session: Option<SessionId>,
    sampled: AtomicUsize,
    /// The call is over.
    pub ended: CancellationToken,
}

impl Scope {
    pub fn new(session: Option<SessionId>) -> Self {
        Self {
            session,
            sampled: AtomicUsize::new(0),
            ended: CancellationToken::new(),
        }
    }
}

/// Passes the requests to the app and its answers back.
pub(crate) struct Broker {
    events: mpsc::UnboundedSender<Event>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    last: u64,
    servers: HashMap<ServerId, Offers>,
    open: HashMap<InputId, Open>,
    /// When each server asked for anything lately.
    asked: HashMap<ServerId, VecDeque<Instant>>,
    /// As above, for a model.
    sampled: HashMap<ServerId, VecDeque<Instant>>,
}

struct Open {
    server: ServerId,
    answer: oneshot::Sender<InputAnswer>,
}

impl State {
    fn check_limits(
        &mut self,
        server: &ServerId,
        scope: Option<&Scope>,
        is_sampling: bool,
    ) -> Result<(), String> {
        let open = self.open.values().filter(|open| open.server == *server);
        if open.count() >= MAX_OPEN {
            return Err("Too many open requests".into());
        }
        let limited = || Err("Rate limit exceeded".into());
        let recent = |times: &mut VecDeque<Instant>| {
            times.retain(|at| at.elapsed() < WINDOW);
            times.len()
        };
        if recent(self.asked.entry(server.clone()).or_default()) >= MAX_ASKED {
            return limited();
        }
        if !is_sampling {
            return Ok(());
        }
        let sampled = recent(self.sampled.entry(server.clone()).or_default());
        let in_call = scope.map_or(0, |scope| scope.sampled.load(Ordering::Relaxed));
        if sampled >= MAX_SAMPLED || in_call >= MAX_SAMPLED_IN_CALL {
            return limited();
        }
        Ok(())
    }
}

impl Broker {
    pub fn new(events: mpsc::UnboundedSender<Event>) -> Arc<Self> {
        Arc::new(Self {
            events,
            state: Mutex::default(),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, event: Event) {
        // The app is gone: nobody has to know.
        let _ = self.events.send(event);
    }

    /// From now on only these may ask, and only for what is turned on.
    pub fn configure(&self, servers: &[McpServer]) {
        let offers = servers.iter();
        let offers = offers.map(|server| (server.id.clone(), server.offers()));
        let mut state = self.state();
        state.servers = offers.collect();
        let State {
            servers,
            asked,
            sampled,
            ..
        } = &mut *state;
        for times in [asked, sampled] {
            times.retain(|id, _| servers.contains_key(id));
        }
    }

    /// Nothing happens if nobody waits for it any more.
    pub fn answer(&self, id: InputId, answer: InputAnswer) {
        let open = self.state().open.remove(&id);
        if let Some(open) = open {
            let _ = open.answer.send(answer);
        }
    }

    /// Asks the user. `scope`: the call the server works on. `is_retried`: the server
    /// gets the answer with the call when it is made again. `gone`: nobody wants the
    /// answer any more; whether the server decided so. Dropping the future takes the request back.
    ///
    /// The error is for the server; it is shown to the user too.
    pub async fn ask(
        self: &Arc<Self>,
        server: &ServerId,
        scope: Option<&Scope>,
        (method, params): (&str, &Value),
        is_retried: bool,
        gone: impl Future<Output = bool> + Send,
    ) -> Result<Value, String> {
        let is_sampling = method == SAMPLING;
        {
            let mut state = self.state();
            let is_offered = state
                .servers
                .get(server)
                .is_some_and(|offers| match method {
                    SAMPLING => offers.sampling,
                    ELICITATION => offers.elicitation,
                    _ => false,
                });
            if !is_offered {
                return Err(format!("Parley does not offer {method} to this server"));
            }
            // Before images are decoded; `register` counts the request.
            state.check_limits(server, scope, is_sampling)?;
        }
        let kind = if is_sampling {
            InputKind::Sampling(SamplingRequest::from_params(params)?)
        } else {
            elicitation(params, is_retried)?
        };
        let (request, answer) = self.register(server, scope, kind)?;
        let id = request.id;
        let mut guard = Guard {
            broker: self.clone(),
            id,
            by_server: false,
        };
        // Counts only, never the content.
        tracing::info!(target: "mcp", %server, method, id = id.0, "a server asks for input");
        self.send(Event::Input(Box::new(request)));
        tokio::select! {
            biased;
            answer = answer => match answer {
                Ok(answer) => answer.to_result(is_sampling),
                Err(_) => Err("Cancelled".into()),
            },
            by_server = gone => {
                guard.by_server = by_server;
                Err(CANCELLED_BY_SERVER.into())
            }
        }
    }

    /// Counts the request, if the limits allow it.
    fn register(
        &self,
        server: &ServerId,
        scope: Option<&Scope>,
        kind: InputKind,
    ) -> Result<(InputRequest, oneshot::Receiver<InputAnswer>), String> {
        let mut state = self.state();
        let is_sampling = matches!(kind, InputKind::Sampling(_));
        state.check_limits(server, scope, is_sampling)?;
        let asked = state.asked.entry(server.clone()).or_default();
        asked.push_back(Instant::now());
        if is_sampling {
            let sampled = state.sampled.entry(server.clone()).or_default();
            sampled.push_back(Instant::now());
            if let Some(scope) = scope {
                scope.sampled.fetch_add(1, Ordering::Relaxed);
            }
        }
        state.last += 1;
        let id = InputId(state.last);
        let (sender, receiver) = oneshot::channel();
        let open = Open {
            server: server.clone(),
            answer: sender,
        };
        state.open.insert(id, open);
        let request = InputRequest {
            id,
            server: server.clone(),
            session: scope.and_then(|scope| scope.session),
            kind,
        };
        Ok((request, receiver))
    }
}

/// Takes the request back if it was not answered.
struct Guard {
    broker: Arc<Broker>,
    id: InputId,
    by_server: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let was_open = self.broker.state().open.remove(&self.id).is_some();
        if was_open {
            self.broker.send(Event::InputClosed {
                id: self.id,
                by_server: self.by_server,
            });
        }
    }
}

fn elicitation(params: &Value, is_retried: bool) -> Result<InputKind, String> {
    let message = params["message"].as_str().unwrap_or_default();
    let too_long = || Err("The request is too long".to_owned());
    if message.len() > MAX_MESSAGE {
        return too_long();
    }
    let message = message.to_owned();
    match params["mode"].as_str() {
        None | Some("form") => Ok(match form_spec(&params["requestedSchema"]) {
            Ok(form) => InputKind::Form { message, form },
            Err(_) => InputKind::UnsupportedForm,
        }),
        Some("url") => {
            let url = params["url"].as_str().unwrap_or_default();
            if url.len() > MAX_URL {
                return too_long();
            }
            let parsed = url::Url::parse(url).ok().filter(is_web);
            let parsed = parsed.ok_or("Parley opens only http and https URLs")?;
            Ok(InputKind::Url(UrlRequest {
                message,
                url: parsed,
                is_awaited: is_retried,
            }))
        }
        Some(_) => Err("Unsupported kind of request".into()),
    }
}

#[cfg(test)]
mod tests {
    use std::future::pending;

    use parley_core::mcp::{SamplingPolicy, Transport};
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;

    fn server() -> McpServer {
        let transport = Transport::Http {
            url: "https://a".into(),
            headers: vec![],
            client: parley_core::mcp::OAuthClient::default(),
        };
        let mut server = McpServer::new("Files", transport);
        server.id = "s".into();
        server
    }

    fn broker(server: &McpServer) -> (Arc<Broker>, UnboundedReceiver<Event>) {
        let (events, receiver) = mpsc::unbounded_channel();
        let broker = Broker::new(events);
        broker.configure(std::slice::from_ref(server));
        (broker, receiver)
    }

    fn prompt() -> Value {
        json!({
            "messages": [{"role": "user", "content": {"type": "text", "text": "hi"}}],
            "maxTokens": 9,
        })
    }

    fn form() -> Value {
        let schema = json!({"type": "object", "properties": {"a": {"type": "string"}}});
        json!({"message": "Who?", "requestedSchema": schema})
    }

    /// Asks and gives this answer.
    async fn answered(
        broker: &Arc<Broker>,
        events: &mut UnboundedReceiver<Event>,
        scope: Option<&Scope>,
        request: (&str, &Value),
        answer: InputAnswer,
    ) -> Result<Value, String> {
        let id = "s".into();
        let answering = async {
            if let Some(Event::Input(request)) = events.recv().await {
                broker.answer(request.id, answer);
            }
        };
        let ask = broker.ask(&id, scope, request, false, pending());
        tokio::pin!(ask);
        tokio::select! {
            biased;
            result = &mut ask => result,
            () = answering => ask.await,
        }
    }

    #[test]
    fn capabilities_follow_the_settings() {
        let server = server();
        let declared = |server: &McpServer| {
            let capabilities = capabilities(server.offers());
            serde_json::to_value(capabilities).unwrap()
        };
        let all = json!({"sampling": {}, "elicitation": {"form": {}, "url": {}}});
        assert_eq!(declared(&server), all);
        let always = McpServer {
            sampling: SamplingPolicy::AlwaysAllow,
            ..server.clone()
        };
        assert_eq!(declared(&always), all);
        let quiet = McpServer {
            sampling: SamplingPolicy::Off,
            elicitation: false,
            ..server
        };
        assert_eq!(declared(&quiet), json!({}));
    }

    #[tokio::test]
    async fn answers_reach_the_server() {
        let (broker, mut events) = broker(&server());
        let content = Map::from_iter([("a".to_owned(), json!("b"))]);
        for (answer, expected) in [
            (
                InputAnswer::Accepted(Some(content)),
                json!({"action": "accept", "content": {"a": "b"}}),
            ),
            (InputAnswer::Declined, json!({"action": "decline"})),
            (InputAnswer::Cancelled, json!({"action": "cancel"})),
        ] {
            let request = (ELICITATION, &form());
            let result = answered(&broker, &mut events, None, request, answer).await;
            assert_eq!(result, Ok(expected));
        }
        let refused = InputAnswer::Refused("User rejected sampling request".into());
        for (answer, expected) in [
            (refused, "User rejected sampling request"),
            (InputAnswer::Cancelled, "Cancelled"),
        ] {
            let request = (SAMPLING, &prompt());
            let result = answered(&broker, &mut events, None, request, answer).await;
            assert_eq!(result, Err(expected.into()));
        }
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn what_is_not_offered_is_refused_without_asking() {
        let quiet = McpServer {
            sampling: SamplingPolicy::Off,
            elicitation: false,
            ..server()
        };
        let (broker, mut events) = broker(&quiet);
        for request in [
            (SAMPLING, &prompt()),
            (ELICITATION, &form()),
            ("roots/list", &Value::Null),
        ] {
            let result = broker.ask(&quiet.id, None, request, false, pending()).await;
            assert!(result.unwrap_err().contains("does not offer"));
        }
        broker.configure(&[server()]);
        let file = json!({"mode": "url", "message": "", "url": "file:///etc/passwd"});
        let request = (ELICITATION, &file);
        let result = broker.ask(&quiet.id, None, request, false, pending()).await;
        assert!(result.unwrap_err().contains("only http"));
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn unsupported_forms_are_declined_with_a_notice() {
        let (broker, mut events) = broker(&server());
        let schema = json!({"type": "object", "properties": {"a": {"type": "object"}}});
        let params = json!({"message": "m", "requestedSchema": schema});
        let request = (ELICITATION, &params);
        let server = "s".into();
        let asking = broker.ask(&server, None, request, false, pending());
        // The app tells the user first.
        let declining = async {
            let Some(Event::Input(request)) = events.recv().await else {
                panic!("no notice");
            };
            assert!(request.kind == InputKind::UnsupportedForm);
            broker.answer(request.id, InputAnswer::Declined);
        };
        let (result, ()) = tokio::join!(asking, declining);
        assert_eq!(result, Ok(json!({"action": "decline"})));
        assert!(events.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn sampling_is_limited() {
        let (broker, mut events) = broker(&server());
        let refused = || InputAnswer::Refused("no".into());
        let limited: Result<Value, String> = Err("Rate limit exceeded".into());
        let params = prompt();
        let request = (SAMPLING, &params);
        // Of each call.
        let scope = Scope::new(Some(SessionId::generate()));
        for _ in 0..MAX_SAMPLED_IN_CALL {
            let result = answered(&broker, &mut events, Some(&scope), request, refused()).await;
            assert_eq!(result, Err("no".into()));
        }
        let result = answered(&broker, &mut events, Some(&scope), request, refused()).await;
        assert_eq!(result, limited);
        // Of the server.
        tokio::time::advance(Duration::from_secs(30)).await;
        for _ in MAX_SAMPLED_IN_CALL..MAX_SAMPLED {
            let result = answered(&broker, &mut events, None, request, refused()).await;
            assert_eq!(result, Err("no".into()));
        }
        let result = answered(&broker, &mut events, None, request, refused()).await;
        assert_eq!(result, limited);
        // Input of the user is not limited so.
        let form = form();
        let form = (ELICITATION, &form);
        let result = answered(&broker, &mut events, None, form, InputAnswer::Declined).await;
        assert!(result.is_ok());
        tokio::time::advance(Duration::from_secs(30)).await;
        let result = answered(&broker, &mut events, None, request, refused()).await;
        assert_eq!(result, Err("no".into()));
        // Nor can forms follow each other without end.
        tokio::time::advance(WINDOW).await;
        for is_allowed in (0..=MAX_ASKED).map(|index| index < MAX_ASKED) {
            let asking = broker
                .ask(&"s".into(), None, form, false, async { false })
                .await;
            assert_eq!(asking == limited, !is_allowed);
        }
    }

    #[tokio::test]
    async fn requests_are_taken_back() {
        let (broker, mut events) = broker(&server());
        let (id, params) = ("s".into(), form());
        let request = (ELICITATION, &params);
        let by_server = broker.ask(&id, None, request, false, async {
            tokio::task::yield_now().await;
            true
        });
        assert_eq!(by_server.await, Err(CANCELLED_BY_SERVER.into()));
        let asking = broker.ask(&id, None, request, false, pending());
        let limit = Duration::from_millis(1);
        assert!(tokio::time::timeout(limit, asking).await.is_err());
        for by_server in [true, false] {
            let Some(Event::Input(request)) = events.recv().await else {
                panic!("no request");
            };
            let closed = Event::InputClosed {
                id: request.id,
                by_server,
            };
            assert_eq!(events.recv().await, Some(closed));
            broker.answer(request.id, InputAnswer::Declined);
        }
        // A server cannot fill the screen.
        let mut asking: Vec<_> = (0..MAX_OPEN)
            .map(|_| Box::pin(broker.ask(&id, None, request, false, pending())))
            .collect();
        for ask in &mut asking {
            assert!(futures::poll!(ask).is_pending());
        }
        let result = broker.ask(&id, None, request, false, pending()).await;
        assert_eq!(result, Err("Too many open requests".into()));
    }
}
