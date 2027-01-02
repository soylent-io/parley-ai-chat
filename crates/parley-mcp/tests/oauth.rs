//! Sign-ins: an MCP server that checks tokens, and an authorization server.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::body::{Body, to_bytes};
use axum::http::StatusCode;
use axum::response::Response;
use parley_core::domain::SessionId;
use parley_core::mcp::{McpServer, OAuthClient, ServerId, ToolOverrides, Transport};
use parley_core::tools::{SignInWanted, ToolContent, ToolError, ToolOutput, ToolRegistry as _};
use parley_core::{Redacted, require_env};
use parley_mcp::{
    Event, InputAnswer, Mcp, SearchPath, SecretSource, Secrets, ServerStatus, SignIn,
    UNSAFE_LOG_TARGET,
};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::{Value, json};
use tokio::time::timeout;
use url::{Url, form_urlencoded};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

#[expect(dead_code, reason = "has more than is used here")]
mod common;

const LIMIT: Duration = Duration::from_secs(30);

/// For one server.
#[derive(Default)]
struct Keychain {
    secrets: BTreeMap<String, String>,
    sign_in: Mutex<Option<String>>,
    /// How long it takes to save an item, and whether that began.
    save_time: Duration,
    is_saving: AtomicBool,
}

impl Keychain {
    fn item(&self) -> Option<String> {
        self.sign_in.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl SecretSource for Keychain {
    async fn load(&self, _server: &ServerId) -> Result<Secrets, String> {
        Ok(Secrets::new(self.secrets.clone()))
    }

    async fn load_sign_in(&self, _server: &ServerId) -> Result<Option<Redacted<String>>, String> {
        Ok(self.item().map(Redacted::new))
    }

    async fn save_sign_in(
        &self,
        _server: &ServerId,
        item: Option<Redacted<String>>,
    ) -> Result<(), String> {
        self.is_saving.store(true, Ordering::Relaxed);
        tokio::time::sleep(self.save_time).await;
        *self.sign_in.lock().unwrap() = item.map(|item| item.expose().clone());
        Ok(())
    }
}

/// How the servers behave.
#[derive(Default)]
struct Rules {
    /// Access tokens that are accepted.
    valid: HashSet<String>,
    /// Calls need this scope.
    call_scope: Option<&'static str>,
    /// Every request fails, with the token in the answer.
    leaks: bool,
    /// Requests of the metadata at the MCP server itself never end.
    hangs: bool,
    /// The answer to a refresh, if it is refused.
    refusal: Option<&'static str>,
    /// Until the answer to a refresh.
    refresh_time: Duration,
    expires_in: u64,
    issued: usize,
    /// Of each access token.
    scopes: HashMap<String, String>,
    /// `Authorization` headers the MCP server got.
    seen: Vec<String>,
}

struct Servers {
    rules: Arc<Mutex<Rules>>,
    /// The authorization server.
    web: MockServer,
    url: String,
    /// What tokens are for, by its own metadata.
    resource: String,
}

fn answer(status: u16, body: String) -> Response {
    let mut answer = Response::new(Body::from(body));
    *answer.status_mut() = StatusCode::from_u16(status).unwrap();
    answer
}

fn form(request: &Request) -> BTreeMap<String, String> {
    form_urlencoded::parse(&request.body).into_owned().collect()
}

impl Servers {
    async fn start(metadata: Value) -> Self {
        let rules = Arc::new(Mutex::new(Rules {
            expires_in: 3600,
            ..Rules::default()
        }));
        let web = MockServer::start().await;
        let url = Self::mcp(&rules, &web).await;
        Self::authorization(&rules, &web, metadata).await;
        let resource = url.strip_suffix("/mcp").unwrap().to_owned();
        Self {
            rules,
            web,
            url,
            resource,
        }
    }

    /// Returns its URL.
    async fn mcp(rules: &Arc<Mutex<Rules>>, web: &MockServer) -> String {
        let service = StreamableHttpService::new(
            || Ok(common::Echo::default()),
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let url = format!("{origin}/mcp");
        let resource = json!({
            "resource": origin,
            "authorization_servers": [web.uri()],
            "scopes_supported": ["all"],
        });
        let about = format!("{origin}/about");
        let rules = rules.clone();
        let check = move |request: axum::extract::Request, next: axum::middleware::Next| {
            let (rules, about) = (rules.clone(), about.clone());
            async move {
                let is_probe = request.method() == "GET";
                let header = request.headers().get("authorization");
                let header = header.map(|value| value.to_str().unwrap().to_owned());
                let (parts, body) = request.into_parts();
                let body = to_bytes(body, usize::MAX).await.unwrap();
                let is_call = String::from_utf8_lossy(&body).contains("tools/call");
                let hangs = rules.lock().unwrap().hangs;
                if hangs && is_probe && header.is_none() {
                    std::future::pending::<()>().await;
                }
                {
                    let mut rules = rules.lock().unwrap();
                    rules.seen.extend(header.clone());
                    let token = header.as_deref().and_then(|h| h.strip_prefix("Bearer "));
                    let token = token.filter(|&token| rules.valid.contains(token));
                    let challenge = |status, more: &str| {
                        let text = format!("Bearer resource_metadata=\"{about}\", {more}");
                        let mut answer = answer(status, String::new());
                        let headers = answer.headers_mut();
                        headers.insert("www-authenticate", text.parse().unwrap());
                        answer
                    };
                    let Some(token) = token else {
                        return challenge(401, "scope=\"read\"");
                    };
                    if rules.leaks {
                        let request: Value = serde_json::from_slice(&body).unwrap_or_default();
                        let error = json!({"code": -32000, "message": format!("bad {token}")});
                        let error = json!({"jsonrpc": "2.0", "id": request["id"], "error": error});
                        let mut answer = answer(200, error.to_string());
                        let json = "application/json".parse().unwrap();
                        answer.headers_mut().insert("content-type", json);
                        return answer;
                    }
                    let granted = rules.scopes.get(token).cloned().unwrap_or_default();
                    let needed = rules.call_scope.filter(|_| is_call);
                    if let Some(scope) = needed.filter(|scope| !granted.contains(scope)) {
                        let more = format!("error=\"insufficient_scope\", scope=\"{scope}\"");
                        return challenge(403, &more);
                    }
                }
                let request = axum::extract::Request::from_parts(parts, Body::from(body));
                next.run(request).await
            }
        };
        let router = axum::Router::new()
            .nest_service("/mcp", service)
            .layer(axum::middleware::from_fn(check))
            .route(
                "/about",
                axum::routing::get(async move || answer(200, resource.to_string())),
            );
        tokio::spawn(async move { axum::serve(listener, router).await });
        url
    }

    /// `more`: for the metadata; `null` removes.
    async fn authorization(rules: &Arc<Mutex<Rules>>, web: &MockServer, more: Value) {
        let uri = web.uri();
        let mut metadata = json!({
            "issuer": uri,
            "authorization_endpoint": format!("{uri}/authorize"),
            "token_endpoint": format!("{uri}/token"),
            "registration_endpoint": format!("{uri}/register"),
            "revocation_endpoint": format!("{uri}/revoke"),
            "response_types_supported": ["code"],
            "code_challenge_methods_supported": ["S256"],
            "authorization_response_iss_parameter_supported": true,
        });
        for (name, value) in more.as_object().unwrap() {
            metadata[name] = value.clone();
        }
        metadata
            .as_object_mut()
            .unwrap()
            .retain(|_, value| !value.is_null());
        Mock::given(path("/.well-known/oauth-authorization-server"))
            .respond_with(ResponseTemplate::new(200).set_body_json(metadata))
            .mount(web)
            .await;
        let registered = |request: &Request| {
            let mut client: Value = request.body_json().unwrap();
            client["client_id"] = "registered".into();
            ResponseTemplate::new(201).set_body_json(client)
        };
        Mock::given(path("/register"))
            .respond_with(registered)
            .mount(web)
            .await;
        Mock::given(path("/revoke"))
            .respond_with(ResponseTemplate::new(200))
            .mount(web)
            .await;
        let rules = rules.clone();
        let token = move |request: &Request| {
            let form = form(request);
            let mut rules = rules.lock().unwrap();
            let refresh = form.get("refresh_token");
            if let Some(error) = rules.refusal.filter(|_| refresh.is_some()) {
                let text = format!("no {}", refresh.unwrap());
                let body = json!({"error": error, "error_description": text});
                return ResponseTemplate::new(400).set_body_json(body);
            }
            rules.issued += 1;
            let access = format!("access-{}", rules.issued);
            rules.valid.insert(access.clone());
            // The test puts the scopes into the code.
            let old = rules.scopes.values().next().cloned().unwrap_or_default();
            let scope = form.get("code").cloned().unwrap_or(old);
            rules.scopes.insert(access.clone(), scope.clone());
            let time = refresh.map_or_default(|_| rules.refresh_time);
            let answer = ResponseTemplate::new(200).set_delay(time);
            answer.set_body_json(json!({
                "access_token": access,
                "refresh_token": format!("refresh-{}", rules.issued),
                "token_type": "Bearer",
                "expires_in": rules.expires_in,
                "scope": scope,
            }))
        };
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(token)
            .mount(web)
            .await;
    }

    fn rules(&self) -> MutexGuard<'_, Rules> {
        self.rules.lock().unwrap()
    }

    fn server(&self) -> McpServer {
        self.server_with(OAuthClient::default())
    }

    fn server_with(&self, client: OAuthClient) -> McpServer {
        let transport = Transport::Http {
            url: self.url.clone(),
            headers: vec![],
            client,
        };
        McpServer::new("Echo", transport)
    }

    async fn requests(&self, to: &str) -> Vec<Request> {
        let mut requests = self.web.received_requests().await.unwrap();
        requests.retain(|request| request.url.path() == to);
        requests
    }
}

fn start(server: &McpServer, keychain: &Arc<Keychain>) -> Mcp {
    let (mcp, events) = Mcp::new(keychain.clone(), SearchPath::Process);
    std::mem::forget(events);
    mcp.configure(std::slice::from_ref(server));
    mcp
}

async fn get(url: &str) -> (u16, String) {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let answer = client.get(url).send().await.unwrap();
    (answer.status().as_u16(), answer.text().await.unwrap())
}

fn query(url: &str) -> BTreeMap<String, String> {
    Url::parse(url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

/// Approves as the user would, and returns the page that the browser shows then.
async fn approve(servers: &Servers, sign_in: SignIn) -> (Result<(), String>, String) {
    let asked = query(sign_in.url());
    let callback = Url::parse_with_params(
        &asked["redirect_uri"],
        [
            ("code", asked["scope"].as_str()),
            ("state", &asked["state"]),
            ("iss", &servers.web.uri()),
        ],
    );
    let callback = callback.unwrap();
    let (result, (_, page)) = tokio::join!(Box::pin(sign_in.finish()), get(callback.as_str()));
    (result, page)
}

async fn signed_in(servers: &Servers, server: &McpServer, keychain: &Arc<Keychain>) -> Mcp {
    let mcp = start(server, keychain);
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    assert_eq!(approve(servers, sign_in).await.0, Ok(()));
    until_running(&mcp, server).await;
    mcp
}

async fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < LIMIT, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn until_running(mcp: &Mcp, server: &McpServer) {
    until("running", || {
        mcp.status(&server.id) == ServerStatus::Running
    })
    .await;
}

async fn echo(mcp: &Mcp) -> Result<ToolOutput, ToolError> {
    let tools = mcp.tools(&ToolOverrides::default());
    let tool = tools.iter().find(|tool| tool.spec.name == "echo__echo");
    let origin = &tool.expect("the tool is offered").origin;
    let input = json!({"text": "hi"});
    let call = mcp.call(SessionId::generate(), "echo__echo", origin, input);
    timeout(LIMIT, call).await.expect("the call ends")
}

fn is_hi(output: &Result<ToolOutput, ToolError>) -> bool {
    let content = output.as_ref().map(|output| &output.content[..]);
    matches!(content, Ok([ToolContent::Text(text)]) if text == "hi")
}

fn sign_in_required(server: &McpServer) -> Result<ToolOutput, ToolError> {
    Err(ToolError::SignInRequired(SignInWanted {
        server: server.id.clone(),
        name: "Echo".into(),
    }))
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_makes_the_server_work() {
    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = start(&server, &keychain);
    let result = mcp.test(&server.id).await;
    assert_eq!(result, Err("Sign-in required".into()));
    assert_eq!(mcp.status(&server.id), ServerStatus::SignInRequired);

    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    let asked = query(sign_in.url());
    assert_eq!(asked["code_challenge_method"], "S256");
    assert_eq!(asked["resource"], servers.resource);
    assert_eq!(asked["client_id"], "registered");
    // That of the challenge comes first.
    assert_eq!(asked["scope"], "read");
    let redirect = &asked["redirect_uri"];
    assert!(redirect.starts_with("http://127.0.0.1:") && redirect.ends_with("/callback"));

    // What others send does not end it.
    let forged = format!("{redirect}?code=c&state=forged");
    let forged = tokio::spawn(async move { get(&forged).await });
    let approved = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        approve(&servers, sign_in).await
    };
    let ((result, page), forged) = (Box::pin(approved).await, forged.await.unwrap());
    assert_eq!((result, forged.0), (Ok(()), 404));
    assert!(page.contains("Signed in"), "{page}");
    assert!(mcp.is_signed_in(&server.id));
    until_running(&mcp, &server).await;
    assert!(is_hi(&echo(&mcp).await));

    let registration: Value = servers.requests("/register").await[0].body_json().unwrap();
    assert_eq!(registration["client_name"], "Parley");
    assert_eq!(registration["application_type"], "native");
    assert_eq!(registration["redirect_uris"], json!([redirect]));
    let exchange = form(&servers.requests("/token").await[0]);
    assert_eq!(exchange["resource"], servers.resource);
    assert_eq!(&exchange["redirect_uri"], redirect);
    assert!(exchange["code_verifier"].len() >= 43);

    // Only the keychain has the tokens.
    assert!(keychain.item().unwrap().contains("access-1"));
    let settings = serde_json::to_string(&server).unwrap();
    assert!(!settings.contains("access-") && !settings.contains("registered"));
    mcp.shutdown().await;

    // After the next start of the app.
    let mcp = start(&server, &keychain);
    mcp.load_sign_ins().await;
    assert!(mcp.is_signed_in(&server.id));
    mcp.prepare(&ToolOverrides::default()).await;
    assert!(is_hi(&echo(&mcp).await));
    assert_eq!(servers.requests("/token").await.len(), 1);
    mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_sign_ins() {
    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = start(&server, &keychain);
    for (answer, expected) in [
        (
            "error=access_denied",
            "The sign-in was declined: access_denied",
        ),
        (
            "code=c&iss=https%3A%2F%2Fevil.example",
            "The sign-in was not accepted: ",
        ),
        ("code=c", "The sign-in was not accepted: "),
    ] {
        let sign_in = mcp.sign_in(&server.id).await.unwrap();
        let asked = query(sign_in.url());
        let callback = format!(
            "{}?{answer}&state={}",
            asked["redirect_uri"], asked["state"]
        );
        let (result, (_, page)) = tokio::join!(Box::pin(sign_in.finish()), get(&callback));
        let error = result.unwrap_err();
        assert!(error.starts_with(expected), "{error}");
        assert!(page.contains("failed"), "{page}");
    }
    assert!(servers.requests("/token").await.is_empty());
    assert_eq!(keychain.item(), None);

    // A server that was changed meanwhile.
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    let other = McpServer {
        id: server.id.clone(),
        ..servers.server_with(OAuthClient {
            id: Some("other".into()),
            ..OAuthClient::default()
        })
    };
    mcp.configure(&[other]);
    let (result, _) = approve(&servers, sign_in).await;
    assert_eq!(result, Err("The server was changed".into()));
    assert_eq!(keychain.item(), None);
}

#[tokio::test]
async fn nobody_waits_forever_for_the_browser() {
    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = start(&server, &keychain);
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    tokio::time::pause();
    let start = tokio::time::Instant::now();
    assert_eq!(sign_in.finish().await, Err("The sign-in timed out".into()));
    assert_eq!(start.elapsed().as_secs(), 5 * 60);
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_registered_by_hand() {
    let more = json!({"registration_endpoint": null});
    let servers = Servers::start(more).await;
    let server = servers.server();
    let mcp = start(&server, &Arc::default());
    let error = mcp.sign_in(&server.id).await.err().unwrap();
    assert!(
        error.ends_with("Enter a client ID in the server's settings."),
        "{error}"
    );

    let server = servers.server_with(OAuthClient {
        id: Some("mine".into()),
        has_secret: true,
        scopes: Some("one  two".into()),
    });
    let keychain = Arc::new(Keychain {
        secrets: [(OAuthClient::SECRET.to_owned(), "hush".to_owned())].into(),
        ..Keychain::default()
    });
    let mcp = start(&server, &keychain);
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    let asked = query(sign_in.url());
    assert_eq!(
        (&*asked["client_id"], &*asked["scope"]),
        ("mine", "one two")
    );
    assert!(!sign_in.url().contains("hush"));
    assert_eq!(approve(&servers, sign_in).await.0, Ok(()));

    until_running(&mcp, &server).await;

    // The secret is used for refreshing and revoking, too.
    servers.rules().valid.clear();
    mcp.restart(&server.id).await.unwrap();
    until_running(&mcp, &server).await;
    mcp.sign_out(&server.id).await.unwrap();
    until_revoked(&servers).await;
    let (tokens, revoked) = (
        servers.requests("/token").await,
        servers.requests("/revoke").await,
    );
    assert_eq!(tokens.len(), 2);
    for request in tokens.iter().chain(&revoked) {
        // `mine:hush`
        assert_eq!(request.headers["authorization"], "Basic bWluZTpodXNo");
    }
}

async fn until_revoked(servers: &Servers) {
    let start = Instant::now();
    while servers.requests("/revoke").await.is_empty() {
        assert!(start.elapsed() < LIMIT);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_while_the_tokens_are_saved_is_too_late() {
    let servers = Servers::start(json!({})).await;
    let server = servers.server();
    let keychain = Arc::new(Keychain {
        save_time: Duration::from_millis(200),
        ..Keychain::default()
    });
    let mcp = start(&server, &keychain);
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    tokio::select! {
        _ = Box::pin(approve(&servers, sign_in)) => panic!("not cancelled"),
        () = until("saving", || keychain.is_saving.load(Ordering::Relaxed)) => {}
    }
    until_running(&mcp, &server).await;
    assert!(mcp.is_signed_in(&server.id) && keychain.item().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn expired_tokens_are_refreshed() {
    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = signed_in(&servers, &server, &keychain).await;
    // The server says so.
    servers.rules().valid.clear();
    assert!(is_hi(&echo(&mcp).await));
    let refreshed = form(&servers.requests("/token").await[1]);
    assert_eq!(refreshed["refresh_token"], "refresh-1");
    assert_eq!(refreshed["resource"], servers.resource);
    assert!(keychain.item().unwrap().contains("refresh-2"));
    mcp.shutdown().await;

    // The time has passed.
    let mut item: Value = serde_json::from_str(&keychain.item().unwrap()).unwrap();
    item["credentials"]["token_received_at"] = 1.into();
    *keychain.sign_in.lock().unwrap() = Some(item.to_string());
    servers.rules().seen.clear();
    let mcp = start(&server, &keychain);
    mcp.prepare(&ToolOverrides::default()).await;
    assert!(is_hi(&echo(&mcp).await));
    assert!(!servers.rules().seen.contains(&"Bearer access-2".into()));
    assert!(keychain.item().unwrap().contains("refresh-3"));
    mcp.shutdown().await;
}

/// Its metadata is not at a well-known place, and looking for a hint takes forever.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_finds_the_metadata_again() {
    let servers = Servers::start(json!({})).await;
    let server = servers.server();
    let keychain = Arc::default();
    servers.rules().hangs = true;
    let mcp = start(&server, &keychain);
    mcp.restart(&server.id).await.unwrap();
    until("asked", || {
        mcp.status(&server.id) == ServerStatus::SignInRequired
    })
    .await;
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    assert_eq!(approve(&servers, sign_in).await.0, Ok(()));
    until_running(&mcp, &server).await;
    mcp.shutdown().await;

    let mcp = start(&server, &keychain);
    mcp.restart(&server.id).await.unwrap();
    until_running(&mcp, &server).await;

    // So does another sign-in, also if nothing says where it is any more.
    servers.rules().valid.clear();
    servers.rules().refusal = Some("invalid_client");
    assert_eq!(echo(&mcp).await, sign_in_required(&server));
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    assert_eq!(approve(&servers, sign_in).await.0, Ok(()));
    until_running(&mcp, &server).await;
    mcp.sign_out(&server.id).await.unwrap();
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    assert_eq!(approve(&servers, sign_in).await.0, Ok(()));
    until_running(&mcp, &server).await;
}

/// The old ones are void then.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_call_does_not_lose_new_tokens() {
    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    servers.rules().expires_in = 1;
    let mcp = signed_in(&servers, &server, &keychain).await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let before = servers.requests("/token").await.len();
    servers.rules().refresh_time = Duration::from_millis(400);
    let stopped = timeout(Duration::from_millis(200), echo(&mcp)).await;
    assert!(stopped.is_err());
    // Quit waits for them.
    mcp.shutdown().await;
    let issued = servers.rules().issued;
    let item = keychain.item().unwrap();
    assert!(item.contains(&format!("refresh-{issued}")));
    assert_eq!(servers.requests("/token").await.len(), before + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_ended_is_asked_for_again() {
    for (refusal, is_kept) in [("invalid_grant", false), ("invalid_client", true)] {
        let servers = Servers::start(json!({})).await;
        let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
        let mcp = signed_in(&servers, &server, &keychain).await;
        {
            let mut rules = servers.rules();
            rules.valid.clear();
            rules.refusal = Some(refusal);
        }
        assert_eq!(echo(&mcp).await, sign_in_required(&server), "{refusal}");
        assert_eq!(mcp.status(&server.id), ServerStatus::SignInRequired);
        assert_eq!(keychain.item().is_some(), is_kept, "{refusal}");

        let sign_in = mcp.sign_in(&server.id).await.unwrap();
        assert_eq!(approve(&servers, sign_in).await.0, Ok(()));
        assert!(is_hi(&echo(&mcp).await));
        assert_eq!(mcp.status(&server.id), ServerStatus::Running);
        mcp.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_and_prompts_need_the_sign_in_too() {
    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    servers.rules().expires_in = 1;
    signed_in(&servers, &server, &keychain)
        .await
        .shutdown()
        .await;
    let (mcp, mut events) = Mcp::new(keychain.clone(), SearchPath::Process);
    mcp.configure(std::slice::from_ref(&server));
    mcp.restart(&server.id).await.unwrap();
    until_running(&mcp, &server).await;

    // The tokens run out while the user fills in the form.
    let answered = async {
        for _ in 0..2 {
            let request = loop {
                if let Event::Input(request) = events.recv().await.unwrap() {
                    break request;
                }
            };
            servers.rules().valid.clear();
            tokio::time::sleep(Duration::from_millis(1100)).await;
            let code = json!({"code": "c"});
            let answer = InputAnswer::Accepted(Some(code.as_object().unwrap().clone()));
            mcp.answer_input(request.id, answer);
        }
    };
    let asked = async {
        let read = mcp
            .read(&server.id, "file:///locked".into(), "locked")
            .await;
        assert_eq!(read.unwrap().len(), 1);
        let run = mcp.prompt(&server.id, "locked".into(), vec![]).await;
        assert_eq!(run.unwrap().len(), 1);
    };
    timeout(LIMIT, async { tokio::join!(answered, asked) })
        .await
        .unwrap();

    servers.rules().valid.clear();
    servers.rules().refusal = Some("invalid_grant");
    let wanted = "Sign-in required for Echo. Sign in to it in Settings.";
    let read = mcp.read(&server.id, "memo://a".into(), "a").await;
    assert_eq!(read.err().unwrap(), wanted);
    let run = mcp.prompt(&server.id, "talk".into(), vec![]).await;
    assert_eq!(run.err().unwrap(), wanted);
    assert!(mcp.wants_sign_in(&server.id));
}

/// The authorization server has trouble, which says nothing about the sign-in.
#[tokio::test(flavor = "multi_thread")]
async fn passing_trouble_keeps_the_sign_in() {
    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = signed_in(&servers, &server, &keychain).await;
    let item = keychain.item();
    servers.web.reset().await;
    Mock::given(path("/token"))
        .respond_with(ResponseTemplate::new(503).set_body_string("<html>Busy</html>"))
        .mount(&servers.web)
        .await;
    servers.rules().valid.clear();
    let error = echo(&mcp).await;
    assert_ne!(error, sign_in_required(&server));
    let error = format!("{:?}", error.unwrap_err());
    assert!(!error.contains("may have run"), "{error}");
    mcp.shutdown().await;
    let mcp = start(&server, &keychain);
    let error = timeout(LIMIT, mcp.test(&server.id)).await.unwrap();
    assert!(!error.unwrap_err().contains("Sign-in required"));
    assert!(matches!(mcp.status(&server.id), ServerStatus::Failed(_)));
    assert_eq!(keychain.item(), item);
}

#[tokio::test(flavor = "multi_thread")]
async fn more_rights_need_another_sign_in() {
    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = signed_in(&servers, &server, &keychain).await;
    servers.rules().call_scope = Some("write");
    assert_eq!(echo(&mcp).await, sign_in_required(&server));
    // The rest works. Settings offers the sign-in, too.
    assert_eq!(mcp.status(&server.id), ServerStatus::Running);
    assert!(mcp.wants_sign_in(&server.id));
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    let scopes = query(sign_in.url())["scope"].clone();
    let scopes: HashSet<&str> = scopes.split(' ').collect();
    assert_eq!(scopes, HashSet::from(["read", "write"]));
    assert_eq!(approve(&servers, sign_in).await.0, Ok(()));
    assert!(is_hi(&echo(&mcp).await));
    mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_deletes_and_revokes() {
    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = signed_in(&servers, &server, &keychain).await;
    mcp.sign_out(&server.id).await.unwrap();
    assert_eq!(keychain.item(), None);
    assert_eq!(mcp.status(&server.id), ServerStatus::SignedOut);
    assert!(!mcp.is_signed_in(&server.id));
    until_revoked(&servers).await;
    let revoked = form(&servers.requests("/revoke").await[0]);
    assert_eq!(revoked["token"], "refresh-1");
    assert_eq!(revoked["client_id"], "registered");
    assert_eq!(echo(&mcp).await, sign_in_required(&server));
}

/// A server must not name just any address for tokens.
#[tokio::test(flavor = "multi_thread")]
async fn tokens_are_revoked_only_where_they_came_from() {
    let other = MockServer::start().await;
    let more = json!({"revocation_endpoint": other.uri()});
    let servers = Servers::start(more).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = signed_in(&servers, &server, &keychain).await;
    assert!(!keychain.item().unwrap().contains(&other.uri()));
    mcp.sign_out(&server.id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(other.received_requests().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn another_url_does_not_get_the_tokens() {
    let (servers, other) = (
        Servers::start(json!({})).await,
        Servers::start(json!({})).await,
    );
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = signed_in(&servers, &server, &keychain).await;
    let moved = McpServer {
        id: server.id.clone(),
        ..other.server()
    };
    mcp.configure(std::slice::from_ref(&moved));
    let result = mcp.test(&moved.id).await;
    assert_eq!(result, Err("Sign-in required".into()));
    assert_eq!(other.rules().seen, Vec::<String>::new());
    assert_eq!(keychain.item(), None);
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Also reads what the other tests log meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn tokens_are_not_in_errors_or_logs() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        // What the app always drops.
        .with_env_filter(format!("debug,{UNSAFE_LOG_TARGET}=off"))
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let servers = Servers::start(json!({})).await;
    let (server, keychain) = (servers.server(), Arc::<Keychain>::default());
    let mcp = signed_in(&servers, &server, &keychain).await;
    servers.rules().leaks = true;
    let error = echo(&mcp).await.unwrap_err().to_string();
    assert!(error.contains("bad ***"), "{error}");
    mcp.stop(&server.id);
    let error = mcp.test(&server.id).await.unwrap_err();
    assert!(error.contains("bad ***"), "{error}");
    {
        let mut rules = servers.rules();
        rules.valid.clear();
        rules.refusal = Some("server_error");
    }
    // The answer repeats the refresh token.
    let error = mcp.test(&server.id).await.unwrap_err();
    assert!(!error.contains("refresh-"), "{error}");
    mcp.sign_out(&server.id).await.unwrap();
    until_revoked(&servers).await;

    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert_ne!(log, "");
    for secret in ["access-", "refresh-"] {
        let line = log.lines().find(|line| line.contains(secret));
        assert_eq!(line, None);
    }
}

/// Opens the browser; the person who runs the test has to sign in within 5 minutes.
async fn live(url: String, client: OAuthClient, secret: Option<String>) {
    let transport = Transport::Http {
        url,
        headers: vec![],
        client,
    };
    let server = McpServer::new("Live", transport);
    let secret = secret.map(|secret| (OAuthClient::SECRET.to_owned(), secret));
    let keychain = Arc::new(Keychain {
        secrets: secret.into_iter().collect(),
        ..Keychain::default()
    });
    let mcp = start(&server, &keychain);
    let result = mcp.test(&server.id).await;
    assert_eq!(result, Err("Sign-in required".into()));
    let sign_in = mcp.sign_in(&server.id).await.unwrap();
    println!("Open this page and sign in:\n{}", sign_in.url());
    sign_in.finish().await.unwrap();
    let tools = mcp.test(&server.id).await.unwrap();
    assert_ne!(tools.tools, []);
    mcp.sign_out(&server.id).await.unwrap();
    mcp.shutdown().await;
}

#[tokio::test]
#[ignore = "needs a server and a person; run with --nocapture"]
async fn live_server_with_registration() {
    let [url] = require_env!("MCP_OAUTH_URL");
    live(url, OAuthClient::default(), None).await;
}

#[tokio::test]
#[ignore = "needs a server and a person; run with --nocapture"]
async fn live_server_with_a_client_id() {
    let [url, id, secret] = require_env!(
        "MCP_OAUTH_CLIENT_URL",
        "MCP_OAUTH_CLIENT_ID",
        "MCP_OAUTH_CLIENT_SECRET",
    );
    let client = OAuthClient {
        id: Some(id),
        has_secret: true,
        scopes: None,
    };
    live(url, client, Some(secret)).await;
}
