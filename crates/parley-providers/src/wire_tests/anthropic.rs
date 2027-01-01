//! Anthropic: request bodies, streams, errors and models. The fixtures follow
//! the API docs of 2027-01; none was recorded.

use genai::chat::{ChatMessage as GenaiMessage, ChatOptions, ChatRequest as GenaiRequest};
use parley_core::llm::ThinkingBlock;

use super::*;
use crate::anthropic::options::with_version;
use crate::options::service_target;
use ReasoningEffort::{High, Low, Max, Medium, Off, XHigh};

const MODEL: &str = "claude-opus-5-6";

async fn anthropic() -> Fixture {
    Fixture::new(PresetId::Anthropic).await
}

async fn body(request: ChatRequest) -> Value {
    anthropic().await.sent(request).await.1
}

#[tokio::test]
async fn headers_and_url() {
    let anthropic = anthropic().await;
    let (target, _) = anthropic.sent(question(MODEL)).await;
    assert_eq!(target, "/v1/messages?");
    let headers = anthropic.requests().await.pop().unwrap().headers;
    assert_eq!(headers["x-api-key"], KEY);
    assert_eq!(headers["anthropic-version"], crate::anthropic::VERSION);
    assert!(!headers.contains_key("authorization"));
}

#[tokio::test]
async fn version_can_be_overridden() {
    let anthropic = anthropic().await;
    let base_url = format!("{}/v1/", anthropic.server.uri());
    let key = Redacted::new(KEY.to_owned());
    let preset = info(PresetId::Anthropic);
    let options = with_version(ChatOptions::default(), Some("2026-10-21"));
    anthropic
        .respond(vec![sse(fixture!("anthropic/text.sse"))])
        .await;
    let shared = Shared::default();
    let genai = &shared.clients(&base_url).genai;
    let target = service_target(preset, &base_url, Some(&key), MODEL);
    let request = GenaiRequest::new(vec![GenaiMessage::user("Hi")]);
    let reply = genai.exec_chat_stream(target, request, Some(&options));
    let _: Vec<_> = reply.await.unwrap().stream.collect().await;
    let headers = anthropic.requests().await.pop().unwrap().headers;
    let versions: Vec<_> = headers.get_all("anthropic-version").iter().collect();
    assert_eq!(versions, ["2026-10-21"]);
}

/// Exactly these fields, whatever genai knows about the model.
#[tokio::test]
async fn thinking_in_the_body() {
    let adaptive = || json!({"type": "adaptive", "display": "summarized"});
    for (model, effort, thinking, sent_effort) in [
        (MODEL, None, adaptive(), Value::Null),
        (MODEL, Some(High), adaptive(), "high".into()),
        (MODEL, Some(Max), adaptive(), "max".into()),
        ("claude-sonnet-6", Some(Low), adaptive(), "low".into()),
        (
            "claude-opus-5",
            Some(Off),
            json!({"type": "disabled"}),
            Value::Null,
        ),
        (
            "claude-sonnet-5-5",
            Some(Off),
            json!({"type": "between_tools"}),
            Value::Null,
        ),
        ("claude-opus-4-8", None, Value::Null, Value::Null),
        ("claude-opus-4-8", Some(XHigh), adaptive(), "xhigh".into()),
        (
            "claude-haiku-4-5",
            Some(Medium),
            json!({"type": "enabled", "budget_tokens": 8000}),
            Value::Null,
        ),
        ("claude-haiku-4-5", None, Value::Null, Value::Null),
    ] {
        let request = match effort {
            Some(effort) => with_effort(model, effort),
            None => question(model),
        };
        let body = body(request).await;
        assert_eq!(body["model"], model);
        assert_eq!(body["thinking"], thinking, "{model} {effort:?}");
        assert_eq!(
            body["output_config"]["effort"], sent_effort,
            "{model} {effort:?}"
        );
        // Required by the API, and above the budget.
        assert!(body["max_tokens"].as_u64().unwrap() > 8000, "{model}");
    }
}

#[tokio::test]
async fn temperature_system_and_max_tokens() {
    let request = |model| ChatRequest {
        system: Some("Be brief.".into()),
        params: Params {
            temperature: Some(1.5),
            max_tokens: Some(500),
            reasoning: None,
        },
        ..question(model)
    };
    let older = body(request("claude-haiku-4-5")).await;
    assert_eq!(older["temperature"], 1.0);
    assert_eq!(older["max_tokens"], 500);
    assert_eq!(older["system"], "Be brief.");
    assert_eq!(older["messages"][0]["role"], "user");
    assert_eq!(older["messages"].as_array().unwrap().len(), 1);
    assert_eq!(older.get("top_p"), None);
    let newer = body(request(MODEL)).await;
    assert_eq!(newer.get("temperature"), None);
    let mut thinking = request("claude-haiku-4-5");
    thinking.params.reasoning = Some(Low);
    let thinking = body(thinking).await;
    assert_eq!(thinking.get("temperature"), None);
    assert_eq!(thinking["max_tokens"], 1024 + 4096);
}

#[tokio::test]
async fn attachments() {
    let body = body(with_files(&[IMAGE, PDF, TEXT])).await;
    let content = &body["messages"][0]["content"];
    assert_eq!(content[0]["type"], "image");
    assert_eq!(content[0]["source"]["data"], "YWJj");
    assert_eq!(content[1]["type"], "document");
    assert_eq!(content[1]["source"]["media_type"], "application/pdf");
    assert_eq!(content[2], json!({"type": "text", "text": TEXT_SENT}));
}

// Thinking blocks

fn block(text: &str, signature: &str) -> ThinkingBlock {
    ThinkingBlock {
        text: text.into(),
        signature: signature.into(),
        redacted: false,
    }
}

const REDACTED: &str = r#"{"type":"redacted_thinking","data":"RW5jcnlwdGVk"}"#;

fn redacted() -> ThinkingBlock {
    ThinkingBlock {
        redacted: true,
        ..block("", REDACTED)
    }
}

#[tokio::test]
async fn thinking_blocks_of_a_reply() {
    for (response, deltas, blocks) in [
        (
            fixture!("anthropic/thinking.sse"),
            vec!["Compare", " both."],
            vec![block("Compare both.", "c2ln")],
        ),
        (
            fixture!("anthropic/two_blocks.sse"),
            vec!["One.", "Two."],
            vec![block("One.", "c2lnMQ=="), block("Two.", "c2lnMg==")],
        ),
        (
            fixture!("anthropic/omitted.sse"),
            vec![],
            vec![block("", "c2lnMQ=="), block("", "c2lnMg==")],
        ),
        (
            fixture!("anthropic/redacted.sse"),
            vec!["One."],
            vec![block("One.", "c2lnMQ=="), redacted()],
        ),
    ] {
        let events = anthropic().await.reply(sse(response)).await;
        let mut expected: Vec<_> = deltas.into_iter().map(thinking).collect();
        expected.extend([
            text("Hello"),
            Ok(ChatEvent::ThinkingBlocks(blocks)),
            usage(25, 40, Some(20)),
            done(StopReason::EndTurn),
        ]);
        assert_eq!(events, expected);
    }
}

/// A second turn after a reply of `model` with these blocks.
fn second_turn(model: &str, blocks: Vec<ThinkingBlock>) -> ChatRequest {
    let thinking = blocks.into_iter().map(|block| Part::Thinking {
        text: block.text,
        signature: Some(block.signature),
        redacted: block.redacted,
        model: Some(model.into()),
    });
    let unsigned = Part::Thinking {
        text: "unsigned".into(),
        signature: None,
        redacted: false,
        model: Some(model.into()),
    };
    ChatRequest {
        messages: vec![
            ChatMessage::text(Role::User, "Hi"),
            ChatMessage {
                role: Role::Assistant,
                parts: thinking
                    .chain([unsigned, Part::Text("Hello".into())])
                    .collect(),
            },
            ChatMessage::text(Role::User, "Bye"),
        ],
        ..question(MODEL)
    }
}

#[tokio::test]
async fn thinking_blocks_go_back_to_their_model() {
    let blocks = || vec![block("One.", "s1"), redacted(), block("", "s2")];
    let same = body(second_turn(MODEL, blocks())).await;
    assert_eq!(
        same["messages"][1]["content"],
        json!([
            {"type": "thinking", "thinking": "One.", "signature": "s1"},
            {"type": "redacted_thinking", "data": "RW5jcnlwdGVk"},
            {"type": "thinking", "thinking": "", "signature": "s2"},
            {"type": "text", "text": "Hello"},
        ])
    );
    let other = body(second_turn("claude-opus-5-5", blocks())).await;
    assert_eq!(other["messages"][1]["content"], "Hello");
}

#[tokio::test]
async fn rejected_thinking_is_left_out() {
    let anthropic = anthropic().await;
    anthropic
        .respond(vec![
            json_body(400, fixture!("anthropic/400_binding.json")),
            sse(fixture!("anthropic/text.sse")),
        ])
        .await;
    let request = second_turn(MODEL, vec![block("One.", "s1"), redacted()]);
    let events = anthropic.ask(request).await;
    assert_eq!(events[0], text("Hel"));
    let requests = anthropic.requests().await;
    let content = |index: usize| {
        let body: Value = requests[index].body_json().unwrap();
        body["messages"][1]["content"].clone()
    };
    assert_eq!(content(0).as_array().unwrap().len(), 3);
    assert_eq!(content(1), "Hello");
    assert!(anthropic.waits.lock().unwrap().is_empty());
}

/// The same error again must not loop.
#[tokio::test]
async fn rejected_thinking_is_left_out_once() {
    for (request, sent) in [
        (second_turn(MODEL, vec![block("One.", "s1")]), 2),
        (question(MODEL), 1),
    ] {
        let anthropic = anthropic().await;
        anthropic
            .respond(vec![json_body(400, fixture!("anthropic/400_binding.json"))])
            .await;
        let (events, kind) = failed(anthropic.ask(request).await);
        assert_eq!((events, kind), (vec![], ErrorKind::InvalidRequest));
        assert_eq!(anthropic.requests().await.len(), sent);
    }
}

// Streams

#[tokio::test]
async fn replies() {
    let hello = || vec![text("Hel"), text("lo")];
    for (response, texts, stop_reason) in [
        (fixture!("anthropic/text.sse"), hello(), StopReason::EndTurn),
        (
            fixture!("anthropic/refusal.sse"),
            vec![text("I")],
            StopReason::Refusal,
        ),
        (
            fixture!("anthropic/max_tokens.sse"),
            vec![text("Hel")],
            StopReason::MaxTokens,
        ),
        (
            fixture!("anthropic/context_window.sse"),
            vec![text("Hel")],
            StopReason::MaxTokens,
        ),
        (
            fixture!("anthropic/unknown.sse"),
            vec![text("Hello")],
            StopReason::EndTurn,
        ),
    ] {
        let events = anthropic().await.reply(sse(response)).await;
        let end = [usage(25, 15, None), done(stop_reason)];
        assert_eq!(events, [texts, end.into()].concat());
    }
}

// Errors

#[tokio::test]
async fn overload_before_the_reply_is_retried() {
    let anthropic = anthropic().await;
    let overloaded = || json_body(529, fixture!("anthropic/529.json"));
    anthropic
        .respond(vec![
            overloaded(),
            overloaded(),
            sse(fixture!("anthropic/text.sse")),
        ])
        .await;
    let events = anthropic.ask(question(MODEL)).await;
    assert_eq!(events[0], text("Hel"));
    assert!(events.iter().all(Result::is_ok));
    assert_eq!(anthropic.waits.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn overload_after_text_ends_the_reply() {
    let anthropic = anthropic().await;
    let mut events = anthropic
        .reply(sse(fixture!("anthropic/overloaded.sse")))
        .await;
    let error = events.pop().unwrap().unwrap_err();
    assert_eq!(events, [text("Hel")]);
    assert_eq!(error.kind, ErrorKind::Overloaded);
    assert_eq!(
        anthropic.text(&error, MODEL),
        "Anthropic is overloaded right now. Try again in a moment."
    );
    assert_eq!(anthropic.requests().await.len(), 1);
}

#[tokio::test]
async fn errors_by_type() {
    let balance = ErrorKind::Quota(Quota::Balance);
    for (status, body, retry_after, kind, requests) in [
        (
            400,
            fixture!("anthropic/400_context.json"),
            None,
            ErrorKind::ContextTooLong,
            1,
        ),
        (
            400,
            fixture!("anthropic/400_credit.json"),
            None,
            balance.clone(),
            1,
        ),
        (
            401,
            fixture!("anthropic/401.json"),
            None,
            ErrorKind::Auth,
            1,
        ),
        (
            402,
            fixture!("anthropic/402.json"),
            None,
            balance.clone(),
            1,
        ),
        (
            403,
            fixture!("anthropic/403.json"),
            None,
            ErrorKind::Permission,
            1,
        ),
        (
            404,
            fixture!("anthropic/404.json"),
            None,
            ErrorKind::ModelNotFound,
            1,
        ),
        (
            413,
            fixture!("anthropic/413.json"),
            None,
            ErrorKind::ContextTooLong,
            1,
        ),
        (
            429,
            fixture!("anthropic/429.json"),
            Some("7"),
            ErrorKind::RateLimited,
            3,
        ),
        (
            429,
            fixture!("anthropic/429.json"),
            None,
            ErrorKind::RateLimited,
            1,
        ),
        (429, fixture!("anthropic/429_cap.json"), None, balance, 1),
        (
            500,
            fixture!("anthropic/500.json"),
            None,
            ErrorKind::Server,
            3,
        ),
        (
            529,
            fixture!("anthropic/529.json"),
            None,
            ErrorKind::Overloaded,
            3,
        ),
    ] {
        let anthropic = anthropic().await;
        let mut response = json_body(status, body);
        if let Some(wait) = retry_after {
            response = response.insert_header("retry-after", wait);
        }
        let events = anthropic.reply(response).await;
        let error = events[0].clone().unwrap_err();
        assert_eq!(error.kind, kind, "{status}");
        assert_eq!(
            error.retry_after,
            retry_after.map(|_| Duration::from_secs(7))
        );
        assert_eq!(anthropic.requests().await.len(), requests, "{status}");
    }
}

// Models

#[tokio::test]
async fn models_of_all_pages() {
    let anthropic = anthropic().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(query_param("limit", "1000"))
        .and(query_param_is_missing("after_id"))
        .respond_with(json_body(200, fixture!("anthropic/models_page_1.json")))
        .mount(&anthropic.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(query_param("after_id", "claude-sonnet-5-5"))
        .respond_with(json_body(200, fixture!("anthropic/models_page_2.json")))
        .mount(&anthropic.server)
        .await;
    let models = anthropic.protocol.models().await.unwrap();
    let names: Vec<_> = models.iter().map(|m| m.display_name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Claude Opus 5.6",
            "Claude Sonnet 5.5",
            "Claude Opus 4.6 (deprecated)",
            "Claude Haiku 4.5"
        ]
    );
    let request = &anthropic.requests().await[0];
    assert_eq!(request.headers["x-api-key"], KEY);
    assert_eq!(
        request.headers["anthropic-version"],
        crate::anthropic::VERSION
    );

    for (model, reasoning, max_tokens) in [
        (
            "claude-opus-5-6",
            vec![Low, Medium, High, XHigh, Max],
            Some(128_000),
        ),
        (
            "claude-sonnet-5-5",
            vec![Off, Low, Medium, High, XHigh, Max],
            Some(128_000),
        ),
        (
            "claude-opus-4-6",
            vec![Off, Low, Medium, High, Max],
            Some(128_000),
        ),
        // `capabilities: null`.
        (
            "claude-haiku-4-5-20251001",
            vec![Off, Low, Medium, High],
            None,
        ),
    ] {
        let capabilities = anthropic.protocol.capabilities(model);
        let efforts: Vec<_> = capabilities.reasoning.iter().copied().collect();
        assert_eq!(efforts, reasoning, "{model}");
        assert!(capabilities.images && capabilities.pdf);
        assert_eq!(capabilities.max_output_tokens, max_tokens, "{model}");
    }

    let (_, body) = anthropic.sent(question(MODEL)).await;
    assert_eq!(body["max_tokens"], 128_000);
}

#[tokio::test]
async fn wrong_key() {
    let anthropic = anthropic().await;
    Mock::given(method("GET"))
        .respond_with(json_body(401, fixture!("anthropic/401.json")))
        .mount(&anthropic.server)
        .await;
    let error = anthropic.protocol.verify().await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::Auth);
    assert_eq!(
        anthropic.text(&error, ""),
        "Anthropic rejected the API key. Check it in Settings → Providers."
    );
    let error = anthropic.protocol.models().await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::Auth);
}
