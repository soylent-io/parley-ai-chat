//! What MCP servers ask for: models, forms and web pages.

use std::io;

use parley_core::Redacted;
use parley_core::domain::{ResultContent, ToolInput, ToolOutcome};
use parley_core::mcp::{McpServer, SamplingPolicy};
use parley_core::tools::Approval;
use parley_mcp::form::{FieldValue, form_spec};
use parley_mcp::sampling::{Priorities, SamplingMessage, SamplingPart, SamplingRequest};
use parley_mcp::{Event as McpEvent, InputAnswer, InputId, InputKind, InputRequest, UrlRequest};
use serde_json::{Value, json};
use tracing_subscriber::EnvFilter;
use wiremock::MockServer;

use super::servers::http;
use super::updates::REPLY;
use super::*;
use crate::chat::SheetAction;
use crate::requests::{Action as Act, Effect as RequestEffect, Message as RequestMessage};
use crate::servers;
use crate::shortcut::Shortcut;
use crate::testing::asking_server;

const SHEET: &str = "Server requests";

fn sampling() -> Value {
    let message = |text: &str| json!({"role": "user", "content": {"type": "text", "text": text}});
    json!({
        "method": "sampling/createMessage",
        "params": {
            "systemPrompt": "secret-system",
            "messages": [message("secret-prompt")],
            "maxTokens": 300,
            "temperature": 0.5,
        },
    })
}

fn form() -> Value {
    json!({
        "method": "elicitation/create",
        "params": {"mode": "form", "message": "Who are you?", "requestedSchema": schema()},
    })
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": {"type": "string", "title": "Name", "description": "As on the badge"},
            "password": {"type": "string", "title": "Word"},
            "agree": {"type": "boolean", "title": "I agree"},
            "color": {"type": "array", "title": "Colors", "items": {"enum": ["red", "blue"]}},
        },
        "required": ["name"],
    })
}

fn page(url: &str) -> Value {
    let params = json!({
        "mode": "url", "message": "Sign in", "url": url, "elicitationId": "1",
    });
    json!({"method": "elicitation/create", "params": params})
}

/// The model calls the server's tool, which asks for this. The mock has to live on.
async fn asked(request: Value, set: impl FnOnce(&mut McpServer)) -> (Fixture, MockServer) {
    let server = asking_server(request).await;
    let mut asking = http("Asker", server.uri());
    asking.set_approval("ask", Approval::AlwaysAllow);
    set(&mut asking);
    let mut f = Fixture::with_servers(vec![asking]).await;
    f.ask("Hello").await;
    f.call("asker__ask", json!({}));
    (f, server)
}

impl Fixture {
    fn press_late(&mut self, button: &str) {
        self.clock.advance(TOO_EARLY);
        self.press_button(button);
    }

    /// What the tool got, and what is kept of the requests.
    fn outcome(&self) -> (String, ToolOutcome, Vec<ToolInput>) {
        let results = self.open().messages.iter().rev();
        let mut parts = results.flat_map(|view| &view.message.parts);
        let result = parts.find_map(|part| match part {
            MessagePart::ToolResult {
                content,
                outcome,
                inputs,
                ..
            } => match &content[..] {
                [ResultContent::Text { text }] => Some((text.clone(), *outcome, inputs.clone())),
                other => panic!("{other:?}"),
            },
            _ => None,
        });
        result.expect("no result")
    }

    fn server_event(&mut self, event: McpEvent) {
        self.send(Message::Servers(servers::Message::Registry(event)));
    }

    /// Without a call of a chat.
    fn asks_for(&mut self, id: u64, kind: InputKind) {
        let server = self.app.settings().mcp_servers[0].id.clone();
        self.server_event(McpEvent::Input(Box::new(InputRequest {
            id: InputId(id),
            server,
            session: None,
            kind,
        })));
    }

    fn request_act(&mut self, id: u64, action: Act) {
        self.send(Message::Requests(RequestMessage::Act(InputId(id), action)));
    }

    fn answers(&self) -> Vec<(u64, InputAnswer)> {
        let effects = self.request_effects.iter();
        effects
            .filter_map(|effect| match effect {
                RequestEffect::Answer(id, answer) => Some((id.0, answer.clone())),
                _ => None,
            })
            .collect()
    }

    fn opened(&self) -> Vec<String> {
        self.opener.opened.lock().unwrap().clone()
    }

    fn requests(&self) -> usize {
        self.provider.sent.lock().unwrap().len()
    }
}

fn form_kind() -> InputKind {
    InputKind::Form {
        message: "Who?".into(),
        form: form_spec(&schema()).unwrap(),
    }
}

fn sampling_kind() -> InputKind {
    InputKind::Sampling(SamplingRequest {
        system: None,
        messages: vec![SamplingMessage {
            role: Role::User,
            parts: vec![SamplingPart::Text("Hi\u{200b}".into())],
        }],
        max_tokens: 5000,
        temperature: None,
        hints: vec![],
        priorities: Priorities::default(),
    })
}

fn usage() -> ChatEvent {
    ChatEvent::Usage(parley_core::llm::Usage {
        input_tokens: Some(1200),
        output_tokens: Some(300),
        ..Default::default()
    })
}

async fn without_chat() -> Fixture {
    Fixture::with_servers(vec![http("Asker", "http://localhost:9/".into())]).await
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend(line);
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// Everything that `RUST_LOG` can turn on, of this thread.
    fn start(&self) -> tracing::subscriber::DefaultGuard {
        let log = self.clone();
        let filter = EnvFilter::new("trace");
        tracing::subscriber::set_default(crate::logging::subscriber(filter, move || log.clone()))
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

#[tokio::test]
async fn a_server_uses_the_model_after_two_questions() {
    let log = Log::default();
    let _guard = log.start();
    let (mut f, _server) = asked(sampling(), |_| {}).await;
    f.until(|f| f.finds("Approve once")).await;
    assert!(f.finds("“Asker” wants to use A · a-1"));
    assert!(f.finds("temperature 0.5") && f.finds("up to 300"));
    assert_eq!(f.attention, [Some(f.window)]);
    // Too early.
    f.press_button("Approve once");
    assert_eq!(f.requests(), 1);
    f.press_late("Approve once");
    f.until(|f| f.requests() == 2).await;
    let request = f.request(1);
    assert_eq!(request.model, "a-1");
    assert_eq!(request.params.max_tokens, Some(300));
    assert_eq!(request.tools, []);
    assert!(format!("{request:?}").contains("secret-prompt"));
    f.answer_text("secret-reply");
    f.answer(Ok(usage()));
    f.answer_done();
    f.until(|f| f.finds("Send")).await;
    assert!(f.finds("Send the reply of a-1 to “Asker”?"));
    assert!(f.finds("Sampling · a-1 · 1.2k in · 300 out"));
    f.press_late("Send");
    f.until(|f| f.requests() == 3).await;
    let (result, outcome, inputs) = f.outcome();
    assert!(result.contains("secret-reply"), "{result}");
    assert_eq!(outcome, ToolOutcome::Ok);
    let usage = Usage {
        input_tokens: Some(1200),
        output_tokens: Some(300),
    };
    let model = "a-1".into();
    assert_eq!(inputs, [ToolInput::Sampling { model, usage }]);
    let log = log.text();
    assert!(log.contains("a server asks for input"), "{log}");
    assert!(log.contains("a model replied to a server"), "{log}");
    assert!(!log.contains("secret-"), "{log}");
}

#[tokio::test]
async fn the_user_refuses_a_request_or_its_reply() {
    let (mut f, _server) = asked(sampling(), |_| {}).await;
    f.until(|f| f.finds("Deny")).await;
    f.press_late("Deny");
    f.until(|f| f.requests() == 2).await;
    let (result, outcome, inputs) = f.outcome();
    assert!(
        result.contains("User rejected sampling request"),
        "{result}"
    );
    assert_eq!((outcome, inputs), (ToolOutcome::Error, vec![]));

    f.call("asker__ask", json!({}));
    f.until(|f| f.finds("Approve once")).await;
    f.press_late("Approve once");
    f.until(|f| f.requests() == 3).await;
    f.answer_text("No.");
    f.answer_done();
    f.until(|f| f.finds("Discard")).await;
    f.press_late("Discard");
    f.until(|f| f.requests() == 4).await;
    let (result, _, inputs) = f.outcome();
    assert!(result.contains("User rejected sampling result"), "{result}");
    // It was paid for.
    assert_eq!(inputs.len(), 1);
}

#[tokio::test]
async fn always_allow_skips_both_questions() {
    let (mut f, _server) = asked(sampling(), |_| {}).await;
    f.until(|f| f.finds("Always allow for this server")).await;
    f.press_late("Always allow for this server");
    for round in 0..2 {
        f.until(|f| f.requests() == 2 + 2 * round).await;
        f.answer_text("Yes.");
        f.answer_done();
        f.until(|f| f.requests() == 3 + 2 * round).await;
        assert!(f.outcome().0.contains("Yes."));
        assert!(!f.finds("Send"));
        f.call("asker__ask", json!({}));
    }
    let server = &f.app.settings().mcp_servers[0];
    assert_eq!(server.sampling, SamplingPolicy::AlwaysAllow);
    assert_eq!(f.attention.len(), 1);
}

#[tokio::test]
async fn stop_ends_the_request_with_the_turn() {
    let (mut f, _server) = asked(sampling(), |_| {}).await;
    f.until(|f| f.finds("Approve once")).await;
    f.press_late("Approve once");
    f.until(|f| f.requests() == 2).await;
    assert!(f.is_connected());
    f.act(Action::Stop);
    f.until(|f| !f.is_connected()).await;
    assert!(!f.is_busy() && !f.finds("Cancel"));
}

#[tokio::test]
async fn a_failed_reply_can_be_tried_again() {
    let (mut f, _server) = asked(sampling(), |_| {}).await;
    f.until(|f| f.finds("Approve once")).await;
    f.press_late("Approve once");
    f.until(|f| f.requests() == 2).await;
    f.answer(Err(ErrorKind::Auth.into()));
    f.until(|f| f.finds("Approve once")).await;
    f.press_late("Approve once");
    f.until(|f| f.requests() == 3).await;
    // Ends the request to the model, too.
    f.press_late("Cancel");
    f.until(|f| f.requests() == 4).await;
    assert_eq!(f.outcome().1, ToolOutcome::Error);
}

#[tokio::test]
async fn a_form_is_filled_in_on_the_card() {
    let log = Log::default();
    let _guard = log.start();
    let (mut f, _server) = asked(form(), |_| {}).await;
    f.until(|f| f.finds("“Asker” asks for input")).await;
    for text in [
        "Who are you?",
        "Name (required)",
        "As on the badge",
        "Never enter passwords, API keys or payment details here.",
        "This looks like a secret. Servers must not ask for one in a form.",
    ] {
        assert!(f.finds(text), "{text}");
    }
    f.clock.advance(TOO_EARLY);
    // Without the name.
    assert!(f.click("Accept").is_empty());
    assert!(!f.finds("Required"));
    let id = f.request_id();
    let text = |text: &str| Redacted::new(FieldValue::Text(text.into()));
    f.request_act(id, Act::Enter(0, text("secret-name")));
    f.request_act(id, Act::Enter(0, text("")));
    assert!(f.click("Accept").is_empty());
    f.request_act(id, Act::Enter(0, text("secret-name")));
    f.press_button("I agree");
    f.press_button("blue");
    f.press_late("Accept");
    f.until(|f| f.requests() == 2).await;
    let result: Value = serde_json::from_str(&f.outcome().0).unwrap();
    let content = json!({"name": "secret-name", "agree": true, "color": ["blue"]});
    assert_eq!(result, json!({"action": "accept", "content": content}));
    assert!(!log.text().contains("secret-"));
}

impl Fixture {
    fn request_id(&self) -> u64 {
        let message = self.click("Decline").pop().unwrap();
        let Message::Requests(RequestMessage::Act(id, _)) = message else {
            panic!("{message:?}");
        };
        id.0
    }
}

#[tokio::test]
async fn escape_cancels_a_form() {
    let (mut f, _server) = asked(form(), |_| {}).await;
    f.until(|f| f.finds("Decline")).await;
    f.clock.advance(TOO_EARLY);
    f.send(Message::Shortcut(f.window, Shortcut::Escape));
    // The key is held.
    for _ in 0..3 {
        f.clock.advance(TOO_EARLY - 1);
        f.act(Action::StopByKey);
    }
    f.until(|f| f.requests() == 2).await;
    assert_eq!(f.outcome().0, r#"{"action":"cancel"}"#);
    f.clock.advance(TOO_EARLY);
    f.act(Action::StopByKey);
    assert!(!f.is_busy());
}

#[tokio::test]
async fn forms_parley_cannot_show_are_declined() {
    let inner = json!({"type": "object", "properties": {}});
    let mut form = form();
    form["params"]["requestedSchema"]["properties"]["deep"] = inner;
    let (mut f, _server) = asked(form, |_| {}).await;
    f.until(|f| f.requests() == 2).await;
    let (result, _, inputs) = f.outcome();
    assert_eq!(result, r#"{"action":"decline"}"#);
    assert_eq!(inputs, [ToolInput::UnsupportedForm]);
    assert!(f.finds("This server asked for a form Parley cannot show"));
}

#[tokio::test]
async fn a_web_page_is_opened_after_consent() {
    let (mut f, _server) = asked(page("http://p\u{430}ypal.com/a"), |_| {}).await;
    f.until(|f| f.finds("Open in browser")).await;
    assert!(f.finds("xn--pypal-4ve.com") && f.finds("http://xn--pypal-4ve.com/a"));
    let imitated =
        "The name of this site is also written “p\u{430}ypal.com”. It may imitate another site.";
    assert!(f.finds(imitated));
    assert!(f.finds("The connection is not encrypted: others can read and change what you send."));
    // Not a link.
    f.clock.advance(TOO_EARLY);
    assert!(f.click("http://xn--pypal-4ve.com/a").is_empty());
    assert_eq!(f.opened(), [""; 0]);
    f.press_button("Open in browser");
    f.until(|f| f.finds("Finished in the browser?")).await;
    assert_eq!(f.opened(), ["http://xn--pypal-4ve.com/a"]);
    assert_eq!(f.requests(), 1);
    f.press_late("Continue");
    f.until(|f| f.requests() == 2).await;
    assert_eq!(f.outcome().0, r#"{"action":"accept"}"#);
}

#[tokio::test]
async fn requests_without_a_chat_cover_the_window() {
    let mut f = without_chat().await;
    f.asks_for(1, form_kind());
    f.asks_for(2, sampling_kind());
    assert!(f.finds(SHEET) && f.finds("“Asker” asks for input"));
    assert!(f.finds("The text has hidden characters that you cannot see here but the model can."));
    assert_eq!(f.attention.len(), 2);
    // Nothing else reacts.
    f.type_text("Hello");
    f.act(Action::Send);
    assert!(!f.is_busy());
    f.clock.advance(TOO_EARLY);
    f.send(Message::Shortcut(f.window, Shortcut::Escape));
    assert_eq!(f.answers(), [(1, InputAnswer::Cancelled)]);
    // The other one moved.
    f.press_button("Deny");
    assert_eq!(f.answers().len(), 1);
    f.press_late("Deny");
    let refused = InputAnswer::Refused("User rejected sampling request".into());
    assert_eq!(f.answers()[1], (2, refused));
    assert!(!f.finds(SHEET));
}

#[tokio::test]
async fn a_prompt_given_up_asks_for_nothing() {
    let server = asking_server(form()).await;
    let mut f = Fixture::with_servers(vec![http("Asker", server.uri())]).await;
    f.type_text("/");
    f.press_button("Start Asker to load prompts");
    f.until(|f| f.finds("asker:ask")).await;
    f.press_button("asker:ask");
    f.until(|f| f.finds(SHEET)).await;
    // A dialog covers the sheet; the chat goes away meanwhile.
    let session = f.open().id;
    f.send(Message::SidebarEvent(sidebar::Event::Deleted(session)));
    f.until(|f| !f.finds(SHEET)).await;
    assert_eq!(f.answers(), []);
}

/// As for a read or the run of a prompt, which have no chat.
#[tokio::test]
async fn what_is_below_a_request_stays() {
    let mut f = without_chat().await;
    f.act(Action::Sheet(SheetAction::Open));
    assert!(f.open().sheet.is_some());
    f.asks_for(1, form_kind());
    f.clock.advance(TOO_EARLY);
    let escape = Message::Shortcut(f.window, Shortcut::Escape);
    f.send(escape.clone());
    assert_eq!(f.answers(), [(1, InputAnswer::Cancelled)]);
    // Pressed twice.
    f.send(escape.clone());
    assert!(f.open().sheet.is_some());
    f.clock.advance(TOO_EARLY);
    f.send(escape);
    assert!(f.open().sheet.is_none());
}

#[tokio::test]
async fn a_dragged_file_leaves_during_a_request() {
    let mut f = without_chat().await;
    f.send(Message::Drag(f.window, Action::DragOver(true)));
    assert!(f.app.chat().is_drop_target);
    f.asks_for(1, form_kind());
    f.send(Message::Drag(f.window, Action::DragOver(false)));
    assert!(!f.app.chat().is_drop_target);
}

#[tokio::test]
async fn an_update_waits_for_an_answer() {
    let mut f = without_chat().await;
    f.send(Message::Updates(crate::updates::tests::checked("99.1.0")));
    f.send(Message::Updates(crate::updates::Message::Install));
    f.asks_for(1, form_kind());
    let downloaded = crate::updates::Message::Downloaded(1, Ok("file".into()));
    f.send(Message::Updates(downloaded));
    assert!(!f.is_installing() && f.finds(REPLY));
    f.press_late("Decline");
    assert!(f.is_installing());
}

#[tokio::test]
async fn the_sheet_waits_below_a_dialog() {
    let mut f = without_chat().await;
    let session = f.open().id;
    f.send(Message::Sidebar(sidebar::Action::Delete(session)));
    f.asks_for(1, form_kind());
    f.clock.advance(TOO_EARLY);
    f.send(Message::Shortcut(f.window, Shortcut::Escape));
    assert_eq!(f.answers(), []);
    // It is new to the user.
    f.press_button("Decline");
    assert_eq!(f.answers(), []);
    f.press_late("Decline");
    assert_eq!(f.answers(), [(1, InputAnswer::Declined)]);
}

#[tokio::test]
async fn requests_wait_for_a_window() {
    let mut f = without_chat().await;
    f.send(Message::WindowClosed(f.window));
    f.asks_for(1, form_kind());
    assert_eq!(f.attention, [None]);
    f.send(Message::WindowOpened(WindowKind::Main, f.window));
    assert!(f.finds(SHEET));
    f.press_button("Decline");
    assert_eq!(f.answers(), []);
    f.press_late("Decline");
    assert_eq!(f.answers(), [(1, InputAnswer::Declined)]);
}

#[tokio::test]
async fn a_server_gives_up() {
    let mut f = without_chat().await;
    f.asks_for(1, form_kind());
    f.server_event(McpEvent::InputClosed {
        id: InputId(1),
        by_server: true,
    });
    assert!(f.finds("The server cancelled the request") && !f.finds("Accept"));
    f.press_late("Dismiss");
    assert!(!f.finds(SHEET));
    f.asks_for(2, form_kind());
    f.server_event(McpEvent::InputClosed {
        id: InputId(2),
        by_server: false,
    });
    assert!(!f.finds(SHEET));
    // The same notice is shown once.
    for id in [5, 6] {
        f.asks_for(id, form_kind());
        f.server_event(McpEvent::InputClosed {
            id: InputId(id),
            by_server: true,
        });
    }
    f.press_late("Dismiss");
    assert!(!f.finds(SHEET));
    f.asks_for(3, InputKind::UnsupportedForm);
    f.server_event(McpEvent::InputClosed {
        id: InputId(3),
        by_server: true,
    });
    assert!(f.finds("This server asked for a form Parley cannot show"));
    // Nor does it move what is there.
    f.clock.advance(TOO_EARLY);
    f.asks_for(4, InputKind::UnsupportedForm);
    f.press_button("Dismiss");
    assert!(!f.finds(SHEET));
    let declined = |id| (id, InputAnswer::Declined);
    assert_eq!(f.answers(), [declined(3), declined(4)]);
}

#[tokio::test]
async fn a_wrong_default_is_told() {
    let mut f = without_chat().await;
    let schema = json!({
        "type": "object",
        "properties": {
            "mail": {"type": "string", "format": "email", "default": "none"},
            "name": {"type": "string"},
        },
        "required": ["name"],
    });
    let form = form_spec(&schema).unwrap();
    let message = String::new();
    f.asks_for(1, InputKind::Form { message, form });
    assert!(f.finds("Enter an email address") && !f.finds("Required"));
}

#[tokio::test]
async fn an_older_server_is_told_once_the_page_opens() {
    let mut f = without_chat().await;
    let url = UrlRequest {
        message: String::new(),
        url: "https://example.com".parse().unwrap(),
        is_awaited: false,
    };
    f.asks_for(1, InputKind::Url(url));
    assert!(!f.finds("The connection is not encrypted: others can read and change what you send."));
    f.press_late("Open in browser");
    f.until(|f| !f.answers().is_empty()).await;
    assert_eq!(f.answers(), [(1, InputAnswer::Accepted(None))]);
    assert_eq!(f.opened(), ["https://example.com/"]);
}

#[tokio::test]
async fn the_user_edits_the_request() {
    let mut f = without_chat().await;
    f.asks_for(1, sampling_kind());
    // The limit of the server.
    assert!(f.finds("up to 4096"));
    f.clock.advance(TOO_EARLY);
    for tokens in ["0", "4097", "x"] {
        f.request_act(1, Act::MaxTokens(tokens.into()));
        assert!(f.click("Approve once").is_empty(), "{tokens}");
        f.request_act(1, Act::Approve);
    }
    assert_eq!(f.requests(), 0);
    f.request_act(1, Act::MaxTokens("20".into()));
    f.request_act(1, Act::Model("other".into()));
    f.request_act(1, Act::Role(0, Role::Assistant));
    let edit = text_editor::Edit::Paste(Arc::new("Oh ".into()));
    let edit = Redacted::new(text_editor::Action::Edit(edit));
    let field = crate::requests::sampling::Field::Part(0, 0);
    f.request_act(1, Act::Edit(field, edit));
    // The error that was shown is gone.
    f.clock.advance(TOO_EARLY);
    f.request_act(1, Act::Approve);
    f.until(|f| f.requests() == 1).await;
    let request = f.request(0);
    assert_eq!(request.model, "other");
    assert_eq!(request.params.max_tokens, Some(20));
    assert_eq!(request.messages[0].role, Role::Assistant);
    assert!(format!("{:?}", request.messages[0]).contains("Oh Hi"));
}

#[tokio::test]
async fn hints_count_only_if_the_user_is_asked() {
    for (policy, endpoint, model) in [
        (SamplingPolicy::Ask, "b", "b-1"),
        (SamplingPolicy::AlwaysAllow, "a", "a-1"),
    ] {
        let mut server = http("Asker", "http://localhost:9/".into());
        server.sampling = policy;
        let mut settings = with_endpoints(&["a", "b"]);
        settings.mcp_servers = vec![server];
        let secrets = Arc::new(MemorySecretStore::default());
        let mut f = Fixture::with_registry(settings, secrets, true, async |_| {}).await;
        f.new_chat().await;
        let InputKind::Sampling(mut request) = sampling_kind() else {
            unreachable!()
        };
        request.hints = vec!["b-1".into()];
        f.asks_for(1, InputKind::Sampling(request));
        if policy == SamplingPolicy::Ask {
            f.press_late("Approve once");
        }
        f.until(|f| f.requests() == 1).await;
        assert_eq!(f.request(0).model, model);
        assert_eq!(f.provider.sent.lock().unwrap()[0].endpoint, endpoint.into());
    }
}

#[tokio::test]
async fn without_a_model_the_user_chooses_one() {
    let mut server = http("Asker", "http://localhost:9/".into());
    server.sampling = SamplingPolicy::AlwaysAllow;
    server.sampling_model = parley_core::mcp::SamplingModel::Fixed {
        endpoint_id: "gone".into(),
        model: "m".into(),
    };
    let mut f = Fixture::with_servers(vec![server]).await;
    f.asks_for(1, sampling_kind());
    assert!(f.finds(SHEET) && f.finds("Choose a model"));
    assert!(f.click("Approve once").is_empty());
    assert_eq!(f.requests(), 0);
}
