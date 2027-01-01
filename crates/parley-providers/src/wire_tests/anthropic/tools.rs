//! Anthropic: tool calls and results.

use super::super::tools::{call, result, schema, second_step, with_tools};
use super::*;

fn start(id: &str, name: &str) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::ToolCallStart {
        id: id.into(),
        name: name.into(),
    })
}

fn called(
    id: &str,
    name: &str,
    input: Value,
    invalid: Option<&str>,
) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::ToolCall {
        id: id.into(),
        name: name.into(),
        input,
        invalid_input: invalid.map(str::to_owned),
        signatures: vec![],
    })
}

fn blocks(blocks: Vec<Block>) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::Blocks(blocks))
}

async fn reply(response: &str) -> Vec<Result<ChatEvent, ProviderError>> {
    let anthropic = anthropic().await;
    anthropic.respond(vec![sse(response)]).await;
    anthropic.ask(with_tools(question(MODEL))).await
}

#[tokio::test]
async fn replies_with_calls() {
    let find = || start("toolu_01", "find");
    let list = || start("toolu_02", "list");
    let found = || called("toolu_01", "find", json!({"q": "rust"}), None);
    let listed = || called("toolu_02", "list", json!({"q": "b"}), None);
    let signed = |text, signature| Block::Thinking(block(text, signature));
    for (response, events, reasoning, stop_reason) in [
        (
            fixture!("anthropic/tools/one_call.sse"),
            vec![text("Let me look."), find(), found()],
            None,
            StopReason::ToolUse,
        ),
        (
            fixture!("anthropic/tools/two_calls.sse"),
            vec![find(), list(), found(), listed()],
            None,
            StopReason::ToolUse,
        ),
        (
            fixture!("anthropic/tools/thinking.sse"),
            vec![
                thinking("One."),
                find(),
                found(),
                blocks(vec![signed("One.", "c2lnMQ=="), Block::ToolUse]),
            ],
            Some(20),
            StopReason::ToolUse,
        ),
        (
            fixture!("anthropic/tools/interleaved.sse"),
            vec![
                thinking("One."),
                text("Let me "),
                text("look."),
                thinking("First."),
                find(),
                text("\n\n"),
                list(),
                found(),
                listed(),
                blocks(vec![
                    signed("One.", "c2lnMQ=="),
                    Block::Text(12),
                    signed("First.", "c2lnMg=="),
                    Block::ToolUse,
                    signed("", "c2lnMw=="),
                    Block::Text(2),
                    Block::ToolUse,
                ]),
            ],
            Some(20),
            StopReason::ToolUse,
        ),
        (
            fixture!("anthropic/tools/empty_input.sse"),
            vec![find(), called("toolu_01", "find", json!({}), None)],
            None,
            StopReason::ToolUse,
        ),
        (
            fixture!("anthropic/tools/invalid_json.sse"),
            vec![
                find(),
                called("toolu_01", "find", json!({}), Some("{\"q\": rust}")),
            ],
            None,
            StopReason::ToolUse,
        ),
        (
            fixture!("anthropic/tools/cut.sse"),
            vec![
                find(),
                list(),
                found(),
                called("toolu_02", "list", json!({}), Some("{\"q\": \"b")),
            ],
            None,
            StopReason::MaxTokens,
        ),
    ] {
        let end = vec![usage(25, 40, reasoning), done(stop_reason)];
        assert_eq!(reply(response).await, [events, end].concat());
    }
}

#[tokio::test]
async fn request_with_results() {
    // The first id is another provider's.
    let mut request = second_step(["f.a:0", "toolu_2"], None);
    request.model = MODEL.into();
    let body = body(request).await;
    assert_eq!(
        body["tools"][0],
        json!({"name": "find", "description": "Runs find", "input_schema": schema()})
    );
    assert_eq!(body["tools"].as_array().unwrap().len(), 2);
    assert_eq!(body.get("tool_choice"), None);
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages[1]["content"],
        json!([
            {"type": "text", "text": "Let me look."},
            {"type": "tool_use", "id": "parley_1", "name": "find", "input": {"q": "f.a:0"}},
            {"type": "tool_use", "id": "toolu_2", "name": "list", "input": {"q": "toolu_2"}},
        ])
    );
    // All results in one message, before anything else.
    assert_eq!(
        messages[2..],
        [
            json!({"role": "user", "content": [
                {
                    "type": "tool_result",
                    "tool_use_id": "parley_1",
                    "content": "found\nThe images follow.",
                },
                {
                    "type": "tool_result",
                    "tool_use_id": "toolu_2",
                    "content": "Error: file not found",
                },
            ]}),
            json!({"role": "user", "content": [
                {"type": "text", "text": "Images returned by find:"},
                {
                    "type": "image",
                    "source": {"type": "base64", "media_type": "image/png", "data": "YWJj"},
                },
            ]}),
        ]
    );
}

fn signed(signature: &str) -> Part {
    Part::Thinking {
        text: String::new(),
        signature: Some(signature.into()),
        redacted: false,
        model: Some(MODEL.into()),
    }
}

/// A complete turn and the first step of another, both with thinking.
fn running_turn() -> ChatRequest {
    let earlier = second_turn(MODEL, vec![block("One.", "s1")]);
    let mut messages = earlier.messages;
    messages.extend([
        ChatMessage {
            role: Role::Assistant,
            parts: vec![
                signed("s2"),
                call("toolu_1", "find", None),
                signed("s3"),
                call("toolu_2", "list", None),
            ],
        },
        ChatMessage {
            role: Role::Tool,
            parts: ["toolu_1", "toolu_2"]
                .map(|id| result(id, "find", vec![Part::Text("r".into())], false))
                .to_vec(),
        },
    ]);
    with_tools(ChatRequest {
        messages,
        ..question(MODEL)
    })
}

/// The types of all blocks, a message per entry.
fn types(body: &Value) -> Vec<String> {
    let messages = body["messages"].as_array().unwrap().iter();
    let types = messages.map(|message| match message["content"].as_array() {
        Some(blocks) => {
            let types = blocks.iter().map(|block| block["type"].as_str().unwrap());
            types.collect::<Vec<_>>().join(" ")
        }
        None => "text".into(),
    });
    types.collect()
}

/// Anthropic combines the two messages of the assistant.
#[tokio::test]
async fn thinking_keeps_its_place_between_calls() {
    let body = body(running_turn()).await;
    assert_eq!(
        types(&body),
        [
            "text",
            "thinking text",
            "text",
            "thinking tool_use",
            "thinking tool_use",
            "tool_result tool_result",
        ]
    );
    let step = &body["messages"][4];
    assert_eq!(step["role"], "assistant");
    assert_eq!(step["content"][0]["signature"], "s3");
    assert_eq!(step["content"][1]["id"], "toolu_2");
}

#[tokio::test]
async fn rejected_thinking_of_the_running_turn_goes_last() {
    let rejected = || json_body(400, fixture!("anthropic/400_binding.json"));
    let anthropic = anthropic().await;
    anthropic
        .respond(vec![
            rejected(),
            rejected(),
            sse(fixture!("anthropic/text.sse")),
        ])
        .await;
    let events = anthropic.ask(running_turn()).await;
    assert_eq!(events[0], text("Hel"));
    let requests = anthropic.requests().await;
    let sent: Vec<_> = requests
        .iter()
        .map(|request| types(&request.body_json().unwrap())[1..5].join(", "))
        .collect();
    assert_eq!(
        sent,
        [
            "thinking text, text, thinking tool_use, thinking tool_use",
            "text, text, thinking tool_use, thinking tool_use",
            "text, text, tool_use, tool_use",
        ]
    );
}
