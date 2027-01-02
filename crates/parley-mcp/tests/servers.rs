//! With real servers: processes and HTTP.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parley_core::Redacted;
use parley_core::attachment::{Data, Item};
use parley_core::domain::{McpSource, Role, SessionId};
use parley_core::llm::StopReason;
use parley_core::mcp::{
    EnvVar, McpServer, OAuthClient, SamplingPolicy, ServerId, ToolOverrides, Transport,
};
use parley_core::tools::{ToolContent, ToolError, ToolOutput, ToolRegistry as _};
use parley_mcp::{
    ChatServer, Completed, Completion, Event, InputAnswer, InputKind, InputRequest, Mcp,
    PromptContent, PromptMessage, SearchPath, SecretSource, Secrets, ServerStatus, sampling,
};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::timeout;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

mod common;

const LIMIT: Duration = Duration::from_secs(30);

struct Kept(Secrets);

#[async_trait::async_trait]
impl SecretSource for Kept {
    async fn load(&self, _server: &ServerId) -> Result<Secrets, String> {
        Ok(self.0.clone())
    }

    async fn load_sign_in(&self, _server: &ServerId) -> Result<Option<Redacted<String>>, String> {
        Ok(None)
    }

    async fn save_sign_in(
        &self,
        _server: &ServerId,
        _item: Option<Redacted<String>>,
    ) -> Result<(), String> {
        unreachable!("nobody signs in here")
    }
}

fn mcp(server: &McpServer, secrets: &[(&str, &str)]) -> (Mcp, UnboundedReceiver<Event>) {
    let own = |(name, value): &(&str, &str)| ((*name).into(), (*value).into());
    let secrets: BTreeMap<String, String> = secrets.iter().map(own).collect();
    let (mcp, events) = Mcp::new(Arc::new(Kept(Secrets::new(secrets))), SearchPath::Process);
    mcp.configure(std::slice::from_ref(server));
    (mcp, events)
}

/// Built with the tests.
fn program() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let name = format!("examples/echo_server{}", std::env::consts::EXE_SUFFIX);
    // How deep the test is depends on the version of Cargo.
    let mut programs = test.ancestors().map(|folder| folder.join(&name));
    let built = programs.find(|program| program.is_file());
    built.expect("echo_server, which `cargo test` builds")
}

fn stdio(args: &[&str]) -> McpServer {
    let transport = Transport::Stdio {
        command: program().display().to_string(),
        args: args.iter().map(|&arg| arg.to_owned()).collect(),
        cwd: None,
        env: vec![],
    };
    approved(McpServer::new("Echo", transport))
}

fn approved(mut server: McpServer) -> McpServer {
    server.approved_command = Some(server.identity());
    server
}

async fn call(mcp: &Mcp, tool: &str, input: Value) -> Result<ToolOutput, ToolError> {
    let name = format!("echo__{tool}");
    let tools = mcp.tools(&ToolOverrides::default());
    let tool = tools.iter().find(|tool| tool.spec.name == name);
    let origin = &tool.expect("the tool is offered").origin;
    let call = mcp.call(SessionId::generate(), &name, origin, input);
    timeout(LIMIT, call).await.expect("the call ends")
}

fn failed(text: &str) -> Result<ToolOutput, ToolError> {
    Err(ToolError::Failed(text.into()))
}

fn text(output: Result<ToolOutput, ToolError>) -> String {
    match &output.unwrap().content[..] {
        [ToolContent::Text(text)] => text.clone(),
        other => panic!("{other:?}"),
    }
}

fn names(mcp: &Mcp) -> Vec<String> {
    let tools = mcp.tools(&ToolOverrides::default());
    tools.iter().map(|tool| tool.spec.name.clone()).collect()
}

async fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < LIMIT, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// What every server has to do, however it is connected.
async fn check_tools(mcp: &Mcp, server: &McpServer) {
    mcp.prepare(&ToolOverrides::default()).await;
    assert_eq!(mcp.status(&server.id), ServerStatus::Running);
    assert_eq!(names(mcp).len(), 12, "{:?}", names(mcp));
    let tools = mcp.tools(&ToolOverrides::default());
    let schema = json!({"type": "object", "properties": {}});
    assert_eq!(tools[0].spec.input_schema, schema);

    assert_eq!(text(call(mcp, "echo", json!({"text": "hi"})).await), "hi");
    let output = call(mcp, "fail", json!({})).await.unwrap();
    assert!(output.is_error);
    assert_eq!(
        call(mcp, "refuse", json!({})).await,
        failed("bad arguments")
    );
    let image = call(mcp, "image", json!({})).await.unwrap();
    assert!(matches!(&image.content[..], [ToolContent::Image { bytes, .. }] if bytes.len() == 4));

    // Progress makes the limit of 1 s start again.
    let slow = call(mcp, "progress", json!({"steps": 4, "ms": 400})).await;
    assert_eq!(text(slow), "done");
    let late = call(mcp, "sleep", json!({"ms": 20_000})).await;
    let expected = "Tool timed out after 1 s. The tool may have run.";
    assert_eq!(late, failed(expected));

    let resources = mcp.resources(&server.id).await.unwrap();
    let uris: Vec<_> = resources.resources.items.iter().map(|r| &*r.uri).collect();
    let known = ["file:///notes.md", "file:///logo.png", "file:///locked"];
    assert_eq!(uris, known);
    assert!(!resources.resources.is_cut);
    assert_eq!(resources.templates.items[0].uri, "memo://{topic}/{page}");
    let again = mcp.resources(&server.id).await.unwrap();
    assert!(Arc::ptr_eq(&resources, &again), "not asked again");
    let prompts = mcp.prompts(&server.id).await.unwrap();
    assert_eq!(prompts.items.len(), 5);
    assert!(prompts.items[0].arguments[0].is_required);

    assert_eq!(text(call(mcp, "grow", json!({})).await), "grown");
    until("the new tool", || names(mcp).contains(&"echo__new".into())).await;
    let start = Instant::now();
    loop {
        let resources = mcp.resources(&server.id).await.unwrap();
        let prompts = mcp.prompts(&server.id).await.unwrap();
        if resources.resources.items.len() == 4 && prompts.items.len() == 6 {
            break;
        }
        assert!(start.elapsed() < LIMIT, "the new resource and prompt");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn bytes(item: &Item) -> usize {
    match &item.data {
        Data::Bytes(bytes) => bytes.len(),
        Data::Text(text) => panic!("{text}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn resources_and_prompts_are_read() {
    let server = stdio(&[]);
    let id = &server.id;
    let (mcp, mut events) = mcp(&server, &[]);
    let servers = mcp.servers(&ToolOverrides::default());
    assert_eq!(
        servers,
        [ChatServer {
            id: id.clone(),
            name: "Echo".into(),
            slug: "echo".into(),
            status: ServerStatus::Stopped,
            has_resources: true,
            has_prompts: true,
        }]
    );
    // Starts the server.
    let items = mcp.read(id, "file:///notes.md".into(), "notes").await;
    let items: Vec<_> = items.unwrap().into_iter().map(Result::unwrap).collect();
    let names: Vec<_> = items.iter().map(|item| &*item.file_name).collect();
    assert_eq!(names, ["notes.md", "more.txt"]);
    assert_eq!(items[0].data, Data::Text("# Notes".into()));
    let source = McpSource::McpResource {
        server_id: id.clone(),
        uri: "file:///notes.md".into(),
        mime_type: Some("text/markdown".into()),
    };
    assert_eq!(items[0].source, Some(source));
    let logo = mcp.read(id, "file:///logo.png".into(), "logo").await;
    assert!(bytes(logo.unwrap()[0].as_ref().unwrap()) > 60);
    let missing = mcp.read(id, "file:///x".into(), "x").await;
    assert_eq!(missing, Err("Echo: no such resource".into()));

    let arguments = vec![("name".into(), "Ann".into())];
    let greeting = mcp.prompt(id, "greet".into(), arguments).await.unwrap();
    let expected = PromptMessage {
        role: Role::User,
        content: PromptContent::Text(r#"Greet {"name":"Ann"}"#.into()),
    };
    assert_eq!(greeting, [expected]);
    let talk = mcp.prompt(id, "talk".into(), vec![]).await.unwrap();
    let roles: Vec<_> = talk.iter().map(|message| message.role).collect();
    assert_eq!(roles, [Role::User, Role::Assistant, Role::User]);

    let content = json!({"code": "1"}).as_object().cloned();
    let expected = r#"{"action":"accept","content":{"code":"1"}}"#;
    let answering = async |events: &mut UnboundedReceiver<Event>| {
        let request = asked(events).await;
        assert_eq!(request.session, None);
        mcp.answer_input(request.id, InputAnswer::Accepted(content.clone()));
    };
    let locked = mcp.read(id, "file:///locked".into(), "locked");
    let (locked, ()) = tokio::join!(locked, answering(&mut events));
    let locked = locked.unwrap().remove(0).unwrap();
    assert_eq!(locked.data, Data::Text(expected.into()));
    let locked = mcp.prompt(id, "locked".into(), vec![]);
    let (locked, ()) = tokio::join!(locked, answering(&mut events));
    assert_eq!(
        locked.unwrap()[0].content,
        PromptContent::Text(expected.into())
    );

    let page = Completion {
        of: Completed::Template("memo://{topic}/{page}".into()),
        argument: "page".into(),
        value: "4".into(),
        earlier: vec![("topic".into(), "rust".into())],
    };
    let values = mcp.complete(id, page).await.unwrap();
    assert_eq!(values, ["41", "ref/resource:page topic=rust"]);
    let name = Completion {
        of: Completed::Prompt("greet".into()),
        argument: "name".into(),
        value: String::new(),
        earlier: vec![],
    };
    let values = mcp.complete(id, name).await.unwrap();
    assert_eq!(values, ["1", "ref/prompt:name"]);

    // Known only while it runs.
    let before = mcp.resources(id).await.unwrap();
    mcp.stop(id);
    let after = mcp.resources(id).await.unwrap();
    assert!(!Arc::ptr_eq(&before, &after));
    let mut unused = ToolOverrides::default();
    unused.set_server(&server, false);
    assert_eq!(mcp.servers(&unused), []);
    mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_outdated_is_used() {
    let server = stdio(&["--silent"]);
    let id = &server.id;
    let (mcp, _events) = mcp(&server, &[]);
    for (count, has_grown) in [(3, "false"), (4, "true")] {
        let resources = mcp.resources(id).await.unwrap();
        assert_eq!(resources.resources.items.len(), count);
        assert_eq!(mcp.prompts(id).await.unwrap().items.len(), count + 2);
        let read = mcp.read(id, "memo://grown".into(), "grown").await.unwrap();
        let expected = Data::Text(has_grown.into());
        assert_eq!(read[0].as_ref().unwrap().data, expected);
        assert_eq!(text(call(&mcp, "grow", json!({})).await), "grown");
    }
    mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn endless_lists_are_cut() {
    let server = stdio(&["--endless"]);
    let (mcp, _events) = mcp(&server, &[]);
    let resources = mcp.resources(&server.id).await.unwrap();
    assert_eq!(resources.resources.items.len(), 30);
    assert!(resources.resources.is_cut);
    mcp.shutdown().await;
}

fn quick(server: McpServer) -> McpServer {
    McpServer {
        timeout_s: 1,
        ..server
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn processes_of_each_protocol() {
    for args in [
        &[][..],
        &["--old"],
        &["--old", "--discover"],
        &["--exit-on-unknown"],
    ] {
        let server = quick(stdio(args));
        let (mcp, _events) = mcp(&server, &[]);
        check_tools(&mcp, &server).await;
        let output = || mcp.output(&server.id);
        until("the cancelled call", || {
            output().contains(&"cancelled".into())
        })
        .await;
        mcp.shutdown().await;
        assert_eq!(mcp.status(&server.id), ServerStatus::Stopped, "{args:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn http_of_each_protocol() {
    for (is_old, can_discover) in [(false, true), (true, false), (true, true)] {
        let echo = common::Echo {
            is_old,
            can_discover,
            ..Default::default()
        };
        let service = StreamableHttpService::new(
            move || Ok(echo.clone()),
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let router = axum::Router::new().nest_service("/mcp", service);
        let serving = tokio::spawn(async move { axum::serve(listener, router).await });

        let transport = Transport::Http {
            url,
            headers: vec![],
            client: OAuthClient::default(),
        };
        let server = quick(McpServer::new("Echo", transport));
        let (mcp, _events) = mcp(&server, &[]);
        check_tools(&mcp, &server).await;
        mcp.shutdown().await;
        serving.abort();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn http_sends_headers_that_may_be_refused() {
    let plain = ResponseTemplate::new(401).set_body_json(json!({"error": "bad key"}));
    let challenge = ResponseTemplate::new(401).insert_header("www-authenticate", "Bearer");
    for refused in [plain, challenge] {
        let web = MockServer::start().await;
        Mock::given(any()).respond_with(refused).mount(&web).await;
        let server = with_key(&web);
        let (mcp, _events) = mcp(&server, &[("Authorization", "Bearer abc")]);
        let result = timeout(LIMIT, mcp.test(&server.id)).await.unwrap();
        assert_eq!(result, Err("Authentication required".into()));
        let requests = web.received_requests().await.unwrap();
        assert!(!requests.is_empty());
        for request in requests {
            assert_eq!(request.headers["authorization"], "Bearer abc");
        }
        // Another try would not help.
        let start = Instant::now();
        mcp.prepare(&ToolOverrides::default()).await;
        assert!(start.elapsed() < Duration::from_secs(1));
        let failed = ServerStatus::Failed("Authentication required".into());
        assert_eq!(mcp.status(&server.id), failed);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_headers_wants_a_sign_in() {
    let plain = ResponseTemplate::new(401).set_body_json(json!({"error": "who?"}));
    let challenge = ResponseTemplate::new(401).insert_header("www-authenticate", "Bearer");
    for refused in [plain, challenge] {
        let web = MockServer::start().await;
        Mock::given(any()).respond_with(refused).mount(&web).await;
        let mut server = with_key(&web);
        if let Transport::Http { headers, .. } = &mut server.transport {
            headers.clear();
        }
        let (mcp, _events) = mcp(&server, &[]);
        let result = timeout(LIMIT, mcp.test(&server.id)).await.unwrap();
        assert_eq!(result, Err("Sign-in required".into()));
        assert_eq!(mcp.status(&server.id), ServerStatus::SignInRequired);
    }
}

/// The key is refused only after the start.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_call_was_not_run() {
    let web = MockServer::start().await;
    let answer = |request: &Request| {
        let request: Value = request.body_json().unwrap_or_default();
        let result = match request["method"].as_str() {
            Some("initialize") => json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fake", "version": "1"},
            }),
            Some("tools/list") => json!({
                "tools": [{"name": "echo", "inputSchema": {"type": "object"}}],
            }),
            Some("tools/call") => return ResponseTemplate::new(401).set_body_string("expired"),
            Some("server/discover") => return ResponseTemplate::new(400),
            Some(_) => return ResponseTemplate::new(202),
            None => return ResponseTemplate::new(405),
        };
        let answer = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
        ResponseTemplate::new(200).set_body_json(answer)
    };
    Mock::given(any()).respond_with(answer).mount(&web).await;
    let server = with_key(&web);
    let (mcp, _events) = mcp(&server, &[("Authorization", "Bearer abc")]);
    mcp.prepare(&ToolOverrides::default()).await;
    let refused = failed("Echo: Authentication required");
    assert_eq!(call(&mcp, "echo", json!({})).await, refused);
    mcp.shutdown().await;
}

fn with_key(web: &MockServer) -> McpServer {
    let transport = Transport::Http {
        url: web.uri(),
        headers: vec!["Authorization".into()],
        client: OAuthClient::default(),
    };
    McpServer::new("Echo", transport)
}

/// Header values must not reach another server.
#[tokio::test(flavor = "multi_thread")]
async fn http_does_not_follow_to_other_servers() {
    let (web, other) = (MockServer::start().await, MockServer::start().await);
    let moved = ResponseTemplate::new(307).insert_header("location", other.uri());
    Mock::given(any()).respond_with(moved).mount(&web).await;
    let transport = Transport::Http {
        url: web.uri(),
        headers: vec!["X-Key".into()],
        client: OAuthClient::default(),
    };
    let server = McpServer::new("Echo", transport);
    let (mcp, _events) = mcp(&server, &[("X-Key", "abc")]);
    let result = timeout(LIMIT, mcp.test(&server.id)).await.unwrap();
    assert!(result.is_err(), "{result:?}");
    assert!(other.received_requests().await.unwrap().is_empty());
}

/// The next one of the server.
async fn asked(events: &mut UnboundedReceiver<Event>) -> InputRequest {
    loop {
        let event = timeout(LIMIT, events.recv()).await;
        if let Event::Input(request) = event.expect("a request").unwrap() {
            return *request;
        }
    }
}

fn form() -> Value {
    let schema = json!({
        "type": "object",
        "properties": {"name": {"type": "string"}},
        "required": ["name"],
    });
    let params = json!({"mode": "form", "message": "Who?", "requestedSchema": schema});
    json!({"method": "elicitation/create", "params": params})
}

fn sampled() -> Value {
    let message = json!({"role": "user", "content": {"type": "text", "text": "Hello"}});
    let params = json!({"messages": [message], "maxTokens": 50});
    json!({"method": "sampling/createMessage", "params": params})
}

fn url() -> Value {
    let params = json!({
        "mode": "url",
        "message": "Sign in",
        "url": "https://example.com/in",
        "elicitationId": "1",
    });
    json!({"method": "elicitation/create", "params": params})
}

#[tokio::test(flavor = "multi_thread")]
async fn servers_ask_for_input() {
    let content = json!({"name": "Ann"}).as_object().cloned();
    let completion = sampling::Completion {
        text: "Hi".into(),
        model: "some".into(),
        stop_reason: StopReason::EndTurn,
    };
    let completed = json!({
        "role": "assistant",
        "content": {"type": "text", "text": "Hi"},
        "model": "some",
        "stopReason": "endTurn",
    });
    let refusal = "User rejected sampling request";
    for args in [&[][..], &["--old"]] {
        let is_old = !args.is_empty();
        let server = quick(stdio(args));
        let (mcp, mut events) = mcp(&server, &[]);
        mcp.prepare(&ToolOverrides::default()).await;
        for (request, answer, expected) in [
            (
                form(),
                InputAnswer::Accepted(content.clone()),
                Some(json!({"action": "accept", "content": {"name": "Ann"}})),
            ),
            (
                form(),
                InputAnswer::Declined,
                Some(json!({"action": "decline"})),
            ),
            (
                url(),
                InputAnswer::Accepted(None),
                Some(json!({"action": "accept"})),
            ),
            (
                url(),
                InputAnswer::Cancelled,
                Some(json!({"action": "cancel"})),
            ),
            (
                sampled(),
                InputAnswer::Completion(completion.clone()),
                Some(completed.clone()),
            ),
            (sampled(), InputAnswer::Refused(refusal.into()), None),
        ] {
            let what = format!("{args:?} {request} {answer:?}");
            let answering = async {
                let request = asked(&mut events).await;
                assert!(request.session.is_some());
                if let InputKind::Url(url) = &request.kind {
                    assert_eq!(url.is_awaited, !is_old);
                }
                // The limit of the call is 1 s.
                tokio::time::sleep(Duration::from_millis(1200)).await;
                mcp.answer_input(request.id, answer);
            };
            let (result, ()) = tokio::join!(call(&mcp, "ask", request), answering);
            match expected {
                Some(expected) => {
                    let result: Value = serde_json::from_str(&text(result)).unwrap();
                    assert_eq!(result, expected, "{what}");
                }
                // An answer of the new kind cannot be an error.
                None if is_old => {
                    let result = text(result);
                    assert!(result.contains(refusal), "{what}: {result}");
                }
                None => assert_eq!(result, failed(refusal), "{what}"),
            }
        }
        mcp.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn servers_do_not_ask_forever() {
    let server = stdio(&[]);
    let (mcp, mut events) = mcp(&server, &[]);
    mcp.prepare(&ToolOverrides::default()).await;
    let mut request = form();
    request["endless"] = true.into();
    let answering = async {
        for _ in 0..10 {
            let request = asked(&mut events).await;
            mcp.answer_input(request.id, InputAnswer::Declined);
        }
    };
    let (result, ()) = tokio::join!(call(&mcp, "ask", request), answering);
    assert_eq!(result, failed("Server asked for input too many times"));
    mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_are_closed() {
    // By the server.
    let server = stdio(&["--old"]);
    let (old, mut events) = mcp(&server, &[]);
    old.prepare(&ToolOverrides::default()).await;
    let mut request = form();
    request["give_up"] = true.into();
    request["ms"] = 300.into();
    let (result, request) = tokio::join!(call(&old, "ask", request), asked(&mut events));
    assert_eq!(text(result), "gave up");
    assert_eq!(closed(&mut events, &request).await, Some(true));
    old.shutdown().await;

    // With the call.
    for args in [&[][..], &["--old"]] {
        let server = stdio(args);
        let (mcp, mut events) = mcp(&server, &[]);
        mcp.prepare(&ToolOverrides::default()).await;
        let request = {
            let mut asking = Box::pin(call(&mcp, "ask", form()));
            tokio::select! {
                result = &mut asking => panic!("{result:?}"),
                request = asked(&mut events) => request,
            }
        };
        assert!(closed(&mut events, &request).await.is_some(), "{args:?}");
        mcp.shutdown().await;
    }
}

/// Whether by the server.
async fn closed(events: &mut UnboundedReceiver<Event>, asked: &InputRequest) -> Option<bool> {
    loop {
        match timeout(LIMIT, events.recv()).await.ok()?? {
            Event::InputClosed { id, by_server } if id == asked.id => return Some(by_server),
            _ => {}
        }
    }
}

/// What is off is not offered, and a server that asks all the same gets an error.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_asked_that_is_off() {
    for args in [&[][..], &["--old"]] {
        let server = McpServer {
            sampling: SamplingPolicy::Off,
            elicitation: false,
            ..stdio(args)
        };
        let (mcp, mut events) = mcp(&server, &[]);
        mcp.prepare(&ToolOverrides::default()).await;
        for request in [form(), url(), sampled()] {
            let result = call(&mcp, "ask", request).await;
            let result = result.map_or_else(|e| e.to_string(), |output| text(Ok(output)));
            assert!(result.contains("not"), "{result}");
        }
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Input(_)));
        }
        mcp.shutdown().await;
    }
}

/// Of the newest protocol, with what the SDK does not know.
#[tokio::test(flavor = "multi_thread")]
async fn unknown_requests_of_a_call() {
    let web = MockServer::start().await;
    let answer = |request: &Request| {
        let request: Value = request.body_json().unwrap_or_default();
        let result = match request["method"].as_str() {
            Some("server/discover") => json!({
                "resultType": "complete",
                "supportedVersions": ["2026-07-28"],
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fake", "version": "1"},
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            Some("tools/list") => json!({
                "resultType": "complete",
                "tools": [
                    {"name": "form", "inputSchema": {"type": "object"}},
                    {"name": "roots", "inputSchema": {"type": "object"}},
                ],
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            Some("tools/call") => {
                let params = &request["params"];
                if let Some(answers) = params["inputResponses"].as_object() {
                    json!({
                        "resultType": "complete",
                        "content": [{"type": "text", "text": json!(answers).to_string()}],
                    })
                } else {
                    let asked = if params["name"] == "form" {
                        let inner = json!({"type": "object", "properties": {}});
                        let schema = json!({"type": "object", "properties": {"deep": inner}});
                        let params =
                            json!({"mode": "form", "message": "?", "requestedSchema": schema});
                        json!({"method": "elicitation/create", "params": params})
                    } else {
                        json!({"method": "roots/list"})
                    };
                    json!({"resultType": "input_required", "inputRequests": {"a": asked}})
                }
            }
            Some(_) => return ResponseTemplate::new(202),
            None => return ResponseTemplate::new(405),
        };
        let answer = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
        ResponseTemplate::new(200).set_body_json(answer)
    };
    Mock::given(any()).respond_with(answer).mount(&web).await;
    let transport = Transport::Http {
        url: web.uri(),
        headers: vec![],
        client: OAuthClient::default(),
    };
    let server = McpServer::new("Echo", transport);
    let (mcp, mut events) = mcp(&server, &[]);
    mcp.prepare(&ToolOverrides::default()).await;
    let declining = async {
        let request = asked(&mut events).await;
        mcp.answer_input(request.id, InputAnswer::Declined);
        request
    };
    let (result, request) = tokio::join!(call(&mcp, "form", json!({})), declining);
    assert_eq!(text(result), r#"{"a":{"action":"decline"}}"#);
    assert!(matches!(request.kind, InputKind::UnsupportedForm));
    let result = call(&mcp, "roots", json!({})).await;
    assert!(matches!(result, Err(ToolError::Failed(_))), "{result:?}");
    mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_call_is_cancelled() {
    let server = stdio(&[]);
    let (mcp, _events) = mcp(&server, &[]);
    mcp.prepare(&ToolOverrides::default()).await;
    let sleeping = call(&mcp, "sleep", json!({"ms": 20_000}));
    assert!(timeout(Duration::from_millis(500), sleeping).await.is_err());
    let output = || mcp.output(&server.id);
    until("the cancelled call", || output() == ["cancelled"]).await;
    mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_dies_is_started_again() {
    let server = stdio(&[]);
    let (mcp, _events) = mcp(&server, &[]);
    mcp.prepare(&ToolOverrides::default()).await;
    let gone = "Echo stopped before it answered. The tool may have run.";
    assert_eq!(call(&mcp, "exit", json!({})).await, failed(gone));
    assert_eq!(
        text(call(&mcp, "echo", json!({"text": "again"})).await),
        "again"
    );
    assert_eq!(mcp.output(&server.id), ["goodbye"]);
    mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn testing_a_server_lists_its_tools_and_stops_it() {
    let server = stdio(&[]);
    let (mcp, mut events) = mcp(&server, &[]);
    let found = timeout(LIMIT, mcp.test(&server.id)).await.unwrap().unwrap();
    assert_eq!(
        (found.server_name.as_str(), found.tools.len()),
        ("echo", 12)
    );
    assert_eq!(found.server_version, "1.2");
    assert_eq!(found.tools[0].read_only, Some(true));
    assert_eq!(mcp.status(&server.id), ServerStatus::Stopped);
    let mut is_told = false;
    while let Ok(event) = events.try_recv() {
        is_told |= event == Event::Tools(server.id.clone(), found.clone());
    }
    assert!(is_told);
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_name_the_problem() {
    let crash = stdio(&["--crash"]);
    let (first, _events) = mcp(&crash, &[]);
    let result = timeout(LIMIT, first.test(&crash.id)).await.unwrap();
    assert_eq!(
        result,
        Err("The server stopped while it was starting".into())
    );
    assert!(first.output(&crash.id).contains(&"cannot start".into()));

    let mut missing = stdio(&[]);
    if let Transport::Stdio { command, .. } = &mut missing.transport {
        *command = "no-such-command".into();
    }
    let missing = approved(missing);
    let (second, _events) = mcp(&missing, &[]);
    let error = timeout(LIMIT, second.test(&missing.id)).await.unwrap();
    let error = error.unwrap_err();
    assert!(error.starts_with("Command not found: no-such-command\nSearched in "));
    assert!(error.len() > 60, "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn secrets_reach_the_server_but_not_the_log() {
    let mut server = stdio(&[]);
    if let Transport::Stdio { env, .. } = &mut server.transport {
        *env = ["ECHO_TOKEN", "ECHO_WORD"]
            .map(|name| EnvVar {
                name: name.into(),
                value: None,
            })
            .to_vec();
    }
    let server = approved(server);
    let (mcp, _events) = mcp(
        &server,
        &[("ECHO_TOKEN", "sk-123"), ("ECHO_WORD", "arguments")],
    );
    mcp.prepare(&ToolOverrides::default()).await;
    let value = call(&mcp, "env", json!({"name": "ECHO_TOKEN"})).await;
    assert_eq!(text(value), "sk-123");
    assert_eq!(call(&mcp, "refuse", json!({})).await, failed("bad ***"));
    until("output", || mcp.output(&server.id) == ["started with ***"]).await;
    mcp.shutdown().await;
}

#[cfg(unix)]
fn is_alive(pid: &str) -> bool {
    let ps = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output();
    let state = String::from_utf8(ps.unwrap().stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

#[cfg(windows)]
fn is_alive(pid: &str) -> bool {
    let filter = format!("PID eq {pid}");
    let list = std::process::Command::new("tasklist")
        .args(["/FI", &filter, "/NH"])
        .output();
    String::from_utf8_lossy(&list.unwrap().stdout).contains(pid)
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_left_after_quit() {
    for args in [&[][..], &["--ignore-end"]] {
        let server = stdio(args);
        let (mcp, _events) = mcp(&server, &[]);
        mcp.prepare(&ToolOverrides::default()).await;
        let child = text(call(&mcp, "child", json!({})).await);
        assert!(is_alive(&child));
        let start = Instant::now();
        mcp.shutdown().await;
        // Less than Quit waits.
        assert!(start.elapsed() < Duration::from_millis(4900), "{args:?}");
        until("the child to end", || !is_alive(&child)).await;
        let error = call(&mcp, "echo", json!({})).await;
        assert_eq!(error, failed("Parley is quitting"));
    }
}
