//! Contract tests against the real providers, with keys from `.env`:
//! `cargo test -p parley-providers --test live -- --ignored --nocapture`.
//! Without a key a test is skipped.

use futures::StreamExt;
use parley_core::Redacted;
use parley_core::chat::apply;
use parley_core::domain::{self, Message, MessageId, MessagePart, MessageStatus, SessionId};
use parley_core::endpoint::{Endpoint, PresetId};
use parley_core::llm::{
    Block, ChatEvent, ChatMessage, ChatProtocol, ChatRequest, ModelInfo, Params, Part,
    ReasoningEffort, Role, ThinkingBlock,
};
use parley_core::require_env;
use parley_core::tools::ToolSpec;
use parley_providers::{Shared, default_model, preset, protocol_for};
use serde_json::json;
use std::sync::Arc;

struct Reply {
    text: String,
    thinking: String,
    signature: Option<String>,
    blocks: Vec<ThinkingBlock>,
}

fn protocol(preset: PresetId, key: Option<String>) -> Arc<dyn ChatProtocol> {
    let endpoint = preset::info(preset).endpoint();
    protocol_for(&endpoint, key.map(Redacted::new), None, &Shared::default())
}

fn question(model: &str, reasoning: Option<ReasoningEffort>) -> ChatRequest {
    ChatRequest {
        model: model.to_owned(),
        system: Some("Answer with one word.".to_owned()),
        messages: vec![ChatMessage::text(
            Role::User,
            "What is the capital of France?",
        )],
        params: Params {
            max_tokens: Some(2000),
            reasoning,
            ..Params::default()
        },
        ..ChatRequest::default()
    }
}

/// Lets the model call a tool and answer with its result.
async fn check_tools(protocol: &dyn ChatProtocol, model: &str, reasoning: Option<ReasoningEffort>) {
    if !protocol.capabilities(model).tools {
        eprintln!("skipped: {model} has no tools");
        return;
    }
    let echo = ToolSpec {
        name: "secret_word".into(),
        description: "Returns the secret word. Call it once.".into(),
        input_schema: json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {"language": {"anyOf": [{"type": "string"}, {"type": "null"}]}},
            "additionalProperties": false,
        }),
    };
    let ask = "Use the tool to get the secret word, then say it.";
    let mut request = ChatRequest {
        messages: vec![ChatMessage::text(Role::User, ask)],
        tools: vec![echo],
        ..question(model, reasoning)
    };
    request.system = None;
    for step in 0..3 {
        // Put together as in the app, so that its parts have their order.
        let mut reply = Message {
            id: MessageId::generate(),
            session_id: SessionId::generate(),
            role: Role::Assistant,
            parts: vec![],
            attachments: vec![],
            created_at: 0,
            status: MessageStatus::Streaming,
            usage: domain::Usage::default(),
            model: Some(model.to_owned()),
        };
        let mut stream = protocol.stream(request.clone());
        while let Some(event) = stream.next().await {
            apply(&mut reply, event.expect("reply failed"));
        }
        let results: Vec<_> = reply
            .tool_calls()
            .map(|call| Part::ToolResult {
                tool_use_id: call.id.to_owned(),
                name: call.name.to_owned(),
                content: vec![Part::Text("marzipan".into())],
                is_error: false,
            })
            .collect();
        if results.is_empty() {
            let text = reply.text();
            assert!(step > 0, "no call: {text}");
            assert!(text.to_lowercase().contains("marzipan"), "{text}");
            return;
        }
        let parts = sent_parts(reply);
        for (role, parts) in [(Role::Assistant, parts), (Role::Tool, results)] {
            request.messages.push(ChatMessage { role, parts });
        }
    }
    panic!("no answer");
}

/// Logs what is signed.
fn sent_parts(reply: Message) -> Vec<Part> {
    let model = reply.model;
    let parts = reply.parts.into_iter().filter_map(|part| match part {
        MessagePart::Text { text } => Some(Part::Text(text)),
        MessagePart::Thinking {
            text,
            signature,
            redacted,
        } => {
            eprintln!("{model:?}: signed thinking: {}", signature.is_some());
            Some(Part::Thinking {
                text,
                signature,
                redacted,
                model: model.clone(),
            })
        }
        MessagePart::ToolUse {
            id,
            name,
            input,
            signatures,
            ..
        } => {
            eprintln!("{model:?}: call with {} signatures", signatures.len());
            Some(Part::ToolUse {
                id,
                name,
                input,
                signatures,
            })
        }
        MessagePart::ToolResult { .. } => None,
    });
    parts.collect()
}

/// Collects a reply and checks the order of its last events.
async fn ask(protocol: &dyn ChatProtocol, request: ChatRequest) -> Reply {
    let mut reply = Reply {
        text: String::new(),
        thinking: String::new(),
        signature: None,
        blocks: Vec::new(),
    };
    let mut done = false;
    let mut usage = false;
    let mut stream = protocol.stream(request);
    while let Some(event) = stream.next().await {
        assert!(!done, "event after the end");
        match event.expect("reply failed") {
            ChatEvent::TextDelta(text) => reply.text.push_str(&text),
            ChatEvent::ThinkingDelta(text) => reply.thinking.push_str(&text),
            ChatEvent::ThinkingSignature(signature) => reply.signature = Some(signature),
            ChatEvent::Blocks(blocks) => {
                let thinking = blocks.into_iter().filter_map(|block| match block {
                    Block::Thinking(block) => Some(block),
                    _ => None,
                });
                reply.blocks = thinking.collect();
            }
            ChatEvent::Usage(u) => usage = u.output_tokens.is_some(),
            ChatEvent::Done { .. } => done = true,
            _ => {}
        }
    }
    assert!(done && usage, "done: {done}, usage: {usage}");
    assert!(reply.text.contains("Paris"), "{}", reply.text);
    reply
}

/// Lists the models and asks with the default, lowest and highest effort.
async fn check(protocol: &dyn ChatProtocol, model: &str) {
    let mut efforts = protocol.capabilities(model).reasoning.into_iter();
    let ends = [None, efforts.next(), efforts.next_back()];
    for (i, effort) in ends.into_iter().enumerate() {
        if i > 0 && effort.is_none() {
            continue;
        }
        let reply = ask(protocol, question(model, effort)).await;
        eprintln!(
            "{model} {effort:?}: {} thinking characters",
            reply.thinking.len()
        );
    }
}

#[tokio::test]
#[ignore = "needs GEMINI_API_KEY"]
async fn gemini() {
    let [key] = require_env!("GEMINI_API_KEY");
    let protocol = protocol(PresetId::Gemini, Some(key));
    protocol.verify().await.unwrap();
    let models = protocol.models().await.unwrap();
    let model = default_model(PresetId::Gemini, &models).unwrap();
    check(&*protocol, model).await;

    let request = question(model, Some(ReasoningEffort::High));
    let reply = ask(&*protocol, request.clone()).await;
    eprintln!("signature: {}", reply.signature.is_some());
    let thinking = Part::Thinking {
        text: reply.thinking,
        signature: reply.signature,
        redacted: false,
        model: Some(model.to_owned()),
    };
    ask_again(&*protocol, request, vec![thinking], reply.text).await;
    check_tools(&*protocol, model, None).await;
}

/// A second turn after a reply with this thinking and text.
async fn ask_again(
    protocol: &dyn ChatProtocol,
    mut request: ChatRequest,
    mut parts: Vec<Part>,
    text: String,
) {
    parts.push(Part::Text(text));
    let role = Role::Assistant;
    request.messages.push(ChatMessage { role, parts });
    let repeat = ChatMessage::text(Role::User, "Repeat your answer.");
    request.messages.push(repeat);
    ask(protocol, request).await;
}

/// Uses the cheapest models.
#[tokio::test]
#[ignore = "needs ANTHROPIC_API_KEY"]
async fn anthropic() {
    let [key] = require_env!("ANTHROPIC_API_KEY");
    let protocol = protocol(PresetId::Anthropic, Some(key));
    protocol.verify().await.unwrap();
    let models = protocol.models().await.unwrap();
    for model in &models {
        eprintln!("{}: {:?}", model.id, model.capabilities);
    }
    // The first thinks by default and can be turned off, the second needs a
    // budget. Each is asked with every kind of setting.
    for model in ["claude-haiku-5-5", "claude-haiku-4-5"] {
        let Some(listed) = models.iter().find(|m| m.id.starts_with(model)) else {
            eprintln!("skipped: {model} is not listed");
            continue;
        };
        check(&*protocol, &listed.id).await;
        check_thinking_goes_back(&*protocol, &listed.id).await;
        check_tools(&*protocol, &listed.id, Some(ReasoningEffort::High)).await;
    }
}

/// A second turn with the thinking blocks of the first.
async fn check_thinking_goes_back(protocol: &dyn ChatProtocol, model: &str) {
    let puzzle = "Alice is older than Bob, Bob is older than Carol. Dan is older than Alice. \
                  The second oldest lives in Paris. Who is that? Name the city and the person.";
    let request = ChatRequest {
        system: None,
        messages: vec![ChatMessage::text(Role::User, puzzle)],
        params: Params {
            max_tokens: Some(8000),
            reasoning: Some(ReasoningEffort::High),
            ..Params::default()
        },
        ..question(model, None)
    };
    let reply = ask(protocol, request.clone()).await;
    eprintln!(
        "{model}: {} blocks, {} characters shown",
        reply.blocks.len(),
        reply.thinking.len()
    );
    assert!(!reply.blocks.is_empty(), "no signed thinking");
    let thinking = reply.blocks.into_iter().map(|block| Part::Thinking {
        text: block.text,
        signature: Some(block.signature),
        redacted: block.redacted,
        model: Some(model.to_owned()),
    });
    ask_again(protocol, request, thinking.collect(), reply.text).await;
}

#[tokio::test]
#[ignore = "needs GROQ_API_KEY"]
async fn groq() {
    let [key] = require_env!("GROQ_API_KEY");
    let protocol = protocol(PresetId::Groq, Some(key));
    protocol.verify().await.unwrap();
    for model in protocol.models().await.unwrap() {
        eprintln!("{}: {:?}", model.id, model.capabilities);
    }
    check(&*protocol, "openai/gpt-oss-20b").await;
    check_tools(&*protocol, "openai/gpt-oss-20b", None).await;
}

#[tokio::test]
#[ignore = "needs OPENROUTER_API_KEY"]
async fn openrouter() {
    let [key] = require_env!("OPENROUTER_API_KEY");
    let protocol = protocol(PresetId::OpenRouter, Some(key));
    protocol.verify().await.unwrap();
    let models = protocol.models().await.unwrap();
    assert!(models.iter().any(|m| m.id.ends_with(":free") && m.free));
    // Routes to a free model that is available.
    check(&*protocol, "openrouter/free").await;
    let has_tools = |m: &&ModelInfo| m.free && m.capabilities.as_ref().is_some_and(|c| c.tools);
    match models.iter().find(has_tools) {
        Some(model) => check_tools(&*protocol, &model.id, None).await,
        None => eprintln!("skipped: no free model with tools"),
    }
}

#[tokio::test]
#[ignore = "needs OLLAMA_BASE_URL"]
async fn ollama() {
    let [base_url] = require_env!("OLLAMA_BASE_URL");
    let endpoint = Endpoint {
        base_url,
        ..preset::info(PresetId::Ollama).endpoint()
    };
    let protocol = protocol_for(&endpoint, None, None, &Shared::default());
    protocol.verify().await.unwrap();
    let models = protocol.models().await.unwrap();
    let Some(model) = default_model(PresetId::Ollama, &models) else {
        eprintln!("skipped: no model installed");
        return;
    };
    check(&*protocol, model).await;
    check_tools(&*protocol, model, None).await;
}
