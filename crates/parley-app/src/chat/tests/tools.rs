//! Turns with tool calls.

use parley_core::domain::{ResultContent, ToolOutcome};
use parley_core::llm::Part;
use parley_core::mcp::{McpServer, OAuthClient, Transport};
use parley_core::tools::{Answer, Approval, ToolContent, ToolDef, ToolError, ToolOutput};
use parley_typst::math::MathError;
use serde_json::{Value, json};

use super::pane::{copied, drag_and_copy, with_messages};
use super::*;
use crate::chat::math::FormulaKey;
use crate::chat::tools::{TOO_EARLY, prepare_tools};
use crate::models::Pick;
use crate::ui::confirm::Choice;

const TOOLS_OFF: &str = "a-1 does not support tools; tools are off for this chat.";

impl Fixture {
    /// An empty chat with these tools.
    async fn with_tools(names: &[&str]) -> Self {
        let f = Self::chat().await;
        f.tools.offer(names);
        f
    }

    /// The model calls these tools, with the ids "1", "2"…
    pub fn answer_calls(&self, calls: &[(&str, Value)]) {
        for (id, (name, input)) in (1..).zip(calls) {
            self.answer_call(&id.to_string(), name, input.clone(), None);
        }
        self.answer(Ok(ChatEvent::Done {
            stop_reason: StopReason::ToolUse,
        }));
    }

    fn answer_call(&self, id: &str, name: &str, input: Value, invalid_input: Option<&str>) {
        self.answer(Ok(ChatEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        }));
        self.answer(Ok(ChatEvent::ToolCall {
            id: id.into(),
            name: name.into(),
            input,
            invalid_input: invalid_input.map(str::to_owned),
            signatures: vec![],
        }));
    }

    /// Of all cards, one after the other.
    fn states(&self) -> Vec<String> {
        let (chat, open) = (self.app.chat(), self.open());
        let tools = chat.tools(open.id);
        let cards = (0..open.messages.len()).flat_map(|index| chat.cards(open, index, &tools));
        cards
            .map(|card| match card.state {
                CardState::Ended(outcome, _) => format!("{outcome:?}"),
                CardState::Running(_) => "Running".into(),
                state => format!("{state:?}"),
            })
            .collect()
    }

    async fn until_states(&mut self, expected: &[&str]) {
        self.until(|f| f.states() == expected).await;
    }

    /// Of the results, as the last message has them.
    fn results(&self) -> Vec<(String, ToolOutcome)> {
        let parts = self.last().message.parts.iter();
        parts
            .map(|part| match part {
                MessagePart::ToolResult {
                    content, outcome, ..
                } => match &content[..] {
                    [ResultContent::Text { text }] => (text.clone(), *outcome),
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// Presses a button of the waiting card, which is there for a while.
    pub fn answer_card(&mut self, button: &str) {
        self.clock.advance(TOO_EARLY);
        self.press_button(button);
    }

    pub fn is_busy(&self) -> bool {
        self.app.chat().is_replying(self.open().id)
    }

    /// The last request's results, as the model gets them.
    fn sent_results(&self) -> Vec<(String, bool)> {
        let count = self.provider.sent.lock().unwrap().len();
        let last = self.request(count - 1).messages.pop().unwrap();
        assert_eq!(last.role, Role::Tool);
        last.parts
            .into_iter()
            .map(|part| match part {
                Part::ToolResult {
                    content, is_error, ..
                } => match &content[..] {
                    [Part::Text(text)] => (text.clone(), is_error),
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            })
            .collect()
    }
}

/// "find" is called and waits for the user.
async fn asking() -> Fixture {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.ask("Hello").await;
    f.answer_calls(&[("find", json!({"q": "rust"}))]);
    f.until_states(&["Asking"]).await;
    f
}

#[tokio::test]
async fn allowed_once() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.ask("Hello").await;
    assert_eq!(f.request(0).tools.len(), 1);
    f.answer_text("Let me look.");
    f.answer(Ok(ChatEvent::ToolCallStart {
        id: "1".into(),
        name: "find".into(),
    }));
    f.until_states(&["Writing"]).await;
    assert!(f.finds("▸ Fake: find") && f.finds("Preparing…"));
    f.answer_calls(&[("find", json!({"q": "rust"}))]);
    f.until_states(&["Asking"]).await;
    assert!(f.finds("Waiting for approval") && f.finds("Fake: find"));
    assert!(f.finds("{\n  \"q\": \"rust\"\n}"));
    assert!(f.is_busy() && f.finds(icons::STOP));
    assert_eq!(f.tools.calls(), []);

    f.answer_card("Allow once");
    assert_eq!(f.states(), ["Running"]);
    assert!(!f.finds("Allow once") && f.finds("Running…"));
    f.requested().await;
    assert_eq!(f.tools.calls(), [("find".into(), json!({"q": "rust"}))]);
    assert_eq!(f.sent_results(), [(r#"{"q":"rust"}"#.into(), false)]);
    assert_eq!(f.request(1).tools.len(), 1);
    f.finish_reply("Found it.").await;
    assert!(!f.is_busy());
    assert_eq!(f.texts(), ["Hello", "Let me look.", "", "Found it."]);
    f.assert_stored().await;
    for shown in ["▸ Fake: find", "Done", "Let me look.", "Found it."] {
        assert!(f.finds(shown), "{shown}");
    }
    assert!(!f.finds("Arguments") && !f.finds("The model sent no text."));

    // Once only.
    f.ask("Again").await;
    f.answer_calls(&[("find", json!({}))]);
    f.until_states(&["Ok", "Asking"]).await;
    assert_eq!(f.tools.calls().len(), 1);
}

#[tokio::test]
async fn changed_tools_are_offered_from_the_next_step() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.ask("Hello").await;
    f.tools.offer(&["find", "list"]);
    // It was not told of "list".
    f.answer_calls(&[("find", json!({})), ("list", json!({}))]);
    f.until_states(&["Asking", "Waiting"]).await;
    f.answer_card("Deny");
    f.requested().await;
    let unknown = ("Unknown tool".into(), true);
    assert_eq!(f.sent_results()[1], unknown);
    assert_eq!(f.request(1).tools.len(), 2);

    f.tools.offer(&["list"]);
    f.answer_calls(&[("find", json!({})), ("list", json!({}))]);
    f.until_states(&["Denied", "NotRun", "NotRun", "Asking"])
        .await;
    f.answer_card("Deny");
    f.requested().await;
    assert_eq!(f.request(2).tools[0].name, "list");
}

#[tokio::test]
async fn always_allowed() {
    let mut f = Fixture::with_tools(&["find", "list"]).await;
    f.ask("Hello").await;
    f.answer_calls(&[
        ("find", json!({})),
        ("find", json!({})),
        ("list", json!({})),
    ]);
    f.until_states(&["Asking", "Waiting", "Waiting"]).await;
    f.answer_card("Always allow for this tool");
    f.until_states(&["Ok", "Ok", "Asking"]).await;
    assert_eq!(f.tools.calls().len(), 2);
    f.answer_card("Deny");
    f.requested().await;
    f.answer_calls(&[("find", json!({}))]);
    f.requested().await;
    f.finish_reply("Done.").await;
    assert_eq!(f.tools.calls().len(), 3);
    f.assert_stored().await;
}

#[tokio::test]
async fn denied() {
    let mut f = asking().await;
    f.answer_card("Deny");
    f.requested().await;
    let expected = "The user denied this tool call.";
    assert_eq!(f.sent_results(), [(expected.into(), true)]);
    assert_eq!(f.tools.calls(), []);
    assert!(f.finds("Denied"));
    f.finish_reply("Fine.").await;
    f.assert_stored().await;
}

/// The card was not there yet when the user aimed.
#[tokio::test]
async fn early_clicks_are_ignored() {
    let mut f = asking().await;
    for button in ["Allow once", "Always allow for this tool", "Deny"] {
        f.press_button(button);
        assert_eq!(f.states(), ["Asking"]);
    }
    assert_eq!(f.tools.calls(), []);
    f.answer_card("Allow once");
    assert_eq!(f.states(), ["Running"]);
}

/// Only the waiting call can be allowed, and only once.
#[tokio::test]
async fn other_calls_are_not_allowed() {
    let mut f = Fixture::with_tools(&["find", "list"]).await;
    f.ask("Hello").await;
    f.answer_calls(&[("find", json!({})), ("list", json!({}))]);
    f.until_states(&["Asking", "Waiting"]).await;
    f.clock.advance(TOO_EARLY);
    let reply = f.last().message.id;
    for (message, call) in [(reply, "2"), (MessageId::generate(), "1")] {
        f.act(Action::DecideCall(
            message,
            call.into(),
            Decision::AlwaysAllow,
        ));
    }
    assert_eq!(f.states(), ["Asking", "Waiting"]);
    let allow = Action::DecideCall(reply, "1".into(), Decision::AllowOnce);
    f.act(allow.clone());
    f.act(allow.clone());
    f.until_states(&["Ok", "Asking"]).await;
    f.clock.advance(TOO_EARLY);
    f.act(allow);
    assert_eq!(f.states(), ["Ok", "Asking"]);
    assert_eq!(f.tools.calls().len(), 1);
}

#[tokio::test]
async fn failures_go_to_the_model() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.tools
        .answer("find", Err(ToolError::Failed("file not found".into())));
    f.ask("Hello").await;
    f.answer_call("1", "find", json!({}), None);
    f.answer_call("2", "find", json!({}), Some("{q"));
    f.answer_calls(&[]);
    f.until_states(&["Asking", "Waiting"]).await;
    f.answer_card("Allow once");
    f.requested().await;
    let sent = f.sent_results();
    assert_eq!(sent[0], ("file not found".into(), true));
    assert!(sent[1].0.starts_with("Arguments were not valid JSON: "));
    assert!(sent[1].1);
    assert_eq!(f.states(), ["Error", "NotRun"]);

    f.answer_calls(&[("rm", json!({}))]);
    f.requested().await;
    assert_eq!(f.sent_results(), [("Unknown tool".into(), true)]);
    assert_eq!(f.tools.calls().len(), 1);
}

#[tokio::test]
async fn limit_and_continue() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.send(Message::ToolCallLimitChanged(2));
    f.ask("Hello").await;
    f.answer_calls(&[
        ("find", json!({})),
        ("find", json!({})),
        ("find", json!({})),
    ]);
    f.until_states(&["Asking", "Waiting", "Waiting"]).await;
    f.answer_card("Always allow for this tool");
    f.until_states(&["Ok", "Ok", "LimitReached"]).await;
    assert!(!f.is_busy());
    assert_eq!(f.tools.calls().len(), 2);
    f.assert_stored().await;
    assert!(f.finds("Not run: limit reached"));

    // Also after a restart.
    let id = f.open().id;
    f.send(Message::SessionOpened(Some(id)));
    f.loaded().await;
    f.press_button("Continue");
    f.requested().await;
    assert!(!f.finds("Continue"));
    assert_eq!(f.sent_results().len(), 3);
    f.answer_calls(&[("find", json!({}))]);
    f.requested().await;
    f.finish_reply("Done.").await;
    assert_eq!(f.tools.calls().len(), 3);
    assert!(!f.finds("Continue"));
    f.assert_stored().await;
}

#[tokio::test]
async fn stopped_at_approval() {
    let mut f = asking().await;
    f.act(Action::Stop);
    assert_eq!(f.states(), ["Stopped"]);
    assert!(!f.is_busy() && !f.finds("Allow once") && !f.finds("Continue"));
    let stopped = ("Stopped by the user".to_owned(), ToolOutcome::Stopped);
    assert_eq!(f.results(), [stopped]);
    f.assert_stored().await;
    f.ask("Go on").await;
    assert_eq!(f.tools.calls(), []);
    assert_eq!(f.request(1).messages.len(), 4);
}

#[tokio::test]
async fn stopped_while_it_runs() {
    let mut f = Fixture::with_tools(&["find"]).await;
    let late = Answer {
        delay: Duration::from_secs(60),
        result: Ok(ToolOutput::text("late")),
    };
    f.tools.answer("find", late);
    f.ask("Hello").await;
    f.answer_calls(&[("find", json!({})), ("find", json!({}))]);
    f.until_states(&["Asking", "Waiting"]).await;
    f.answer_card("Allow once");
    f.until(|f| f.tools.calls().len() == 1).await;
    f.clock.advance(3000);
    assert!(f.finds("Running… 3 s"));
    f.take_effects();
    f.act(Action::Stop);
    assert!(matches!(f.take_effects()[0], Effect::EndStream(_)));
    assert_eq!(f.states(), ["Stopped", "Stopped"]);
    assert!(!f.is_busy());
    f.assert_stored().await;
}

#[tokio::test]
async fn stopped_before_the_step_ended() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.ask("Hello").await;
    f.answer_call("1", "find", json!({}), None);
    f.until_states(&["Waiting"]).await;
    f.act(Action::Stop);
    assert_eq!(f.states(), ["Stopped"]);
    assert_eq!(f.texts().len(), 3);
    f.assert_stored().await;
}

/// The result of a call that ended just when the user stopped it.
#[tokio::test]
async fn late_results_are_dropped() {
    let mut f = asking().await;
    let (session, reply) = (f.open().id, f.last().message.id);
    f.act(Action::Stop);
    f.take_effects();
    let file = parley_core::domain::Attachment {
        id: parley_core::domain::AttachmentId::generate(),
        sha256: "0".into(),
        file_name: "a".into(),
        media_type: "image/png".into(),
        byte_size: 1,
        kind: parley_core::domain::AttachmentKind::Image,
        source: None,
    };
    let id = file.id;
    let result = ToolResult {
        content: vec![],
        files: vec![file],
        resources: vec![],
        is_error: false,
    };
    let done = Event::ToolDone(session, reply, "1".into(), Box::new(result));
    f.send(Message::ChatEvent(done));
    assert_eq!(f.take_effects(), [Effect::Discard(vec![id])]);
    assert_eq!(f.states(), ["Stopped"]);
}

#[tokio::test]
async fn failed_step_is_retried_alone() {
    let mut f = asking().await;
    f.answer_card("Allow once");
    f.requested().await;
    f.answer(Err(ErrorKind::Overloaded.into()));
    f.until(|f| f.last().has_failed()).await;
    assert!(!f.is_busy());
    f.press_button("Retry");
    f.requested().await;
    assert_eq!(f.request(2).messages, f.request(1).messages);
    f.finish_reply("Found.").await;
    assert_eq!(f.texts(), ["Hello", "", "", "Found."]);
    assert_eq!(f.tools.calls().len(), 1);
    f.assert_stored().await;
}

#[tokio::test]
async fn goes_on_in_another_session() {
    let mut f = asking().await;
    let first = f.open().id;
    f.new_chat().await;
    let second = f.open().id;
    assert_eq!(f.states(), [] as [&str; 0]);
    f.show(first).await;
    assert_eq!(f.states(), ["Asking"]);
    f.tools.answer(
        "find",
        Answer {
            delay: Duration::from_millis(300),
            result: Ok(ToolOutput::text("found")),
        },
    );
    f.answer_card("Allow once");
    f.show(second).await;
    f.requested().await;
    assert_eq!(f.sent_results(), [("found".into(), false)]);
    f.answer_text("Found.");
    f.answer_done();
    f.until(|f| !f.app.chat().is_replying(first)).await;
    f.show(first).await;
    assert_eq!(f.texts(), ["Hello", "", "", "Found."]);
    assert_eq!(f.states(), ["Ok"]);
    f.assert_stored().await;
}

#[tokio::test]
async fn keeps_its_model() {
    let mut f = asking().await;
    f.act(Action::Pick(Pick::Model("other".into())));
    f.answer_card("Allow once");
    f.requested().await;
    assert_eq!(f.request(1).model, "a-1");
    f.finish_reply("Done.").await;
    assert_eq!(f.last().message.model.as_deref(), Some("a-1"));
    f.ask("Next").await;
    assert_eq!(f.request(2).model, "other");
    let stored = f.store.session(f.open().id).await.unwrap();
    assert_eq!(stored.settings.model.as_deref(), Some("other"));
}

#[tokio::test]
async fn deleted_while_it_asks_or_quit() {
    let mut f = asking().await;
    let id = f.open().id;
    f.send(Message::Sidebar(sidebar::Action::ConfirmDelete(id)));
    f.until(|f| !f.app.chat().is_replying(id)).await;

    let mut f = asking().await;
    let id = f.open().id;
    f.take_effects();
    f.send(Message::Quit);
    let effects = f.take_effects();
    let [Effect::SaveToolResults(results), ..] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!((results.session_id, results.parts.len()), (id, 1));
}

#[tokio::test]
async fn regenerated_reply_asks_again() {
    let mut f = asking().await;
    f.answer_card("Allow once");
    f.requested().await;
    f.finish_reply("Found.").await;
    f.act(Action::Retry);
    f.requested().await;
    assert_eq!(f.texts(), ["Hello", ""]);
    assert_eq!(f.request(2).messages.len(), 1);
    f.answer_calls(&[("find", json!({}))]);
    f.until_states(&["Asking"]).await;
    assert_eq!(f.tools.calls().len(), 1);
    f.act(Action::Stop);

    // Nothing of the steps stays after an edit either.
    f.act(Action::EditMessage(f.open().messages[0].message.id));
    f.act(Action::SaveEdit);
    f.requested().await;
    f.finish_reply("Hi.").await;
    assert_eq!(f.texts(), ["Hello", "Hi."]);
    f.assert_stored().await;
}

#[tokio::test]
async fn images_are_stored_with_the_result() {
    let mut f = Fixture::with_tools(&["draw"]).await;
    let image = ToolContent::Image {
        media_type: "image/png".into(),
        bytes: parley_core::samples::png(3, 2),
    };
    let broken = ToolContent::Image {
        media_type: "image/png".into(),
        bytes: b"text".to_vec(),
    };
    f.tools.answer(
        "draw",
        Ok(ToolOutput {
            content: vec![ToolContent::Text("Here:".into()), image, broken],
            resources: vec![],
            is_error: false,
        }),
    );
    f.ask("Hello").await;
    f.answer_calls(&[("draw", json!({}))]);
    f.until_states(&["Asking"]).await;
    f.answer_card("Allow once");
    f.requested().await;
    let results = &f.open().messages[2].message;
    assert_eq!(results.attachments.len(), 1);
    let [MessagePart::ToolResult { content, .. }] = &results.parts[..] else {
        panic!("{results:?}");
    };
    let id = results.attachments[0];
    assert_eq!(content[1], ResultContent::Attachment { id });
    assert!(matches!(&content[2], ResultContent::Text { text } if text.contains("image")));
    f.finish_reply("Nice.").await;
    f.assert_stored().await;
    f.until(|f| matches!(f.open().files[&id].thumbnail, Thumbnail::Ready(_)))
        .await;
}

#[tokio::test]
async fn cards_open_and_copy() {
    let mut f = Fixture::with_tools(&["find"]).await;
    let long = "x".repeat(5000);
    f.tools.answer("find", Ok(ToolOutput::text(long.clone())));
    f.ask("Hello").await;
    f.answer_calls(&[("find", json!({"q": "a\u{202e}b"}))]);
    f.until_states(&["Asking"]).await;
    assert!(f.finds("{\n  \"q\": \"a\\u{202e}b\"\n}"));
    f.answer_card("Allow once");
    f.requested().await;
    f.finish_reply("Done.").await;
    f.press_button("▸ Fake: find");
    assert!(f.finds("▾ Fake: find") && f.finds("Arguments") && f.finds("Result"));
    assert!(f.finds(&"x".repeat(4096)));
    assert!(f.finds("Show all (904 B more)"));
    let id = f.open().messages[1].message.id;
    // It is out of view.
    let toggle = || Action::ToggleCard(id, "1".into(), CardPart::AllResult);
    f.act(toggle());
    assert!(f.finds(&long));
    assert!(f.finds("Show less"));
    f.act(toggle());

    for (index, expected) in ["{\n  \"q\": \"a\u{202e}b\"\n}", &long]
        .into_iter()
        .enumerate()
    {
        let part = if index == 0 { "Arguments" } else { "Result" };
        let mut ui = f.ui();
        let title = ui.find(part).unwrap().bounds();
        let first = ui.find("▾ Fake: find").unwrap().bounds();
        // At the other end of the line.
        let right = crate::geometry::DEFAULT_SIZE.width;
        let text = (0..40_u8).find_map(|step| {
            let x = right - 10.0 * f32::from(step);
            let mut ui = f.ui();
            ui.point_at(iced::Point::new(x, title.center_y()));
            ui.simulate(iced_test::simulator::click());
            copied(ui)
        });
        assert!(first.x < title.x + 20.0);
        assert_eq!(text.as_deref(), Some(expected));
    }
    f.act(Action::ToggleCard(id, "1".into(), CardPart::Details));
    assert!(!f.finds("Arguments"));
}

#[tokio::test]
async fn text_is_selected_across_cards() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.ask("Hello").await;
    f.answer_text("Let me look.");
    f.answer_calls(&[("find", json!({"q": 1}))]);
    f.until_states(&["Asking"]).await;
    f.answer_card("Allow once");
    f.requested().await;
    f.finish_reply("Found it.").await;
    f.press_button("▸ Fake: find");
    let mut ui = f.ui();
    let start = ui.find("Let me look.").unwrap();
    let start = start.visible_bounds().unwrap().position();
    let end = ui.find("Found it.").unwrap().visible_bounds().unwrap();
    let end = iced::Point::new(end.x + end.width + 50.0, end.center_y());
    drag_and_copy(&mut ui, start, end);
    let expected = "Let me look.\n\n{\n  \"q\": 1\n}\n\n{\"q\":1}\n\nFound it.";
    assert_eq!(copied(ui).as_deref(), Some(expected));
}

#[tokio::test]
async fn nothing_is_hidden_while_a_card_asks() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.ask("Hello").await;
    let long = "x".repeat(5000);
    f.answer_calls(&[("find", json!({"q": long}))]);
    f.until_states(&["Asking"]).await;
    let all = format!("{{\n  \"q\": \"{long}\"\n}}");
    assert!(f.finds(&all));
    // The buttons are further down.
    f.clock.advance(TOO_EARLY);
    let reply = f.last().message.id;
    f.act(Action::DecideCall(reply, "1".into(), Decision::Deny));
    f.requested().await;
    f.finish_reply("Ok.").await;
    f.press_button("▸ Fake: find");
    assert!(!f.finds(&all) && f.finds("Show all (917 B more)"));
}

#[tokio::test]
async fn model_without_tools() {
    let model = |id, tools| {
        let capabilities = Capabilities {
            tools,
            ..Capabilities::default()
        };
        header::model(id, capabilities)
    };
    let models = vec![model("a-1", false), model("a-2", true)];
    let mut f = header::chat_with(header::now(), models).await;
    assert!(!f.finds(TOOLS_OFF) && !f.finds("No tools"));
    f.tools.offer(&["find"]);
    assert!(f.finds(TOOLS_OFF) && f.finds("No tools"));
    // No server starts for it.
    f.tools.offer_prepared(&["find"], Duration::from_secs(9999));
    f.ask("Hello").await;
    assert_eq!(f.request(0).tools, []);
    f.tools.offer_prepared(&["find"], Duration::ZERO);
    f.finish_reply("Hi.").await;

    f.act(Action::Pick(Pick::Model("a-2".into())));
    assert!(!f.finds("No tools") && !f.finds("does not support tools"));
    f.ask("Hello").await;
    assert_eq!(f.request(1).tools.len(), 1);
}

/// Parley ended before the result was stored: the call may have run.
#[tokio::test]
async fn calls_without_a_result_have_an_unknown_outcome() {
    let call = MessagePart::ToolUse {
        id: "1".into(),
        name: "find".into(),
        input: json!({}),
        invalid_input: None,
        signatures: vec![],
    };
    let reply = NewMessage {
        parts: vec![call],
        ..reply("")
    };
    let mut f = with_messages(vec![user("Hello"), reply]).await;
    assert_eq!(f.states(), ["Unknown"]);
    assert!(f.finds("Outcome unknown") && !f.finds("Allow once"));
    f.tools.offer(&["find"]);
    f.ask("Go on").await;
    let sent = &f.request(0).messages[2];
    assert_eq!(sent.role, Role::Tool);
    let [Part::ToolResult { content, .. }] = &sent.parts[..] else {
        panic!("{sent:?}");
    };
    let [Part::Text(text)] = &content[..] else {
        panic!("{content:?}");
    };
    assert!(text.contains("may have run"), "{text}");
}

#[tokio::test]
async fn limit_is_set_in_settings() {
    let mut f = Fixture::chat().await;
    f.open_settings();
    assert!(f.finds("Most tool calls per message") && f.finds("25"));
    f.send(Message::ToolCallLimitChanged(40));
    assert!(f.finds("40"));
}

/// A double click that closes something above the card answers nothing.
#[tokio::test]
async fn clicks_right_after_the_card_is_uncovered_are_ignored() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.ask("Hello").await;
    f.answer_calls(&[("find", json!({}))]);
    f.until_states(&["Asking"]).await;
    let reply = f.last().message.id;
    let allow = Action::DecideCall(reply, "1".into(), Decision::AlwaysAllow);
    f.clock.advance(TOO_EARLY);
    for uncover in [
        Message::Chat(Action::ToggleThinking(reply)),
        Message::DialogChoice(Choice::Cancel),
        Message::Downloads(crate::downloads::Message::Hide(0)),
    ] {
        f.send(uncover);
        f.act(allow.clone());
        assert_eq!(f.states(), ["Asking"]);
        f.clock.advance(TOO_EARLY);
    }
    let session = f.open().id;
    f.send(Message::ChatEvent(Event::Picked(session, vec![])));
    f.act(allow.clone());
    assert_eq!(f.states(), ["Asking"]);
    f.clock.advance(TOO_EARLY);
    // The click that activates the window counts.
    f.send(Message::OsThemeDetected(iced::Theme::Dark));
    f.act(allow);
    f.requested().await;
    assert_eq!(f.tools.calls().len(), 1);
    f.finish_reply("Ok.").await;
}

#[tokio::test]
async fn clicks_right_after_a_formula_changes_its_height_are_ignored() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.ask("Hello").await;
    f.answer_text("$$x$$\n");
    f.answer_calls(&[("find", json!({}))]);
    f.until_states(&["Asking"]).await;
    f.until(|f| f.last().formulas[0].known.is_some()).await;
    f.clock.advance(TOO_EARLY);
    let key = FormulaKey {
        source: f.last().formulas[0].source.clone(),
        color: [0; 3],
    };
    let answers = vec![(key, Err(MathError::Typesetting))];
    f.send(Message::ChatEvent(Event::FormulasRendered(answers.clone())));
    let allow = Action::DecideCall(f.last().message.id, "1".into(), Decision::AllowOnce);
    f.act(allow.clone());
    assert_eq!(f.states(), ["Asking"]);
    f.clock.advance(TOO_EARLY);
    // Nothing changes.
    f.send(Message::ChatEvent(Event::FormulasRendered(answers)));
    f.act(allow);
    f.requested().await;
    assert_eq!(f.tools.calls().len(), 1);
    f.finish_reply("Ok.").await;
}

#[tokio::test]
async fn a_tool_that_is_gone_is_not_allowed() {
    let mut f = Fixture::with_tools(&["find"]).await;
    f.ask("Hello").await;
    f.answer_calls(&[("find", json!({}))]);
    f.until_states(&["Asking"]).await;
    f.tools.offer(&["other"]);
    f.answer_card("Always allow for this tool");
    f.requested().await;
    assert_eq!(f.tools.calls(), []);
    assert_eq!(f.sent_results(), [("Unknown tool".into(), true)]);
    f.finish_reply("Ok.").await;
}

#[tokio::test]
async fn servers_start_before_the_first_request() {
    let mut f = Fixture::chat().await;
    f.tools.offer_prepared(&["find"], Duration::from_millis(50));
    f.type_text("Hello");
    f.act(Action::Send);
    f.until(|f| f.finds("Starting tool servers…")).await;
    assert!(f.provider.sent.lock().unwrap().is_empty());
    f.requested().await;
    assert!(!f.finds("Starting tool servers…"));
    assert_eq!(f.request(0).tools.len(), 1);
    f.finish_reply("Hi.").await;
    f.assert_stored().await;

    // Stop gives up.
    f.tools.offer_prepared(&["find"], Duration::from_secs(9999));
    f.type_text("Hello");
    f.act(Action::Send);
    f.until(|f| f.finds("Starting tool servers…")).await;
    f.act(Action::Stop);
    assert!(!f.is_busy());
    assert_eq!(*f.status(), MessageStatus::Stopped);
    let (session, reply) = (f.open().id, f.last().message.id);
    f.send(Message::ChatEvent(Event::ToolsReady(session, reply)));
    assert_eq!(f.provider.sent.lock().unwrap().len(), 1);
}

/// Its calls never give a result.
struct Panics(FakeToolRegistry);

#[async_trait::async_trait]
impl ToolRegistry for Panics {
    fn tools(&self, chat: &ToolOverrides) -> Arc<[ToolDef]> {
        self.0.tools(chat)
    }

    fn must_prepare(&self, _chat: &ToolOverrides) -> bool {
        true
    }

    async fn prepare(&self, _chat: &ToolOverrides) {
        panic!("test");
    }

    async fn call(
        &self,
        _: SessionId,
        _: &str,
        _: &str,
        _: Value,
    ) -> Result<ToolOutput, ToolError> {
        panic!("test");
    }

    fn set_approval(&self, _name: &str, _origin: &str, _approval: Approval) {}
}

#[tokio::test]
async fn a_panic_ends_the_call() {
    let tools = Arc::new(Panics(FakeToolRegistry::new(&["find"])));
    let (session, reply) = (SessionId::generate(), MessageId::generate());
    let prepared = prepare_tools(session, reply, ToolOverrides::default(), tools.clone());
    let (message, _) = first_message(prepared).await;
    let Message::ChatEvent(Event::ToolsReady(of, _)) = message else {
        panic!("{message:?}");
    };
    assert_eq!(of, session);

    let dir = tempfile::tempdir().unwrap();
    let run = ToolRun {
        session,
        reply,
        call: chat::ToolCall {
            id: "1".into(),
            name: "find".into(),
            input: json!({}),
            origin: "fake".into(),
        },
    };
    let called = run_tool(run, tools, Store::open(dir.path()).unwrap());
    let (message, _) = first_message(called).await;
    let Message::ChatEvent(Event::ToolDone(.., result)) = message else {
        panic!("{message:?}");
    };
    assert!(result.is_error);
    let [ResultContent::Text { text }] = &result.content[..] else {
        panic!("{result:?}");
    };
    assert!(text.ends_with("The tool may have run."), "{text}");
}

#[tokio::test]
async fn a_chat_chooses_its_servers_from_the_next_step() {
    let mut settings = with_endpoints(&["a"]);
    let transport = Transport::Http {
        url: "http://localhost".into(),
        headers: vec![],
        client: OAuthClient::default(),
    };
    let server = McpServer::new("Files", transport);
    settings.mcp_servers.push(server.clone());
    let mut f = Fixture::new(settings, async |_| {}).await;
    f.new_chat().await;
    f.tools.offer(&["find"]);
    f.ask("Hello").await;
    f.act(Action::Use(server.id.clone(), None, false));
    f.act(Action::Use(server.id.clone(), Some("x".into()), false));
    // Not in this step.
    f.app.chat().tools(f.open().id);
    assert!(f.tools.chat().is_empty());
    f.answer_calls(&[("find", json!({}))]);
    f.until_states(&["Asking"]).await;
    f.answer_card("Deny");
    f.requested().await;
    let chosen = f.tools.chat();
    assert!(!chosen.uses(&server) && !chosen.uses_tool(&server, "x"));
    f.finish_reply("Ok.").await;
    let session = f.store.session(f.open().id).await.unwrap();
    assert_eq!(session.settings.tools, chosen);

    f.act(Action::Use(server.id.clone(), None, true));
    f.act(Action::Use(server.id.clone(), Some("x".into()), true));
    assert!(f.open().tool_choice().unwrap().is_empty());
}
