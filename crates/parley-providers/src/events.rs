//! genai stream events → [`ChatEvent`]s.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use genai::chat::{ChatStreamEvent, StopReason as GenaiStop, StreamEnd, Usage as GenaiUsage};
use parley_core::endpoint::{PresetId, Protocol};
use parley_core::llm::{
    BlockedPart, ChatEvent, ErrorKind, NetworkError, ProviderError, StopReason, Usage,
};
use serde_json::Value;

use crate::anthropic::layout::Layout;
use crate::anthropic::thinking;
use crate::errors::{Failure, blocked, classify_response};
use crate::preset::info;
use crate::tools::Calls;

/// Gemini's calls failed, and it sent nothing else.
const BROKEN_CALL: [&str; 5] = [
    "MALFORMED_FUNCTION_CALL",
    "MALFORMED_RESPONSE",
    "MISSING_THOUGHT_SIGNATURE",
    "TOO_MANY_TOOL_CALLS",
    "UNEXPECTED_TOOL_CALL",
];

/// What one genai event means.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Nothing,
    Event(ChatEvent),
    /// The model began to write, though there was nothing to show.
    Started,
    /// The last events of a complete reply.
    End(Vec<ChatEvent>),
    Failed(Failure),
}

/// Keeps the last raw frame with information genai drops: an error within an
/// Ollama reply, or why Gemini blocked a prompt.
#[derive(Clone, Default)]
pub(crate) struct NoteFrame(Arc<Mutex<Option<String>>>);

impl NoteFrame {
    pub(crate) fn offer(&self, frame: &str) {
        // Parsed only if it may have a reason.
        if !frame.contains("\"error\"") && !frame.contains("\"blockReason\"") {
            return;
        }
        let Ok(value) = serde_json::from_str::<Value>(frame) else {
            return;
        };
        let has_error = value.get("error").is_some_and(|e| !e.is_null());
        if has_error || value.pointer("/promptFeedback/blockReason").is_some() {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(frame.to_owned());
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        let frame = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        frame.is_none()
    }

    /// Replaces a failure that has no reason by the one in the noted frame.
    pub(crate) fn explain(&self, failure: Failure, preset: PresetId, now: SystemTime) -> Failure {
        let has_no_reason = matches!(
            failure.error.kind,
            ErrorKind::Protocol | ErrorKind::Network(NetworkError::Closed)
        );
        let frame = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(frame) = frame.filter(|_| has_no_reason) else {
            return failure;
        };
        let Ok(value) = serde_json::from_str::<Value>(&frame) else {
            return failure;
        };
        let reason = value.pointer("/promptFeedback/blockReason");
        if let Some(reason) = reason.and_then(Value::as_str) {
            blocked(BlockedPart::Prompt, reason)
        } else if value.get("error").is_some_and(|e| !e.is_null()) {
            classify_response(preset, None, None, &frame, now)
        } else {
            failure
        }
    }
}

pub(crate) struct EventMapper {
    preset: PresetId,
    signatures: Vec<String>,
    /// `None` if the request offers no tools.
    calls: Option<Calls>,
    /// The last text was thinking.
    thinks: bool,
    layout: Layout,
    /// Anthropic signs each block at its end; the next one is a new paragraph.
    block_ended: bool,
}

impl EventMapper {
    pub(crate) fn new(preset: PresetId, has_tools: bool) -> Self {
        Self {
            preset,
            signatures: Vec::new(),
            calls: has_tools.then(|| Calls::new(preset)),
            thinks: false,
            layout: Layout::default(),
            block_ended: false,
        }
    }

    /// For Anthropic.
    pub(crate) fn with_layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    pub(crate) fn map(&mut self, event: ChatStreamEvent) -> Step {
        match event {
            ChatStreamEvent::Chunk(chunk) if !chunk.content.is_empty() => {
                (self.thinks, self.block_ended) = (false, false);
                Step::Event(ChatEvent::TextDelta(chunk.content))
            }
            ChatStreamEvent::ReasoningChunk(chunk) if !chunk.content.is_empty() => {
                self.thinks = true;
                let text = if std::mem::take(&mut self.block_ended) {
                    format!("\n\n{}", chunk.content)
                } else {
                    chunk.content
                };
                Step::Event(ChatEvent::ThinkingDelta(text))
            }
            ChatStreamEvent::ThoughtSignatureChunk(chunk) => {
                self.block_ended = self.is_anthropic() && self.thinks;
                self.signatures.push(chunk.content);
                Step::Nothing
            }
            ChatStreamEvent::ToolCallChunk(chunk) => {
                let calls = self.calls.as_mut();
                let started = calls.and_then(|calls| calls.chunk(chunk.tool_call));
                started.map_or(Step::Nothing, Step::Event)
            }
            ChatStreamEvent::End(end) => self.end(end),
            _ => Step::Nothing,
        }
    }

    fn end(&mut self, mut end: StreamEnd) -> Step {
        let stop_reason = match end.captured_stop_reason.take() {
            Some(GenaiStop::ContentFilter(raw)) if raw == "refusal" => StopReason::Refusal,
            Some(GenaiStop::ContentFilter(raw)) => {
                return Step::Failed(blocked(BlockedPart::Reply, &raw));
            }
            Some(GenaiStop::Completed(_)) => StopReason::EndTurn,
            Some(GenaiStop::MaxTokens(_)) => StopReason::MaxTokens,
            Some(GenaiStop::StopSequence(_)) => StopReason::StopSequence,
            Some(other) if BROKEN_CALL.contains(&other.raw()) => {
                let mut error = ProviderError::from(ErrorKind::Protocol);
                error.provider_message = Some(other.raw().to_owned());
                return Step::Failed(error.into());
            }
            Some(other) => StopReason::Other(other.raw().to_owned()),
            // genai also reports an end when the connection closes early. Only
            // Ollama's final line has usage without a reason.
            None if self.closed_early(end.captured_usage.as_ref()) => {
                return Step::Failed(Failure::network(NetworkError::Closed));
            }
            None => StopReason::EndTurn,
        };
        let usage = end.captured_usage.take().map(|u| usage(&u));
        let mut signatures = std::mem::take(&mut self.signatures).into_iter().rev();
        // Those of calls also come alone.
        let of_call = |signature: &String| {
            let calls = self.calls.as_ref();
            calls.is_some_and(|calls| calls.has_signature(signature))
        };
        let signature = signatures.find(|signature| !of_call(signature));
        // Anthropic's are in the blocks.
        let signature = signature.filter(|_| !self.is_anthropic());
        let blocks = if self.is_anthropic() {
            let content = end.captured_content.as_ref();
            let thinking = content.map_or_default(thinking::blocks);
            self.layout.blocks(thinking)
        } else {
            Vec::new()
        };
        let is_cut = stop_reason == StopReason::MaxTokens;
        let calls = self.calls.as_mut().map(|calls| calls.end(end, is_cut));
        let calls = calls.unwrap_or_default();
        // Some servers report the usual end.
        let stop_reason = match stop_reason {
            StopReason::MaxTokens => StopReason::MaxTokens,
            _ if !calls.is_empty() => StopReason::ToolUse,
            other => other,
        };
        let mut events = Vec::with_capacity(calls.len() + 3);
        events.extend(signature.map(ChatEvent::ThinkingSignature));
        events.extend(calls);
        events.extend((!blocks.is_empty()).then_some(ChatEvent::Blocks(blocks)));
        events.extend(usage.map(ChatEvent::Usage));
        events.push(ChatEvent::Done { stop_reason });
        Step::End(events)
    }

    fn is_anthropic(&self) -> bool {
        info(self.preset).protocol == Protocol::Anthropic
    }

    fn closed_early(&self, usage: Option<&GenaiUsage>) -> bool {
        match self.preset {
            PresetId::Gemini => true,
            PresetId::Ollama => usage.is_none(),
            // End only after `[DONE]` or `message_stop`.
            PresetId::OpenRouter | PresetId::Groq | PresetId::Custom | PresetId::Anthropic => false,
        }
    }
}

fn usage(usage: &GenaiUsage) -> Usage {
    let count = |n: Option<i32>| n.and_then(|n| u32::try_from(n).ok());
    Usage {
        input_tokens: count(usage.prompt_tokens),
        output_tokens: count(usage.completion_tokens),
        reasoning_tokens: count(
            usage
                .completion_tokens_details
                .as_ref()
                .and_then(|details| details.reasoning_tokens),
        ),
    }
}

#[cfg(test)]
mod tests {
    use genai::chat::{ContentPart, MessageContent, StreamChunk, ToolCall, ToolChunk};
    use serde_json::json;

    use super::*;

    fn chunk(text: &str) -> StreamChunk {
        StreamChunk {
            content: text.into(),
        }
    }

    fn end(reason: Option<&str>) -> ChatStreamEvent {
        ChatStreamEvent::End(StreamEnd {
            captured_stop_reason: reason.map(|r| r.to_owned().into()),
            ..StreamEnd::default()
        })
    }

    #[test]
    fn deltas_pass_and_empty_chunks_do_not() {
        let mut mapper = EventMapper::new(PresetId::Groq, false);
        for (event, expected) in [
            (ChatStreamEvent::Start, Step::Nothing),
            (ChatStreamEvent::Heartbeat, Step::Nothing),
            (ChatStreamEvent::Chunk(chunk("")), Step::Nothing),
            (ChatStreamEvent::ReasoningChunk(chunk("")), Step::Nothing),
            (
                ChatStreamEvent::Chunk(chunk("a")),
                Step::Event(ChatEvent::TextDelta("a".into())),
            ),
            (
                ChatStreamEvent::ReasoningChunk(chunk("b")),
                Step::Event(ChatEvent::ThinkingDelta("b".into())),
            ),
        ] {
            assert_eq!(mapper.map(event), expected);
        }
    }

    #[test]
    fn stop_reasons() {
        for (raw, expected) in [
            ("stop", StopReason::EndTurn),
            ("STOP", StopReason::EndTurn),
            ("length", StopReason::MaxTokens),
            ("MAX_TOKENS", StopReason::MaxTokens),
            ("stop_sequence", StopReason::StopSequence),
            ("refusal", StopReason::Refusal),
            ("load", StopReason::Other("load".into())),
            ("tool_calls", StopReason::Other("tool_calls".into())),
        ] {
            let step = EventMapper::new(PresetId::Groq, false).map(end(Some(raw)));
            let done = ChatEvent::Done {
                stop_reason: expected,
            };
            assert_eq!(step, Step::End(vec![done]), "{raw}");
        }
        for raw in ["content_filter", "SAFETY", "RECITATION"] {
            let Step::Failed(failure) =
                EventMapper::new(PresetId::Gemini, false).map(end(Some(raw)))
            else {
                panic!("{raw}");
            };
            let expected = ErrorKind::Blocked {
                part: BlockedPart::Reply,
                reason: Some(raw.into()),
            };
            assert_eq!(failure.error.kind, expected);
        }
    }

    fn call(id: &str, signature: Option<&str>) -> ToolCall {
        ToolCall {
            call_id: id.into(),
            fn_name: "find".into(),
            fn_arguments: json!({"q": 1}),
            thought_signatures: signature.map(|s| vec![s.to_owned()]),
        }
    }

    #[test]
    fn calls_come_before_usage_and_done() {
        for (raw, expected) in [
            ("tool_calls", StopReason::ToolUse),
            ("stop", StopReason::ToolUse),
            ("length", StopReason::MaxTokens),
        ] {
            let mut mapper = EventMapper::new(PresetId::Groq, true);
            let content = vec![ContentPart::ToolCall(call("1", None))];
            let step = mapper.map(ChatStreamEvent::End(StreamEnd {
                captured_stop_reason: Some(raw.to_owned().into()),
                captured_usage: Some(GenaiUsage::default()),
                captured_content: Some(MessageContent::from_parts(content)),
                ..StreamEnd::default()
            }));
            let Step::End(events) = step else {
                panic!("no end");
            };
            assert!(matches!(
                &events[..],
                [
                    ChatEvent::ToolCallStart { .. },
                    ChatEvent::ToolCall { .. },
                    ChatEvent::Usage(_),
                    ChatEvent::Done { stop_reason },
                ] if *stop_reason == expected
            ));
        }
    }

    #[test]
    fn signatures_of_calls_are_not_those_of_the_thinking() {
        let mut mapper = EventMapper::new(PresetId::Gemini, true);
        for signature in ["thinking", "call"] {
            mapper.map(ChatStreamEvent::ThoughtSignatureChunk(chunk(signature)));
        }
        let tool_call = call("1", Some("call"));
        let started = mapper.map(ChatStreamEvent::ToolCallChunk(ToolChunk { tool_call }));
        assert!(matches!(
            started,
            Step::Event(ChatEvent::ToolCallStart { .. })
        ));
        let Step::End(events) = mapper.map(end(Some("STOP"))) else {
            panic!("no end");
        };
        let signature = ChatEvent::ThinkingSignature("thinking".into());
        assert_eq!(events[0], signature);
        assert!(matches!(
            &events[1],
            ChatEvent::ToolCall { signatures, .. } if signatures[..] == ["call"]
        ));
    }

    #[test]
    fn calls_without_tools_are_ignored_and_broken_ones_fail() {
        let mut mapper = EventMapper::new(PresetId::Gemini, false);
        let tool_call = call("1", None);
        let chunk = ChatStreamEvent::ToolCallChunk(ToolChunk { tool_call });
        assert_eq!(mapper.map(chunk), Step::Nothing);
        for raw in BROKEN_CALL {
            let step = EventMapper::new(PresetId::Gemini, true).map(end(Some(raw)));
            let Step::Failed(failure) = step else {
                panic!("{raw}");
            };
            assert_eq!(failure.error.provider_message.as_deref(), Some(raw));
        }
    }

    #[test]
    fn end_without_a_reason() {
        let done = || {
            Step::End(vec![ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            }])
        };
        let closed = || Step::Failed(Failure::network(NetworkError::Closed));
        assert_eq!(
            EventMapper::new(PresetId::Custom, false).map(end(None)),
            done()
        );
        assert_eq!(
            EventMapper::new(PresetId::Gemini, false).map(end(None)),
            closed()
        );
        assert_eq!(
            EventMapper::new(PresetId::Ollama, false).map(end(None)),
            closed()
        );

        let step = EventMapper::new(PresetId::Ollama, false).map(ChatStreamEvent::End(StreamEnd {
            captured_usage: Some(GenaiUsage::default()),
            ..StreamEnd::default()
        }));
        assert!(matches!(step, Step::End(_)));
    }

    #[test]
    fn last_signature_comes_once_before_usage_and_done() {
        let mut mapper = EventMapper::new(PresetId::Gemini, false);
        for signature in ["one", "two"] {
            let event = ChatStreamEvent::ThoughtSignatureChunk(chunk(signature));
            assert_eq!(mapper.map(event), Step::Nothing);
        }
        let Step::End(events) = mapper.map(ChatStreamEvent::End(StreamEnd {
            captured_stop_reason: Some("STOP".to_owned().into()),
            captured_usage: Some(GenaiUsage {
                prompt_tokens: Some(3),
                completion_tokens: Some(-1),
                ..GenaiUsage::default()
            }),
            ..StreamEnd::default()
        })) else {
            panic!("no end");
        };
        assert_eq!(events[0], ChatEvent::ThinkingSignature("two".into()));
        let usage = Usage {
            input_tokens: Some(3),
            ..Usage::default()
        };
        assert_eq!(events[1], ChatEvent::Usage(usage));
        assert_eq!(events.len(), 3);
    }

    #[test]
    fn frames_genai_drops_explain_a_failure() {
        let explain = |frame: &str, failure: Failure| {
            let note = NoteFrame::default();
            note.offer(frame);
            note.explain(failure, PresetId::Ollama, SystemTime::UNIX_EPOCH)
                .error
                .kind
        };
        let closed = || Failure::network(NetworkError::Closed);
        let escaped = r#"{"message":{"content":"an \"error\" text"}}"#;
        assert_eq!(explain(escaped, closed()), closed().error.kind);
        let null = r#"{"error":null}"#;
        assert_eq!(explain(null, closed()), closed().error.kind);
        assert_eq!(explain(r#"{"error":"x"}"#, closed()), ErrorKind::Server);

        let blocked = r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#;
        let expected = ErrorKind::Blocked {
            part: BlockedPart::Prompt,
            reason: Some("SAFETY".into()),
        };
        assert_eq!(explain(blocked, ErrorKind::Protocol.into()), expected);
        assert_eq!(explain(blocked, ErrorKind::Auth.into()), ErrorKind::Auth);
    }
}
