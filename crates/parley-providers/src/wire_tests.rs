//! What genai really sends and how replies come back, against local servers.
#![expect(clippy::unnecessary_wraps, reason = "expected stream items")]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt;
use parley_core::Redacted;
use parley_core::domain::AttachmentKind;
use parley_core::endpoint::{Endpoint, PresetId};
use parley_core::llm::{
    BlockedPart, Capabilities, ChatEvent, ChatMessage, ChatProtocol, ChatRequest, EndpointContext,
    ErrorKind, ModelInfo, NetworkError, Params, Part, ProviderError, Quota, ReasoningEffort, Role,
    StopReason, Usage,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use crate::options::attached;
use crate::preset::info;
use crate::{Shared, default_model, protocol_for};

mod anthropic;
mod tools;

const KEY: &str = "test-key-123";

/// An endpoint of the preset at a local server.
struct Fixture {
    server: MockServer,
    endpoint: Endpoint,
    protocol: Arc<dyn ChatProtocol>,
    /// Waits before retries; tests do not wait.
    waits: Arc<Mutex<Vec<Duration>>>,
}

fn endpoint_at(preset: PresetId, base_url: String) -> Endpoint {
    Endpoint {
        base_url,
        ..info(preset).endpoint()
    }
}

fn connect(endpoint: &Endpoint) -> (Arc<dyn ChatProtocol>, Arc<Mutex<Vec<Duration>>>) {
    let waits = Arc::new(Mutex::new(Vec::new()));
    let log = waits.clone();
    let shared = Shared {
        sleep: Arc::new(move |wait| {
            log.lock().unwrap().push(wait);
            Box::pin(async {})
        }),
        ..Shared::default()
    };
    let key = endpoint.needs_key.then(|| Redacted::new(KEY.to_owned()));
    (protocol_for(endpoint, key, None, &shared), waits)
}

impl Fixture {
    async fn new(preset: PresetId) -> Self {
        let server = MockServer::start().await;
        let path = match preset {
            PresetId::Ollama | PresetId::Anthropic => "",
            PresetId::Gemini => "/v1beta",
            _ => "/api/v1",
        };
        let endpoint = endpoint_at(preset, server.uri() + path);
        let (protocol, waits) = connect(&endpoint);
        Self {
            server,
            endpoint,
            protocol,
            waits,
        }
    }

    /// Answers the next requests in this order; the last one repeats.
    async fn respond(&self, responses: Vec<ResponseTemplate>) {
        let last = responses.len() - 1;
        for (i, response) in responses.into_iter().enumerate() {
            let mock = Mock::given(method("POST")).respond_with(response);
            let mock = if i < last {
                mock.up_to_n_times(1)
            } else {
                mock
            };
            mock.mount(&self.server).await;
        }
    }

    async fn list(&self, at: &str, body: &'static str) {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(json_body(200, body))
            .mount(&self.server)
            .await;
    }

    async fn requests(&self) -> Vec<Request> {
        self.server.received_requests().await.unwrap()
    }

    async fn ask(&self, request: ChatRequest) -> Vec<Result<ChatEvent, ProviderError>> {
        self.protocol.stream(request).collect().await
    }

    /// The reply to a plain question.
    async fn reply(&self, response: ResponseTemplate) -> Vec<Result<ChatEvent, ProviderError>> {
        self.respond(vec![response]).await;
        self.ask(question("m")).await
    }

    /// Path with query, and body, of the request sent for `request`.
    async fn sent(&self, request: ChatRequest) -> (String, Value) {
        self.respond(vec![ResponseTemplate::new(400)]).await;
        self.ask(request).await;
        let request = self.requests().await.pop().unwrap();
        let url = &request.url;
        let target = format!("{}?{}", url.path(), url.query().unwrap_or_default());
        (target, request.body_json().unwrap())
    }

    fn text(&self, error: &ProviderError, model: &str) -> String {
        error.user_message(&EndpointContext {
            endpoint: &self.endpoint,
            model,
        })
    }
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body, "application/json")
}

fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
}

fn ndjson(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body, "application/x-ndjson")
}

fn question(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        messages: vec![ChatMessage::text(Role::User, "Hi")],
        ..ChatRequest::default()
    }
}

fn with_effort(model: &str, effort: ReasoningEffort) -> ChatRequest {
    ChatRequest {
        params: Params {
            reasoning: Some(effort),
            ..Params::default()
        },
        ..question(model)
    }
}

fn text(text: &str) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::TextDelta(text.into()))
}

fn thinking(text: &str) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::ThinkingDelta(text.into()))
}

fn usage(input: u32, output: u32, reasoning: Option<u32>) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::Usage(Usage {
        input_tokens: Some(input),
        output_tokens: Some(output),
        reasoning_tokens: reasoning,
    }))
}

fn done(stop_reason: StopReason) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::Done { stop_reason })
}

/// The events before the final error, and its kind.
fn failed(
    mut events: Vec<Result<ChatEvent, ProviderError>>,
) -> (Vec<Result<ChatEvent, ProviderError>>, ErrorKind) {
    let error = events.pop().unwrap().unwrap_err();
    (events, error.kind)
}

type File = (AttachmentKind, &'static str, &'static str, &'static str);

fn with_files(files: &[File]) -> ChatRequest {
    let files = files
        .iter()
        .map(|(kind, name, media_type, data)| attached(*kind, name, media_type, data.as_bytes()));
    ChatRequest {
        messages: vec![ChatMessage {
            role: Role::User,
            parts: files.chain([Part::Text("Look".into())]).collect(),
        }],
        ..question("m")
    }
}

const IMAGE: File = (AttachmentKind::Image, "a.png", "image/png", "abc");
const PDF: File = (AttachmentKind::Pdf, "b.pdf", "application/pdf", "abcd");
const TEXT: File = (AttachmentKind::Text, "c.rs", "text/plain", "fn c() {}");
const TEXT_SENT: &str = "<file name=\"c.rs\">\nfn c() {}\n</file>\n\nLook";

// Requests

#[tokio::test]
async fn gemini_attachments() {
    let gemini = Fixture::new(PresetId::Gemini).await;
    let (_, body) = gemini.sent(with_files(&[IMAGE, PDF, TEXT])).await;
    assert_eq!(
        body["contents"][0]["parts"],
        json!([
            {"inline_data": {"mime_type": "image/png", "data": "YWJj"}},
            {"inline_data": {"mime_type": "application/pdf", "data": "YWJjZA=="}},
            {"text": TEXT_SENT},
        ])
    );
}

#[tokio::test]
async fn openai_compatible_attachments() {
    for preset in [PresetId::OpenRouter, PresetId::Groq, PresetId::Custom] {
        let fixture = Fixture::new(preset).await;
        let (_, body) = fixture.sent(with_files(&[IMAGE, PDF, TEXT])).await;
        assert_eq!(
            body["messages"][0]["content"],
            json!([
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,YWJj"}},
                {"type": "file", "file": {
                    "filename": "b.pdf",
                    "file_data": "data:application/pdf;base64,YWJjZA==",
                }},
                {"type": "text", "text": TEXT_SENT},
            ]),
            "{preset:?}"
        );
        let fixture = Fixture::new(preset).await;
        let (_, body) = fixture.sent(with_files(&[TEXT])).await;
        assert_eq!(body["messages"][0]["content"], TEXT_SENT, "{preset:?}");
    }
}

#[tokio::test]
async fn ollama_attachments() {
    let ollama = Fixture::new(PresetId::Ollama).await;
    let (_, body) = ollama.sent(with_files(&[IMAGE, TEXT])).await;
    let message = &body["messages"][0];
    assert_eq!(message["content"], TEXT_SENT);
    assert_eq!(message["images"], json!(["YWJj"]));
}

/// Without a model list the provider is asked, once.
#[tokio::test]
async fn attachment_support() {
    let accepts = async |fixture: &Fixture, model| {
        let support = fixture.protocol.attachment_support(model).await;
        (support.images, support.pdf)
    };
    let openrouter = Fixture::new(PresetId::OpenRouter).await;
    let list = r#"{"data": [
        {"id": "a/both", "architecture": {"input_modalities": ["text", "image", "file"]}},
        {"id": "a/text", "architecture": {"input_modalities": ["text"]}}]}"#;
    openrouter.list("/api/v1/models", list).await;
    assert_eq!(accepts(&openrouter, "a/both").await, (true, true));
    assert_eq!(accepts(&openrouter, "a/text").await, (false, false));
    assert_eq!(openrouter.requests().await.len(), 1);
    assert_eq!(accepts(&openrouter, "a/unlisted").await, (true, true));
    assert_eq!(openrouter.requests().await.len(), 1);

    // No answer; PDFs cannot be sent to it at all.
    let ollama = Fixture::new(PresetId::Ollama).await;
    assert_eq!(accepts(&ollama, "m").await, (true, false));

    let groq = Fixture::new(PresetId::Groq).await;
    let model = "llama-3.3-70b-versatile";
    assert_eq!(accepts(&groq, model).await, (false, false));
    let gemini = Fixture::new(PresetId::Gemini).await;
    assert_eq!(accepts(&gemini, "gemini-3.8-flash").await, (true, true));
    let custom = Fixture::new(PresetId::Custom).await;
    assert_eq!(accepts(&custom, "m").await, (true, false));
    for fixture in [groq, gemini, custom] {
        assert!(fixture.requests().await.is_empty());
    }
}

#[tokio::test]
async fn gemini_request() {
    let gemini = Fixture::new(PresetId::Gemini).await;
    let model = "gemini-3.8-flash";
    let request = ChatRequest {
        system: Some("Be brief.".into()),
        messages: vec![
            ChatMessage::text(Role::User, "Hi"),
            ChatMessage {
                role: Role::Assistant,
                parts: vec![
                    Part::Thinking {
                        text: "hm".into(),
                        signature: Some("c2lnLTE=".into()),
                        redacted: false,
                        model: Some(model.into()),
                    },
                    Part::Text("Hello".into()),
                ],
            },
            ChatMessage::text(Role::User, "Bye"),
        ],
        params: Params {
            temperature: Some(0.7),
            max_tokens: Some(100),
            reasoning: Some(ReasoningEffort::High),
        },
        ..question(model)
    };
    let (target, body) = gemini.sent(request).await;
    assert_eq!(
        target,
        format!("/v1beta/models/{model}:streamGenerateContent?alt=sse")
    );
    let headers = gemini.requests().await.pop().unwrap().headers;
    assert_eq!(headers["x-goog-api-key"], KEY);
    assert!(!headers.contains_key("authorization"));

    assert_eq!(
        body["systemInstruction"]["parts"],
        json!([{"text": "Be brief."}])
    );
    assert_eq!(
        body["generationConfig"],
        json!({
            "temperature": 0.7,
            "maxOutputTokens": 100,
            "thinkingConfig": {"thinkingLevel": "HIGH", "includeThoughts": true},
        })
    );
    assert_eq!(
        body["contents"][1]["parts"],
        json!([{"text": "Hello", "thoughtSignature": "c2lnLTE="}])
    );
}

#[tokio::test]
async fn gemini_thinking_config() {
    let thoughts = json!({"includeThoughts": true});
    for (request, expected) in [
        (
            with_effort("gemini-2.5-flash", ReasoningEffort::Off),
            json!({"thinkingBudget": 0}),
        ),
        (
            with_effort("gemini-2.5-flash", ReasoningEffort::Low),
            json!({"thinkingBudget": 1000, "includeThoughts": true}),
        ),
        (question("gemini-3.8-flash"), thoughts.clone()),
        // The effort word stays in the URL below.
        (question("gemini-3.8-high"), thoughts),
        (question("gemini-2.0-flash"), Value::Null),
        (question("gemini-2.5-flash-lite"), Value::Null),
        (question("gemini-flash-lite-latest"), Value::Null),
        (
            with_effort("gemma-3-27b-it", ReasoningEffort::High),
            Value::Null,
        ),
    ] {
        let gemini = Fixture::new(PresetId::Gemini).await;
        let model = request.model.clone();
        let (target, body) = gemini.sent(request).await;
        assert!(target.contains(&format!("models/{model}:")), "{target}");
        let config = body.pointer("/generationConfig/thinkingConfig");
        assert_eq!(config.unwrap_or(&Value::Null), &expected, "{model}");
    }
}

#[tokio::test]
async fn gemini_model_listed_without_thinking() {
    let gemini = Fixture::new(PresetId::Gemini).await;
    let list = r#"{"models": [{"name": "models/gemini-9-flash",
        "supportedGenerationMethods": ["generateContent"]}]}"#;
    gemini.list("/v1beta/models", list).await;
    gemini.protocol.models().await.unwrap();
    let request = with_effort("gemini-9-flash", ReasoningEffort::High);
    let (_, body) = gemini.sent(request).await;
    assert_eq!(body.pointer("/generationConfig/thinkingConfig"), None);
}

#[tokio::test]
async fn openrouter_request() {
    let openrouter = Fixture::new(PresetId::OpenRouter).await;
    let list = r#"{"data": [{"id": "z/thinker", "supported_parameters": ["reasoning"]}]}"#;
    openrouter.list("/api/v1/models", list).await;
    openrouter.protocol.models().await.unwrap();

    let request = ChatRequest {
        system: Some("Be brief.".into()),
        ..with_effort("z/thinker", ReasoningEffort::Low)
    };
    let (target, body) = openrouter.sent(request).await;
    assert_eq!(target, "/api/v1/chat/completions?");
    let headers = openrouter.requests().await.pop().unwrap().headers;
    assert_eq!(headers["authorization"], format!("Bearer {KEY}"));
    assert_eq!(body["model"], "z/thinker");
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["reasoning"], json!({"effort": "low"}));
    assert_eq!(body.get("reasoning_effort"), None);
    assert_eq!(
        body["messages"][0],
        json!({"role": "system", "content": "Be brief."})
    );
    for unset in ["temperature", "max_tokens", "max_completion_tokens"] {
        assert_eq!(body.get(unset), None, "{unset}");
    }
}

#[tokio::test]
async fn model_ids_are_sent_unchanged() {
    for model in ["qwen/qwen3-max", "x/y-high", "x/y:free", "a::b"] {
        for preset in [PresetId::OpenRouter, PresetId::Groq, PresetId::Custom] {
            let (_, body) = Fixture::new(preset).await.sent(question(model)).await;
            assert_eq!(body["model"], model, "{preset:?}");
            assert!(body["reasoning_effort"].is_null(), "{preset:?} {body}");
        }
    }
    let (_, body) = Fixture::new(PresetId::Ollama)
        .await
        .sent(question("x-max"))
        .await;
    assert_eq!(body["model"], "x-max");
}

#[tokio::test]
async fn groq_request() {
    let groq = Fixture::new(PresetId::Groq).await;
    let request = with_effort("qwen/qwen3-32b", ReasoningEffort::Off);
    let (_, body) = groq.sent(request).await;
    assert_eq!(body["reasoning_effort"], "none");
    assert_eq!(body["reasoning_format"], "parsed");

    let groq = Fixture::new(PresetId::Groq).await;
    let request = with_effort("openai/gpt-oss-120b", ReasoningEffort::Max);
    let (_, body) = groq.sent(request).await;
    assert_eq!(body["reasoning_effort"], "high");
    assert_eq!(body.get("reasoning_format"), None);
}

#[tokio::test]
async fn ollama_request() {
    let details = |capabilities: &str| {
        format!(r#"{{"capabilities": ["completion", "thinking"], {capabilities}}}"#)
    };
    let on_off = details(r#""model_info": {}"#);
    let levels = details(r#""model_info": {"general.architecture": "gptoss"}"#);
    for (details, effort, think) in [
        (&on_off, None, Value::Null),
        (&on_off, Some(ReasoningEffort::Off), json!(false)),
        (&on_off, Some(ReasoningEffort::High), json!(true)),
        (&levels, Some(ReasoningEffort::High), json!("high")),
    ] {
        let ollama = Fixture::new(PresetId::Ollama).await;
        ollama
            .list("/api/tags", r#"{"models": [{"name": "m"}]}"#)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/show"))
            .respond_with(json_body(200, details))
            .mount(&ollama.server)
            .await;
        ollama.protocol.models().await.unwrap();
        let mut request = question("m");
        request.params.reasoning = effort;
        let (target, body) = ollama.sent(request).await;
        assert_eq!(target, "/api/chat?");
        assert_eq!(body.get("think").unwrap_or(&Value::Null), &think);
        assert_eq!(body["messages"], json!([{"role": "user", "content": "Hi"}]));
        let headers = ollama.requests().await.pop().unwrap().headers;
        assert!(!headers.contains_key("authorization"));
    }
}

#[tokio::test]
async fn custom_request_without_a_key_has_no_authorization() {
    let custom = Fixture::new(PresetId::Custom).await;
    custom
        .list("/api/v1/models", fixture!("custom/models.json"))
        .await;
    custom.protocol.verify().await.unwrap();
    let (target, body) = custom.sent(question("m")).await;
    assert_eq!(target, "/api/v1/chat/completions?");
    assert_eq!(body["model"], "m");
    for request in custom.requests().await {
        assert!(!request.headers.contains_key("authorization"));
    }
}

// Replies

#[tokio::test]
async fn groq_replies() {
    let events = Fixture::new(PresetId::Groq)
        .await
        .reply(sse(fixture!("groq/text.sse")))
        .await;
    let expected = [
        text("Hel"),
        text("lo"),
        usage(10, 2, None),
        done(StopReason::EndTurn),
    ];
    assert_eq!(events, expected);

    let events = Fixture::new(PresetId::Groq)
        .await
        .reply(sse(fixture!("groq/reasoning.sse")))
        .await;
    let expected = [
        thinking("Greet"),
        text("Hello"),
        usage(10, 5, Some(3)),
        done(StopReason::EndTurn),
    ];
    assert_eq!(events, expected);
}

#[tokio::test]
async fn gemini_replies() {
    let gemini = Fixture::new(PresetId::Gemini).await;
    let events = gemini.reply(sse(fixture!("gemini/text.sse"))).await;
    let expected = [
        text("Hel"),
        text("lo"),
        usage(4, 2, None),
        done(StopReason::EndTurn),
    ];
    assert_eq!(events, expected);

    let gemini = Fixture::new(PresetId::Gemini).await;
    let events = gemini.reply(sse(fixture!("gemini/thinking.sse"))).await;
    let expected = [
        thinking("**Greeting**"),
        text("Hello"),
        Ok(ChatEvent::ThinkingSignature("c2lnLTE=".into())),
        usage(4, 9, Some(7)),
        done(StopReason::EndTurn),
    ];
    assert_eq!(events, expected);

    let gemini = Fixture::new(PresetId::Gemini).await;
    let events = gemini.reply(sse(fixture!("gemini/max_tokens.sse"))).await;
    assert_eq!(events.last(), Some(&done(StopReason::MaxTokens)));
}

#[tokio::test]
async fn gemini_blocks() {
    let gemini = Fixture::new(PresetId::Gemini).await;
    let events = gemini.reply(sse(fixture!("gemini/safety.sse"))).await;
    let error = events[1].clone().unwrap_err();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0], text("Partial"));
    assert_eq!(
        gemini.text(&error, "m"),
        "Gemini blocked this reply (SAFETY)."
    );

    let gemini = Fixture::new(PresetId::Gemini).await;
    let events = gemini
        .reply(sse(fixture!("gemini/blocked_prompt.sse")))
        .await;
    let (events, kind) = failed(events);
    assert_eq!(events, []);
    let expected = ErrorKind::Blocked {
        part: BlockedPart::Prompt,
        reason: Some("PROHIBITED_CONTENT".into()),
    };
    assert_eq!(kind, expected);
    assert_eq!(gemini.requests().await.len(), 1);
}

#[tokio::test]
async fn openrouter_and_ollama_replies() {
    let events = Fixture::new(PresetId::OpenRouter)
        .await
        .reply(sse(fixture!("openrouter/reasoning.sse")))
        .await;
    let expected = [
        thinking("Let me"),
        thinking(" think"),
        text("Hello"),
        usage(10, 5, Some(3)),
        done(StopReason::EndTurn),
    ];
    assert_eq!(events, expected);

    let events = Fixture::new(PresetId::Ollama)
        .await
        .reply(ndjson(fixture!("ollama/thinking.ndjson")))
        .await;
    let expected = [
        thinking("Greet"),
        text("Hel"),
        text("lo"),
        usage(9, 4, None),
        done(StopReason::EndTurn),
    ];
    assert_eq!(events, expected);
}

#[tokio::test]
async fn incomplete_replies_end_with_closed() {
    for (preset, response, texts) in [
        (
            PresetId::Gemini,
            sse(fixture!("gemini/closed_early.sse")),
            1,
        ),
        (PresetId::Custom, sse(fixture!("custom/no_done.sse")), 2),
        (
            PresetId::Ollama,
            ndjson(fixture!("ollama/closed_early.ndjson")),
            1,
        ),
        (
            PresetId::Anthropic,
            sse(fixture!("anthropic/closed_early.sse")),
            1,
        ),
    ] {
        let events = Fixture::new(preset).await.reply(response).await;
        let (events, kind) = failed(events);
        assert_eq!(kind, ErrorKind::Network(NetworkError::Closed), "{preset:?}");
        assert_eq!(events.len(), texts, "{preset:?}");
    }
}

#[tokio::test]
async fn errors_after_partial_text_are_not_retried() {
    for (preset, response) in [
        (
            PresetId::OpenRouter,
            sse(fixture!("openrouter/mid_stream_error.sse")),
        ),
        (
            PresetId::Ollama,
            ndjson(fixture!("ollama/mid_stream_error.ndjson")),
        ),
    ] {
        let fixture = Fixture::new(preset).await;
        let mut events = fixture.reply(response).await;
        let error = events.pop().unwrap().unwrap_err();
        assert_eq!(events, [text("Hel")]);
        assert_eq!(error.kind, ErrorKind::Server);
        assert!(error.provider_message.unwrap().contains("unexpectedly"));
        assert_eq!(fixture.requests().await.len(), 1);
    }
}

// Errors and retries

#[tokio::test]
async fn transient_failure_is_retried() {
    let gemini = Fixture::new(PresetId::Gemini).await;
    gemini
        .respond(vec![
            json_body(503, fixture!("gemini/503.json")),
            sse(fixture!("gemini/text.sse")),
        ])
        .await;
    let events = gemini.ask(question("m")).await;
    assert_eq!(events[0], text("Hel"));
    assert!(events.iter().all(Result::is_ok));
    assert_eq!(gemini.waits.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn retries_wait_as_long_as_asked() {
    let gemini = Fixture::new(PresetId::Gemini).await;
    gemini
        .respond(vec![
            json_body(429, fixture!("gemini/429_per_minute.json")),
            sse(fixture!("gemini/text.sse")),
        ])
        .await;
    let events = gemini.ask(question("m")).await;
    assert!(events.iter().all(Result::is_ok));
    assert_eq!(*gemini.waits.lock().unwrap(), [Duration::from_secs(5)]);
}

#[tokio::test]
async fn retries_are_limited() {
    let groq = Fixture::new(PresetId::Groq).await;
    let limited = json_body(429, fixture!("groq/429.json")).insert_header("retry-after", "20");
    let events = groq.reply(limited).await;
    assert_eq!(groq.requests().await.len(), 3);
    let error = events[0].clone().unwrap_err();
    assert_eq!(events.len(), 1);
    assert_eq!(error.kind, ErrorKind::RateLimited);
    assert_eq!(
        groq.text(&error, "m"),
        "Groq is rate limiting requests; try again in 20 s."
    );
}

#[tokio::test]
async fn failures_that_are_not_retried() {
    for (preset, response, kind, message) in [
        (
            PresetId::Gemini,
            json_body(429, fixture!("gemini/429_per_day.json")),
            ErrorKind::Quota(Quota::Daily),
            "Daily free limit reached for gemini-2.5-flash; it resets at midnight Pacific time.",
        ),
        (
            PresetId::Gemini,
            json_body(400, fixture!("gemini/400_api_key_invalid.json")),
            ErrorKind::Auth,
            "Gemini rejected the API key. Check it in Settings → Providers.",
        ),
        (
            PresetId::OpenRouter,
            json_body(402, fixture!("openrouter/402.json")),
            ErrorKind::Quota(Quota::Balance),
            "Your OpenRouter balance is too low; a negative balance blocks free models too.",
        ),
        (
            PresetId::Groq,
            json_body(413, fixture!("groq/413_tpm.json")),
            ErrorKind::TooLargeForLimit,
            "This conversation is larger than Groq's per-minute token limit for gemini-2.5-flash.",
        ),
        (
            PresetId::Groq,
            json_body(429, fixture!("groq/429.json")).insert_header("retry-after", "120"),
            ErrorKind::RateLimited,
            "Groq is rate limiting requests; try again in 2 min.",
        ),
        (
            PresetId::Ollama,
            json_body(404, fixture!("ollama/404.json")),
            ErrorKind::ModelNotFound,
            "Ollama has no model gemini-2.5-flash.",
        ),
        (
            PresetId::Custom,
            ResponseTemplate::new(200).set_body_raw("<html>", "text/html"),
            ErrorKind::Protocol,
            "Custom sent a reply Parley does not understand.",
        ),
    ] {
        let fixture = Fixture::new(preset).await;
        fixture.respond(vec![response]).await;
        let events = fixture.ask(question("gemini-2.5-flash")).await;
        let error = events[0].clone().unwrap_err();
        assert_eq!(events.len(), 1);
        assert_eq!(error.kind, kind);
        assert_eq!(fixture.text(&error, "gemini-2.5-flash"), message);
        assert_eq!(fixture.requests().await.len(), 1, "{kind:?}");
    }
}

#[tokio::test]
async fn daily_openrouter_limit() {
    let openrouter = Fixture::new(PresetId::OpenRouter).await;
    let response = json_body(429, fixture!("openrouter/429.json"))
        .insert_header("X-RateLimit-Reset", "9999999999000");
    let (_, kind) = failed(openrouter.reply(response).await);
    assert_eq!(kind, ErrorKind::Quota(Quota::Daily));
    assert_eq!(openrouter.requests().await.len(), 1);
}

#[tokio::test]
async fn a_quoted_key_is_hidden() {
    let custom = Fixture::new(PresetId::Groq).await;
    let body = format!(r#"{{"error": {{"message": "bad key {KEY}"}}}}"#);
    let events = custom.reply(json_body(401, &body)).await;
    let error = events[0].clone().unwrap_err();
    assert_eq!(error.provider_message.as_deref(), Some("bad key ***"));
    assert!(!format!("{error:?}").contains(KEY));
}

/// The app starts offline with the lists of the last run.
#[test]
fn cached_capabilities_before_any_request() {
    let endpoint = endpoint_at(PresetId::OpenRouter, "http://localhost:1".into());
    let capabilities = Capabilities {
        temperature: false,
        max_output_tokens: Some(100),
        ..Capabilities::default()
    };
    let listed = ModelInfo {
        id: "z/thinker".into(),
        capabilities: Some(capabilities.clone()),
        ..ModelInfo::default()
    };
    let protocol = protocol_for(&endpoint, None, Some(vec![listed]), &Shared::default());
    assert_eq!(protocol.capabilities("z/thinker"), capabilities);
    assert_eq!(protocol.capabilities("other"), Capabilities::default());
}

#[tokio::test]
async fn missing_key_fails_without_a_request() {
    let server = MockServer::start().await;
    let endpoint = endpoint_at(PresetId::Groq, server.uri());
    let protocol = protocol_for(&endpoint, None, None, &Shared::default());
    let events: Vec<_> = protocol.stream(question("m")).collect().await;
    assert_eq!(events, [Err(ErrorKind::Auth.into())]);
    assert_eq!(protocol.verify().await, Err(ErrorKind::Auth.into()));
    assert_eq!(protocol.models().await, Err(ErrorKind::Auth.into()));
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
}

#[tokio::test]
async fn refused_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let endpoint = endpoint_at(PresetId::Ollama, format!("http://127.0.0.1:{port}"));
    let (protocol, waits) = connect(&endpoint);
    let kind = ErrorKind::Network(NetworkError::Connect);

    let (_, streamed) = failed(protocol.stream(question("m")).collect().await);
    assert_eq!(streamed, kind);
    let waits = waits.lock().unwrap().clone();
    assert_eq!(waits.len(), 2);
    assert!(waits[0] < waits[1]);
    let error = protocol.verify().await.unwrap_err();
    assert_eq!(error.kind, kind);
    assert_eq!(
        error.user_message(&EndpointContext {
            endpoint: &endpoint,
            model: "m"
        }),
        format!("Cannot reach Ollama at http://127.0.0.1:{port}. Is Ollama running?")
    );
    assert_eq!(protocol.models().await.unwrap_err().kind, kind);
}

#[tokio::test]
async fn unknown_host() {
    let endpoint = endpoint_at(PresetId::Custom, "http://parley.invalid/v1".into());
    let (protocol, _) = connect(&endpoint);
    let error = protocol.verify().await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::Network(NetworkError::Dns));
}

#[tokio::test]
async fn unusable_base_url() {
    let endpoint = endpoint_at(PresetId::Custom, "not a url".into());
    let (protocol, _) = connect(&endpoint);
    let error = protocol.verify().await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    let (events, _) = failed(protocol.stream(question("m")).collect().await);
    assert_eq!(events, []);
}

// Cancellation and timeouts

/// Accepts one connection, reads the request and starts an SSE reply.
async fn slow_server(listener: TcpListener) -> TcpStream {
    let chunk = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hel\"}}]}\n\n";
    slow_server_with(listener, chunk).await
}

async fn slow_server_with(listener: TcpListener, chunk: &str) -> TcpStream {
    let (mut stream, _) = listener.accept().await.unwrap();
    let mut request = [0; 4096];
    let n = stream.read(&mut request).await.unwrap();
    assert!(n > 0);
    let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n";
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(chunk.as_bytes()).await.unwrap();
    stream
}

async fn slow_endpoint() -> (Endpoint, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    (endpoint_at(PresetId::Custom, url), listener)
}

#[tokio::test]
async fn dropping_the_stream_closes_the_connection() {
    let (endpoint, listener) = slow_endpoint().await;
    let (protocol, _) = connect(&endpoint);
    let mut reply = protocol.stream(question("m"));
    let (event, mut connection) = tokio::join!(reply.next(), slow_server(listener));
    assert_eq!(event, Some(text("Hel")));

    let start = Instant::now();
    drop(reply);
    let mut rest = Vec::new();
    let closed = connection.read_to_end(&mut rest);
    let closed = tokio::time::timeout(Duration::from_secs(5), closed).await;
    assert!(closed.is_ok(), "still open");
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn silence_times_out() {
    let (endpoint, listener) = slow_endpoint().await;
    let (protocol, _) = connect(&endpoint);
    let mut reply = protocol.stream(question("m"));
    let (event, connection) = tokio::join!(reply.next(), slow_server(listener));
    assert_eq!(event, Some(text("Hel")));

    // With paused time the runtime skips ahead to the next timer.
    tokio::time::pause();
    let start = tokio::time::Instant::now();
    let error = reply.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind, ErrorKind::Network(NetworkError::Timeout));
    let waited = start.elapsed().as_secs();
    assert!((1799..=1801).contains(&waited), "{waited} s");
    assert_eq!(reply.next().await, None);
    drop(connection);
}

// Models and verify

fn ids(models: &[ModelInfo]) -> Vec<&str> {
    models.iter().map(|m| m.id.as_str()).collect()
}

#[tokio::test]
async fn gemini_models() {
    let gemini = Fixture::new(PresetId::Gemini).await;
    for (page, token) in [
        (fixture!("gemini/models_page_1.json"), None),
        (fixture!("gemini/models_page_2.json"), Some("page+2/=")),
    ] {
        let mock = Mock::given(method("GET"))
            .and(path("/v1beta/models"))
            .and(query_param("pageSize", "1000"));
        let mock = match token {
            Some(token) => mock.and(query_param("pageToken", token)),
            None => mock.and(query_param_is_missing("pageToken")),
        };
        mock.respond_with(json_body(200, page))
            .mount(&gemini.server)
            .await;
    }
    let models = gemini.protocol.models().await.unwrap();
    assert_eq!(
        ids(&models),
        [
            "gemini-2.5-flash-lite",
            "gemini-3.8-flash",
            "gemini-3.5-flash-lite",
            "gemma-3-27b-it"
        ]
    );
    assert_eq!(
        default_model(PresetId::Gemini, &models),
        Some("gemini-3.5-flash-lite")
    );
    assert_eq!(models[0].display_name, "Gemini 2.5 Flash-Lite");

    let flash = gemini.protocol.capabilities("gemini-3.8-flash");
    assert!(flash.images && flash.pdf && flash.thinking_output);
    assert_eq!(flash.max_temperature, Some(2.0));
    assert_eq!(flash.context_window, Some(1_048_576));
    assert_eq!(flash.max_output_tokens, Some(65_536));
    let gemma = gemini.protocol.capabilities("gemma-3-27b-it");
    assert!(!gemma.system_prompt && !gemma.thinking_output);
    for request in gemini.requests().await {
        assert_eq!(request.headers["x-goog-api-key"], KEY);
    }
}

#[tokio::test]
async fn openrouter_models() {
    let openrouter = Fixture::new(PresetId::OpenRouter).await;
    for (page, param, value) in [
        (fixture!("openrouter/models_page_1.json"), "limit", "1000"),
        (fixture!("openrouter/models_page_2.json"), "offset", "2"),
    ] {
        Mock::given(method("GET"))
            .and(path("/api/v1/models"))
            .and(query_param(param, value))
            .respond_with(json_body(200, page))
            .mount(&openrouter.server)
            .await;
    }
    let models = openrouter.protocol.models().await.unwrap();
    let free: Vec<_> = models.iter().map(|m| (m.id.as_str(), m.free)).collect();
    assert_eq!(
        free,
        [
            ("meta-llama/llama-3.3-70b-instruct:free", true),
            ("anthropic/claude-sonnet-5.5", false),
            ("openrouter/free", true),
        ]
    );
    let llama = models[0].capabilities.as_ref().unwrap();
    assert!(llama.temperature && !llama.images && llama.reasoning.is_empty());
    let sonnet = models[1].capabilities.as_ref().unwrap();
    assert!(!sonnet.temperature && sonnet.images && sonnet.pdf && sonnet.thinking_output);
    assert_eq!(sonnet.max_output_tokens, Some(64_000));
    assert_eq!(sonnet.reasoning.len(), 4);
}

#[tokio::test]
async fn groq_and_custom_models() {
    let groq = Fixture::new(PresetId::Groq).await;
    groq.list("/api/v1/models", fixture!("groq/models.json"))
        .await;
    let models = groq.protocol.models().await.unwrap();
    assert_eq!(
        ids(&models),
        [
            "openai/gpt-oss-120b",
            "qwen/qwen3.8-27b",
            "llama-3.3-70b-versatile"
        ]
    );
    let gpt_oss = groq.protocol.capabilities("openai/gpt-oss-120b");
    assert_eq!(gpt_oss.max_output_tokens, Some(65_536));
    assert_eq!(gpt_oss.context_window, Some(131_072));
    assert_eq!(gpt_oss.reasoning.len(), 3);
    assert!(groq.protocol.capabilities("qwen/qwen3.8-27b").images);

    let custom = Fixture::new(PresetId::Custom).await;
    custom
        .list("/api/v1/models", fixture!("custom/models.json"))
        .await;
    let models = custom.protocol.models().await.unwrap();
    assert_eq!(ids(&models), ["qwen/qwen3-8b", "gemma-3-4b"]);
    let bare = Fixture::new(PresetId::Custom).await;
    let list = r#"[{"id": "tts-1"}, {"id": "/Users/scotts/image/m.gguf"}]"#;
    bare.list("/api/v1/models", list).await;
    assert_eq!(
        ids(&bare.protocol.models().await.unwrap()),
        ["/Users/scotts/image/m.gguf"]
    );
    assert_eq!(bare.protocol.verify().await, Ok(()));
    let empty = Fixture::new(PresetId::Custom).await;
    empty.list("/api/v1/models", r#"{"data": null}"#).await;
    assert_eq!(empty.protocol.models().await, Ok(vec![]));
}

#[tokio::test]
async fn ollama_models() {
    let ollama = Fixture::new(PresetId::Ollama).await;
    ollama.list("/api/tags", fixture!("ollama/tags.json")).await;
    for (model, response) in [
        (
            "qwen3:8b",
            json_body(200, r#"{"capabilities": ["completion", "thinking"]}"#),
        ),
        // Without details the model stays.
        ("gemma3:4b", ResponseTemplate::new(500)),
        (
            "nomic-embed-text:latest",
            json_body(200, r#"{"capabilities": ["embedding"]}"#),
        ),
    ] {
        Mock::given(path("/api/show"))
            .and(wiremock::matchers::body_json(json!({"model": model})))
            .respond_with(response)
            .mount(&ollama.server)
            .await;
    }
    let models = ollama.protocol.models().await.unwrap();
    assert_eq!(ids(&models), ["qwen3:8b", "gemma3:4b"]);
    assert!(ollama.protocol.capabilities("qwen3:8b").thinking_output);
    // Its details are not known, so the server decides.
    let support = ollama.protocol.attachment_support("gemma3:4b").await;
    assert!(support.images);
}

#[tokio::test]
async fn gemini_chunk_without_candidates_is_skipped() {
    let chunk = |body: &str| format!("data: {body}\n\n");
    let body = [
        chunk(
            r#"{"candidates":[{"content":{"parts":[{"text":"error"}],"role":"model"}}],"promptFeedback":{"safetyRatings":[]}}"#,
        ),
        chunk(r#"{"usageMetadata":{"promptTokenCount":3},"modelVersion":"m"}"#),
        chunk(
            r#"{"candidates":[{"content":{"parts":[{"text":"lo"}],"role":"model"},"finishReason":"STOP"}]}"#,
        ),
    ];
    let gemini = Fixture::new(PresetId::Gemini).await;
    let events = gemini.reply(sse(&body.concat())).await;
    assert_eq!(events[..2], [text("error"), text("lo")]);
    let done = ChatEvent::Done {
        stop_reason: StopReason::EndTurn,
    };
    assert_eq!(events.last(), Some(&Ok(done)));
}

#[tokio::test]
async fn json_error_instead_of_a_stream() {
    let custom = Fixture::new(PresetId::Custom).await;
    let body = r#"{"error": {"code": 402, "message": "No credit left"}}"#;
    Mock::given(method("POST"))
        .respond_with(json_body(200, body))
        .mount(&custom.server)
        .await;
    let events: Vec<_> = custom.protocol.stream(question("m")).collect().await;
    let error = events[0].clone().unwrap_err();
    assert_eq!(error.kind, ErrorKind::Quota(Quota::Balance));
    assert_eq!(error.provider_message.as_deref(), Some("No credit left"));
}

#[tokio::test]
async fn ollama_default_tag_may_be_left_out() {
    let ollama = Fixture::new(PresetId::Ollama).await;
    let tags = r#"{"models": [{"name": "deepseek-r1:latest"}]}"#;
    ollama.list("/api/tags", tags).await;
    let details = json_body(200, r#"{"capabilities": ["completion", "thinking"]}"#);
    Mock::given(path("/api/show"))
        .respond_with(details)
        .mount(&ollama.server)
        .await;
    ollama.protocol.models().await.unwrap();
    assert!(ollama.protocol.capabilities("deepseek-r1").thinking_output);
}

#[tokio::test]
async fn verify_calls() {
    for (preset, at) in [
        (PresetId::Ollama, "/api/tags"),
        (PresetId::Gemini, "/v1beta/models"),
        (PresetId::OpenRouter, "/api/v1/key"),
        (PresetId::Groq, "/api/v1/models"),
        (PresetId::Anthropic, "/v1/models"),
        (PresetId::Custom, "/api/v1/models"),
    ] {
        let fixture = Fixture::new(preset).await;
        fixture.list(at, r#"{"models": [], "data": []}"#).await;
        assert_eq!(fixture.protocol.verify().await, Ok(()), "{preset:?}");

        let other = Fixture::new(preset).await;
        other.list(at, r#"{"error": "unexpected endpoint"}"#).await;
        let error = other.protocol.verify().await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::Protocol, "{preset:?}");
    }

    let openrouter = Fixture::new(PresetId::OpenRouter).await;
    Mock::given(path("/api/v1/key"))
        .respond_with(json_body(401, fixture!("openrouter/401.json")))
        .mount(&openrouter.server)
        .await;
    let error = openrouter.protocol.verify().await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::Auth);
    assert!(
        error
            .provider_message
            .unwrap()
            .starts_with("Invalid API key")
    );
}

#[tokio::test]
async fn custom_server_without_a_models_list() {
    let mut custom = Fixture::new(PresetId::Custom).await;
    assert_eq!(custom.protocol.models().await, Ok(vec![]));
    let error = custom.protocol.verify().await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::ModelNotFound);
    assert!(custom.text(&error, "").contains("enter a model id"));

    // With a model id a short chat proves that it works.
    custom.endpoint.default_model = Some("local".into());
    let (protocol, _) = connect(&custom.endpoint);
    custom
        .respond(vec![
            sse(fixture!("custom/text.sse")),
            ResponseTemplate::new(401),
        ])
        .await;
    assert_eq!(protocol.verify().await, Ok(()));
    let request = custom.requests().await.pop().unwrap();
    let body: Value = request.body_json().unwrap();
    assert_eq!(body["model"], "local");
    assert_eq!(body["max_tokens"], 1);
    assert_eq!(protocol.verify().await.unwrap_err().kind, ErrorKind::Auth);

    // The other presets have a list; without one the base URL is wrong.
    let groq = Fixture::new(PresetId::Groq).await;
    let error = groq.protocol.verify().await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
}
