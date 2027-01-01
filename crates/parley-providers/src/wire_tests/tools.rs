//! Tools on the wire.

use parley_core::tools::ToolSpec;

use super::*;

const MODEL: &str = "gemini-3.8-flash";

/// As MCP servers send them.
pub(super) fn schema() -> Value {
    json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": {
            "q": {"anyOf": [{"type": "string"}, {"$ref": "#/$defs/query"}]},
        },
        "$defs": {"query": {"type": "object"}},
        "required": ["q"],
        "additionalProperties": false,
    })
}

pub(super) fn with_tools(request: ChatRequest) -> ChatRequest {
    let tool = |name: &str| ToolSpec {
        name: name.into(),
        description: format!("Runs {name}"),
        input_schema: schema(),
    };
    ChatRequest {
        tools: vec![tool("find"), tool("list")],
        ..request
    }
}

pub(super) fn call(id: &str, name: &str, signature: Option<&str>) -> Part {
    Part::ToolUse {
        id: id.into(),
        name: name.into(),
        input: json!({"q": id}),
        signatures: signature.map(str::to_owned).into_iter().collect(),
    }
}

pub(super) fn result(id: &str, name: &str, content: Vec<Part>, is_error: bool) -> Part {
    Part::ToolResult {
        tool_use_id: id.into(),
        name: name.into(),
        content,
        is_error,
    }
}

/// Two calls with results, one of them with an image.
pub(super) fn second_step(ids: [&str; 2], signature: Option<&str>) -> ChatRequest {
    let [first, second] = ids;
    let image = attached(AttachmentKind::Image, "a.png", "image/png", b"abc");
    let found = vec![Part::Text("found".into()), image];
    let missing = vec![Part::Text("file not found".into())];
    with_tools(ChatRequest {
        messages: vec![
            ChatMessage::text(Role::User, "Hi"),
            ChatMessage {
                role: Role::Assistant,
                parts: vec![
                    Part::Text("Let me look.".into()),
                    call(first, "find", signature),
                    call(second, "list", None),
                ],
            },
            ChatMessage {
                role: Role::Tool,
                parts: vec![
                    result(first, "find", found, false),
                    result(second, "list", missing, true),
                ],
            },
        ],
        ..question(MODEL)
    })
}

#[tokio::test]
async fn gemini_request() {
    let gemini = Fixture::new(PresetId::Gemini).await;
    let request = second_step(["call#find#0", "fc-2"], Some("c2lnLTE="));
    let (_, body) = gemini.sent(request).await;
    let declared = &body["tools"][0]["functionDeclarations"];
    assert_eq!(
        declared[0],
        json!({
            "name": "find",
            "description": "Runs find",
            "parametersJsonSchema": schema(),
        })
    );
    assert_eq!(declared[1]["name"], "list");
    let contents = body["contents"].as_array().unwrap();
    assert_eq!(
        contents[1]["parts"],
        json!([
            {"text": "Let me look."},
            {
                "functionCall": {"name": "find", "args": {"q": "call#find#0"}},
                "thoughtSignature": "c2lnLTE=",
            },
            {"functionCall": {"id": "fc-2", "name": "list", "args": {"q": "fc-2"}}},
        ])
    );
    // Both in one turn, in the order of the calls.
    assert_eq!(contents[2]["role"], "user");
    let results = contents[2]["parts"].as_array().unwrap();
    let results: Vec<_> = results
        .iter()
        .map(|part| &part["functionResponse"])
        .collect();
    assert_eq!(results.len(), 2, "{contents:?}");
    assert_eq!(results[0]["name"], "find");
    assert_eq!(results[0].get("id"), None);
    assert_eq!(results[1]["name"], "list");
    assert_eq!(results[1]["id"], "fc-2");
    let text = results[1]["response"].to_string();
    assert!(text.contains("Error: file not found"), "{text}");
    assert_eq!(
        contents[3],
        json!({"role": "user", "parts": [
            {"text": "Images returned by find:"},
            {"inline_data": {"mime_type": "image/png", "data": "YWJj"}},
        ]})
    );
}

#[tokio::test]
async fn openai_compatible_request() {
    let detail = r#"{"type":"reasoning.encrypted","data":"x","index":0}"#;
    for preset in [PresetId::OpenRouter, PresetId::Groq, PresetId::Custom] {
        let fixture = Fixture::new(preset).await;
        let (_, body) = fixture.sent(second_step(["1", "2"], Some(detail))).await;
        let tool = &body["tools"][0];
        assert_eq!(tool["type"], "function", "{preset:?}");
        assert_eq!(tool["function"]["name"], "find");
        assert_eq!(tool["function"]["description"], "Runs find");
        assert_eq!(tool["function"]["parameters"], schema());
        assert_eq!(body["tools"].as_array().unwrap().len(), 2);
        assert_eq!(body.get("tool_choice"), None);

        let messages = body["messages"].as_array().unwrap();
        let assistant = &messages[1];
        assert_eq!(assistant["content"], "Let me look.");
        let calls = assistant["tool_calls"].as_array().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["id"], "1");
        assert_eq!(calls[0]["function"]["name"], "find");
        assert_eq!(calls[0]["function"]["arguments"], r#"{"q":"1"}"#);
        let details = match preset {
            PresetId::OpenRouter => Some(serde_json::from_str(&format!("[{detail}]")).unwrap()),
            _ => None,
        };
        assert_eq!(assistant.get("reasoning_details"), details.as_ref());

        for (message, id, content) in [
            (&messages[2], "1", "found\nThe images follow."),
            (&messages[3], "2", "Error: file not found"),
        ] {
            assert_eq!(message["role"], "tool", "{preset:?}");
            assert_eq!(message["tool_call_id"], id);
            assert_eq!(message["content"], content);
        }
        assert_eq!(messages[4]["role"], "user");
        assert_eq!(messages[4]["content"][1]["type"], "image_url");
        assert_eq!(messages.len(), 5);
    }
}

#[tokio::test]
async fn ollama_request() {
    let ollama = Fixture::new(PresetId::Ollama).await;
    let (_, body) = ollama.sent(second_step(["1", "2"], None)).await;
    assert_eq!(body["tools"][1]["function"]["name"], "list");
    assert_eq!(body["tools"][1]["function"]["parameters"], schema());
    let messages = body["messages"].as_array().unwrap();
    let calls = messages[1]["tool_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0]["function"]["arguments"],
        json!({"q": "1"}),
        "an object, not a text"
    );
    let results: Vec<_> = messages[2..]
        .iter()
        .map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap()))
        .collect();
    assert_eq!(
        results,
        [
            ("tool", "found\nThe images follow."),
            ("tool", "Error: file not found"),
            ("user", "Images returned by find:"),
        ]
    );
    assert_eq!(messages[4]["images"], json!(["YWJj"]));
}

#[tokio::test]
async fn no_tools_no_field() {
    for preset in [PresetId::Gemini, PresetId::Groq, PresetId::Ollama] {
        let fixture = Fixture::new(preset).await;
        let (_, body) = fixture.sent(question("m")).await;
        assert_eq!(body.get("tools"), None, "{preset:?}");
    }
}

#[tokio::test]
async fn a_name_providers_reject_is_not_sent() {
    let groq = Fixture::new(PresetId::Groq).await;
    let mut request = with_tools(question("m"));
    request.tools[1].name = "a b".into();
    let (events, kind) = failed(groq.ask(request).await);
    assert_eq!((events, kind), (vec![], ErrorKind::Unsupported));
    assert!(groq.requests().await.is_empty());
}

// Replies

pub(super) fn started(id: &str, name: &str) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::ToolCallStart {
        id: id.into(),
        name: name.into(),
    })
}

pub(super) fn called(
    id: &str,
    name: &str,
    input: Value,
    signatures: &[&str],
) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::ToolCall {
        id: id.into(),
        name: name.into(),
        input,
        invalid_input: None,
        signatures: signatures.iter().map(|s| (*s).into()).collect(),
    })
}

pub(super) fn invalid(id: &str, name: &str, raw: &str) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::ToolCall {
        id: id.into(),
        name: name.into(),
        input: json!({}),
        invalid_input: Some(raw.into()),
        signatures: vec![],
    })
}

async fn reply(
    preset: PresetId,
    response: ResponseTemplate,
) -> Vec<Result<ChatEvent, ProviderError>> {
    let fixture = Fixture::new(preset).await;
    fixture.respond(vec![response]).await;
    fixture.ask(with_tools(question(MODEL))).await
}

#[tokio::test]
async fn gemini_replies() {
    let one = reply(PresetId::Gemini, sse(fixture!("gemini/tool_call.sse"))).await;
    assert_eq!(
        one,
        [
            thinking("**Searching**"),
            started("call#find#0", "find"),
            called("call#find#0", "find", json!({"q": "rust"}), &["c2lnLTE="]),
            usage(4, 9, Some(7)),
            done(StopReason::ToolUse),
        ]
    );
    let parallel = sse(fixture!("gemini/tool_calls_parallel.sse"));
    let parallel = reply(PresetId::Gemini, parallel).await;
    assert_eq!(
        parallel,
        [
            started("call#find#0", "find"),
            started("call#find#1", "find"),
            started("fc-3", "list"),
            called("call#find#0", "find", json!({"q": "a"}), &["c2lnLTE="]),
            called("call#find#1", "find", json!({}), &[]),
            called("fc-3", "list", json!({}), &[]),
            usage(4, 2, None),
            done(StopReason::ToolUse),
        ]
    );
}

#[tokio::test]
async fn openai_compatible_replies() {
    for preset in [PresetId::Groq, PresetId::Custom] {
        let parallel = reply(preset, sse(fixture!("groq/tool_calls.sse"))).await;
        // Only Groq's own field has the usage.
        let parallel: Vec<_> = parallel
            .into_iter()
            .filter(|event| !matches!(event, Ok(ChatEvent::Usage(_))))
            .collect();
        assert_eq!(
            parallel,
            [
                text("Let me look."),
                started("call_a", "find"),
                started("call_b", "list"),
                called("call_a", "find", json!({"q": "rust"}), &[]),
                called("call_b", "list", json!({}), &[]),
                done(StopReason::ToolUse),
            ],
            "{preset:?}"
        );
    }
    for (fixture, raw, stop_reason) in [
        (
            fixture!("groq/tool_call_invalid.sse"),
            "{q: rust}",
            StopReason::ToolUse,
        ),
        (
            fixture!("groq/tool_call_cut.sse"),
            "{\"q\":\"ru",
            StopReason::MaxTokens,
        ),
    ] {
        let events = reply(PresetId::Groq, sse(fixture)).await;
        let expected = [
            started("call_a", "find"),
            invalid("call_a", "find", raw),
            done(stop_reason),
        ];
        assert_eq!(events, expected);
    }
}

/// What came back is sent again as it was.
#[tokio::test]
async fn openrouter_reasoning_details() {
    let openrouter = Fixture::new(PresetId::OpenRouter).await;
    let response = sse(fixture!("openrouter/tool_call.sse"));
    openrouter.respond(vec![response]).await;
    let mut events = openrouter.ask(with_tools(question(MODEL))).await;
    assert_eq!(events[0], thinking("Look"));
    assert_eq!(events[1], started("tool_0_find", "find"));
    let Ok(ChatEvent::ToolCall { signatures, .. }) = events.remove(2) else {
        panic!("{events:?}");
    };
    assert_eq!(signatures.len(), 2);
    let part = Part::ToolUse {
        id: "tool_0_find".into(),
        name: "find".into(),
        input: json!({"q": "rust"}),
        signatures,
    };
    let output = vec![Part::Text("found".into())];
    let answer = result("tool_0_find", "find", output, false);
    let mut request = with_tools(question(MODEL));
    for (role, part) in [(Role::Assistant, part), (Role::Tool, answer)] {
        let parts = vec![part];
        request.messages.push(ChatMessage { role, parts });
    }
    openrouter.ask(request).await;
    let body = openrouter.requests().await.pop().unwrap();
    let body: Value = body.body_json().unwrap();
    assert_eq!(
        body["messages"][1]["reasoning_details"],
        json!([
            {
                "type": "reasoning.text",
                "text": "Look",
                "format": "google-gemini-v1",
                "index": 0,
            },
            {
                "type": "reasoning.encrypted",
                "data": "c2lnLTE=",
                "format": "google-gemini-v1",
                "id": "tool_0_find",
                "index": 1,
            },
        ])
    );
}

#[tokio::test]
async fn ollama_replies() {
    let response = ndjson(fixture!("ollama/tool_calls.ndjson"));
    let events = reply(PresetId::Ollama, response).await;
    let calls: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Ok(ChatEvent::ToolCall { id, input, .. }) => Some((id.clone(), input["q"].clone())),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 2, "{events:?}");
    assert_ne!(calls[0].0, calls[1].0);
    assert_eq!(calls[0].1, "a");
    assert_eq!(calls[1].1, "b");
    assert_eq!(events[0], thinking("Look"));
    assert_eq!(events.last(), Some(&done(StopReason::ToolUse)));
}

#[tokio::test]
async fn dropping_the_stream_in_a_call_closes_the_connection() {
    let (endpoint, listener) = slow_endpoint().await;
    let (protocol, _) = connect(&endpoint);
    let mut reply = protocol.stream(with_tools(question("m")));
    let chunk = "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\
                 \"id\":\"1\",\"function\":{\"name\":\"find\",\"arguments\":\"{\"}}]}}]}\n\n";
    let server = slow_server_with(listener, chunk);
    let (event, mut connection) = tokio::join!(reply.next(), server);
    assert_eq!(event, Some(started("1", "find")));
    drop(reply);
    let mut rest = Vec::new();
    let closed = connection.read_to_end(&mut rest);
    let closed = tokio::time::timeout(Duration::from_secs(5), closed).await;
    assert!(closed.is_ok(), "still open");
}

#[tokio::test]
async fn support_is_read_from_the_lists() {
    let openrouter = Fixture::new(PresetId::OpenRouter).await;
    let list = r#"{"data": [
        {"id": "a/tools", "supported_parameters": ["tools"]},
        {"id": "a/none", "supported_parameters": ["temperature"]}]}"#;
    openrouter.list("/api/v1/models", list).await;
    let ollama = Fixture::new(PresetId::Ollama).await;
    let tags = r#"{"models": [{"name": "tools:1b"}, {"name": "none:1b"}]}"#;
    ollama.list("/api/tags", tags).await;
    for (model, capabilities) in [
        ("tools:1b", json!(["completion", "tools"])),
        ("none:1b", json!(["completion"])),
    ] {
        let details = json!({"capabilities": capabilities}).to_string();
        Mock::given(path("/api/show"))
            .and(wiremock::matchers::body_json(json!({"model": model})))
            .respond_with(json_body(200, &details))
            .mount(&ollama.server)
            .await;
    }
    for (fixture, with, without) in [
        (&openrouter, "a/tools", "a/none"),
        (&ollama, "tools:1b", "none:1b"),
    ] {
        fixture.protocol.models().await.unwrap();
        assert!(fixture.protocol.capabilities(with).tools);
        assert!(!fixture.protocol.capabilities(without).tools);
    }
}
