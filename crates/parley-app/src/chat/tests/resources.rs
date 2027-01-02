//! Resources and prompts of MCP servers.

use base64::Engine as _;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use parley_core::domain::{McpSource, MessagePart};
use parley_core::llm::Part;
use parley_core::samples::png;
use parley_mcp::ServerStatus;
use serde_json::{Value, json};
use wiremock::MockServer;

use super::servers::{http, local};
use super::*;
use crate::shortcut::Shortcut;
use crate::sidebar::Direction;
use crate::testing::mcp_server_with;

fn encoded_png() -> String {
    base64::engine::general_purpose::STANDARD.encode(png(4, 4))
}

fn answer(method: &str, params: &Value) -> Option<Value> {
    let text =
        |role: &str, text: &str| json!({"role": role, "content": {"type": "text", "text": text}});
    let image = || {
        let data = encoded_png();
        json!({"role": "user", "content": {"type": "image", "data": data, "mimeType": "image/png"}})
    };
    let gone = || {
        let link = json!({"type": "resource_link", "uri": "file:///gone", "name": "gone"});
        json!({"role": "user", "content": link})
    };
    Some(match method {
        "initialize" => json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {"tools": {}, "resources": {}, "prompts": {}, "completions": {}},
            "serverInfo": {"name": "fake", "version": "1.2"},
        }),
        "resources/list" => json!({"resources": [
            {"uri": "file:///notes.md", "name": "notes", "mimeType": "text/markdown", "size": 7},
            {"uri": "file:///logo.png", "name": "logo", "mimeType": "image/png"},
            {"uri": "file:///big", "name": "big"},
        ]}),
        "resources/templates/list" => json!({"resourceTemplates": [
            {"uriTemplate": "memo://{owner}/{repo}{?page}", "name": "memo"},
            {"uriTemplate": "memo://{", "name": "broken"},
        ]}),
        "resources/read" => {
            let uri = params["uri"].as_str()?;
            let contents = match uri {
                "file:///notes.md" => json!([
                    {"uri": uri, "mimeType": "text/markdown", "text": "# Notes"},
                    {"uri": "file:///more.txt", "text": "more"},
                ]),
                "file:///logo.png" => {
                    let blob = encoded_png();
                    json!([{"uri": uri, "mimeType": "image/png", "blob": blob}])
                }
                "file:///big" => json!([{"uri": uri, "text": "x".repeat(1_100_001)}]),
                _ if uri.starts_with("memo:") => json!([{"uri": uri, "text": uri}]),
                _ => return None,
            };
            json!({ "contents": contents })
        }
        "completion/complete" => {
            let owner = &params["context"]["arguments"]["owner"];
            let value = format!("{}-{}", params["argument"]["value"].as_str()?, owner);
            json!({"completion": {"values": [value.replace('"', "")]}})
        }
        "prompts/list" => json!({"prompts": [
            {"name": "review", "title": "Review code", "arguments": [
                {"name": "language", "required": true},
                {"name": "style", "description": "As you like"},
            ]},
            {"name": "talk"},
            {"name": "prefill"},
            {"name": "picture"},
            {"name": "gaps"},
            {"name": "gone"},
            {"name": "huge"},
        ]}),
        "prompts/get" => {
            let messages = match params["name"].as_str()? {
                "review" => json!([text("user", &format!("Review {}", params["arguments"]))]),
                "talk" => json!([
                    text("user", "Ping"),
                    text("assistant", "Pong"),
                    image(),
                    text("user", "Again"),
                ]),
                "prefill" => json!([text("user", "Count"), text("assistant", "One,")]),
                "gaps" => json!([text("user", "Look"), text("assistant", "Where?"), gone()]),
                "gone" => json!([gone()]),
                "huge" => json!([text("user", &"x".repeat(250_001))]),
                _ => json!([image()]),
            };
            json!({ "messages": messages })
        }
        "tools/call" => {
            let site = json!({"type": "resource_link", "uri": "https://a.b/", "name": "site"});
            let text = json!({"type": "resource",
                "resource": {"uri": "file:///in.txt", "text": "inside"}});
            let content = match params["arguments"]["kind"].as_str() {
                Some("site") => json!([site]),
                Some("text") => json!([text]),
                Some("image") => json!([{"type": "resource", "resource":
                    {"uri": "file:///in.png", "mimeType": "image/png", "blob": encoded_png()}}]),
                _ => json!([
                    {"type": "resource_link", "uri": "file:///notes.md", "name": "notes"},
                    site,
                    text,
                ]),
            };
            json!({ "content": content })
        }
        _ => return None,
    })
}

fn sheet(action: SheetAction) -> Action {
    Action::Sheet(action)
}

impl Fixture {
    async fn with_context() -> (Self, MockServer) {
        let server = mcp_server_with(&["find"], answer).await;
        let f = Self::with_servers(vec![http("Files", server.uri())]).await;
        f.accept_all();
        (f, server)
    }

    fn accept_all(&self) {
        *self.provider.unlisted.lock().unwrap() = Capabilities {
            images: true,
            tools: true,
            ..Capabilities::default()
        };
    }

    fn server(&self) -> parley_core::mcp::ServerId {
        self.app.settings().mcp_servers[0].id.clone()
    }

    /// The sheet with the resources of the server.
    async fn browse(&mut self) {
        self.press_button("Add context");
        if !matches!(&self.open().sheet, Some(Sheet::Context(c)) if c.server.is_some()) {
            self.press_button("Files (stopped)");
        }
        self.until(|f| f.finds("notes")).await;
    }

    async fn stored_chips(&mut self) {
        self.until(|f| f.open().sheet.is_none() && all_stored(&f.open().chips))
            .await;
    }

    fn press_and_send(&mut self, key: Named) {
        let (messages, _) = self.press(key, Modifiers::empty());
        self.send_all(messages);
    }

    fn clear_text(&mut self) {
        self.act(Action::Edit(text_editor::Action::SelectAll));
        self.act(Action::Edit(text_editor::Action::Edit(
            text_editor::Edit::Delete,
        )));
    }

    fn type_keys(&mut self, text: &str) {
        // As a user: one key after the other.
        for key in text.chars() {
            self.act(Action::Edit(text_editor::Action::Edit(
                text_editor::Edit::Insert(key),
            )));
        }
    }

    /// Runs the prompt without arguments up to its review.
    async fn review(&mut self, prompt: &str) {
        self.type_keys("/");
        let start = "Start Files to load prompts";
        if self.finds(start) {
            self.press_button(start);
        }
        self.until(|f| f.finds("files:talk")).await;
        self.press_button(&format!("files:{prompt}"));
        self.until(|f| matches!(f.open().sheet, Some(Sheet::Review(_))))
            .await;
    }

    /// Asks, and lets the model call the tool.
    async fn find(&mut self, arguments: Value) {
        self.ask("Hello").await;
        self.answer_calls(&[("files__find", arguments)]);
        self.until(|f| f.finds("Allow once")).await;
        self.answer_card("Allow once");
        self.requested().await;
        self.answer_text("Done.");
        self.answer_done();
        self.until(|f| *f.status() == MessageStatus::Complete).await;
    }

    fn rows(&self) -> Vec<String> {
        let menu = self.app.chat().menu(self.open()).unwrap_or_default();
        let rows = menu.rows.iter().map(|row| match row {
            Row::Prompt { prompt, .. } => prompt.name.clone(),
            Row::Start(server, _) => format!("start {}", server.name),
        });
        rows.collect()
    }
}

#[tokio::test]
async fn a_resource_is_attached_as_context() {
    let (mut f, _server) = Fixture::with_context().await;
    f.press_button("Add context");
    // It starts only when the user wants it.
    let id = f.server();
    let mcp = f.app.servers().mcp().clone();
    assert_eq!(mcp.status(&id), ServerStatus::Stopped);
    f.press_button("Files (stopped)");
    f.until(|f| f.finds("file:///notes.md · text/markdown · 7 B"))
        .await;
    assert!(f.finds("file:///logo.png · image/png"));
    assert!(f.finds("memo://{owner}/{repo}{?page}"));
    f.act(sheet(SheetAction::Filter("LOGO".into())));
    assert!(!f.finds("notes") && f.finds("logo"));
    f.act(sheet(SheetAction::Filter("OTES".into())));
    f.press_button("notes");
    f.stored_chips().await;
    // One for each of its contents.
    assert_eq!(f.chips(), ["notes.md", "more.txt"]);
    assert!(f.finds("Files · file:///notes.md"));

    f.press_button("notes.md");
    f.until(|f| f.finds("# Notes")).await;
    f.send(Message::Shortcut(f.window, Shortcut::Escape));
    assert!(f.open().preview.is_none());

    f.ask("Summarize").await;
    let request = f.request(0);
    let parts = &request.messages[0].parts;
    let wrapped =
        "<resource uri=\"file:///notes.md\" mime=\"text/markdown\">\n# Notes\n</resource>";
    assert_eq!(parts[0], Part::Text(wrapped.into()));
    assert_eq!(parts[2], Part::Text("Summarize".into()));
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    f.assert_stored().await;
    assert!(f.finds("Files · file:///notes.md"));

    // The name is gone with the server.
    let removed = format!("{} (removed) · file:///notes.md", id.as_str());
    let source = McpSource::McpResource {
        server_id: id,
        uri: "file:///notes.md".into(),
        mime_type: None,
    };
    assert_eq!(source_text(&source, &Settings::default()), removed);

    // It runs now.
    f.press_button("Add context");
    f.until(|f| f.finds("notes")).await;
}

#[tokio::test]
async fn images_and_long_texts() {
    let (mut f, _server) = Fixture::with_context().await;
    f.browse().await;
    f.press_button("logo");
    f.stored_chips().await;
    f.browse().await;
    f.press_button("big");
    f.stored_chips().await;
    assert_eq!(f.chips(), ["logo.png"]);
    let error = "big: The text has 1.2 MB; the limit is 1 MB.";
    assert_eq!(f.open().error.as_deref(), Some(error));
    f.accept(false, false);
    f.type_text("Look");
    f.act(Action::Send);
    f.until(|f| !f.is_busy()).await;
    let error = f.open().error.clone().unwrap();
    assert!(
        error.contains("does not accept images: logo.png"),
        "{error}"
    );
}

#[tokio::test]
async fn templates_are_filled_with_suggestions() {
    let (mut f, _server) = Fixture::with_context().await;
    f.browse().await;
    assert!(f.finds("broken"));
    assert!(f.click("broken").is_empty());
    f.press_button("memo");
    assert!(f.finds("owner (required)") && f.finds("page"));
    assert!(f.click("Attach").is_empty());
    f.act(sheet(SheetAction::Input(0, "rust-lang".into())));
    f.act(sheet(SheetAction::Input(1, "ca".into())));
    f.until(|f| f.finds("ca-rust-lang")).await;
    f.press_button("ca-rust-lang");
    assert!(!f.finds("ca-rust-lang-rust-lang"));
    f.press_button("Attach");
    f.stored_chips().await;
    assert_eq!(f.chips(), ["ca-rust-lang"]);
    assert!(f.finds("Files · memo://rust-lang/ca-rust-lang"));
}

#[tokio::test]
async fn servers_turned_off_have_no_context() {
    let (mut f, _server) = Fixture::with_context().await;
    let id = f.server();
    f.act(Action::Use(id, None, false));
    assert!(f.click("Add context").is_empty());
    f.type_keys("/");
    assert!(f.app.chat().menu(f.open()).is_none());
    f.act(sheet(SheetAction::PickRow(None)));
    f.requested().await;
    assert_eq!(f.texts(), ["/", ""]);
}

#[tokio::test]
async fn commands_are_confirmed_first() {
    let mut f = Fixture::with_servers(vec![local()]).await;
    f.press_button("Add context");
    f.press_button("Local (stopped)");
    f.until(Fixture::asks).await;
    f.clock.advance(TOO_EARLY);
    f.send(Message::Shortcut(f.window, Shortcut::Escape));
    assert!(!f.asks() && f.open().sheet.is_some());
    let failed = |f: &Fixture| match &f.open().sheet {
        Some(Sheet::Context(context)) => matches!(context.listed, Some(Err(_))),
        _ => false,
    };
    f.until(failed).await;
    f.send(Message::Shortcut(f.window, Shortcut::Escape));
    assert!(f.open().sheet.is_none());

    // From the menu.
    f.type_keys("/");
    assert_eq!(f.rows(), ["start Local"]);
    f.act(sheet(SheetAction::PickRow(None)));
    f.until(Fixture::asks).await;
}

#[tokio::test]
async fn resources_of_tool_results() {
    let (mut f, _server) = Fixture::with_context().await;
    f.find(json!({})).await;
    f.assert_stored().await;
    assert!(f.finds("site") && f.finds("Files · file:///in.txt"));
    let resources = {
        let (chat, open) = (f.app.chat(), f.open());
        let cards = chat.cards(open, 1, &chat.tools(open.id));
        cards[0].resources.to_vec()
    };
    assert_eq!(resources.len(), 3);
    assert_eq!(resources[2].embedded, Some(2));

    // The first is a link.
    f.press_button("Attach");
    f.stored_chips().await;
    assert_eq!(f.chips(), ["notes.md", "more.txt"]);
    f.press_button("Open");
    f.until(|f| f.finds("# Notes")).await;
    f.act(Action::ClosePreview);
    f.act(Action::ShowText("in".into(), "inside\u{202e}".into()));
    assert!(!f.finds("inside\u{202e}"));
    f.act(Action::ClosePreview);
}

#[tokio::test]
async fn embedded_resources_are_not_read_again() {
    for (kind, name) in [("text", "in.txt"), ("image", "in.png")] {
        let (mut f, server) = Fixture::with_context().await;
        f.find(json!({ "kind": kind })).await;
        f.press_button("Open");
        f.until(|f| match &f.open().preview.as_ref().unwrap().shown {
            Shown::Text(text) => text.contains("inside"),
            Shown::Image(_) => kind == "image",
            _ => false,
        })
        .await;
        f.act(Action::ClosePreview);
        f.press_button("Attach");
        f.stored_chips().await;
        assert_eq!(f.chips(), [name]);
        assert!(f.finds(&format!("Files · file:///{name}")));
        let requests = server.received_requests().await.unwrap();
        let is_read = |body: &[u8]| String::from_utf8_lossy(body).contains("resources/read");
        assert!(!requests.iter().any(|request| is_read(&request.body)));
    }
}

#[tokio::test]
async fn web_links_of_results_open_in_the_browser() {
    let (mut f, _server) = Fixture::with_context().await;
    f.find(json!({"kind": "site"})).await;
    // The card has just moved below the pointer.
    f.app.chat_mut().cards_moved();
    f.press_button("Open");
    assert_eq!(f.opener.opened.lock().unwrap()[..], [""; 0]);
    f.clock.advance(TOO_EARLY);
    f.press_button("Open");
    f.until(|f| *f.opener.opened.lock().unwrap() == ["https://a.b/"])
        .await;
    assert!(f.open().preview.is_none());
}

#[tokio::test]
async fn the_menu_lists_prompts() {
    let (mut f, _server) = Fixture::with_context().await;
    f.type_keys("/");
    assert_eq!(f.rows(), ["start Files"]);
    f.press_button("Start Files to load prompts");
    f.until(|f| f.rows().len() == 7).await;
    f.type_keys("rev");
    assert_eq!(f.rows(), ["review"]);
    assert!(f.finds("Review code") && f.finds("files:review"));

    f.press_and_send(Named::Escape);
    assert!(f.app.chat().menu(f.open()).is_none());
    assert_eq!(f.open().composer.text().trim_end(), "/rev");
    f.type_keys("x");
    assert_eq!(f.rows(), Vec::<String>::new());

    // Only in an empty field.
    f.clear_text();
    f.type_keys("/");
    f.until(|f| f.rows().len() == 7).await;
    f.press_and_send(Named::ArrowDown);
    f.act(sheet(SheetAction::StepMenu(Direction::Next)));
    f.act(sheet(SheetAction::StepMenu(Direction::Previous)));
    let menu = f.app.chat().menu(f.open()).unwrap();
    assert_eq!(menu.selected, 1);
    // A text that is no prompt's name is sent.
    f.type_keys("etc is full");
    f.press_and_send(Named::Enter);
    f.requested().await;
    assert_eq!(f.texts()[0], "/etc is full");
}

#[tokio::test]
async fn one_message_goes_into_the_composer() {
    let (mut f, _server) = Fixture::with_context().await;
    f.type_keys("/");
    f.press_button("Start Files to load prompts");
    f.until(|f| f.rows().len() == 7).await;
    f.press_button("files:review");
    assert!(!f.app.chat().has_unsent());
    assert!(f.open().composer.is_empty());
    assert!(f.finds("language (required)") && f.finds("As you like"));
    assert!(f.click("Run").is_empty());
    f.act(sheet(SheetAction::Input(0, "Rust".into())));
    // Updates wait for it, and for the review.
    assert!(f.app.chat().has_unsent());
    f.press_button("Run");
    f.until(|f| f.finds("Review {\"language\":\"Rust\"}")).await;
    assert!(f.open().composer.is_empty() && f.app.chat().has_unsent());
    f.press_button("Insert");
    assert!(f.open().sheet.is_none() && f.open().messages.is_empty());
    let text = f.open().composer.text();
    assert_eq!(text.trim_end(), "Review {\"language\":\"Rust\"}");

    f.clear_text();
    f.review("picture").await;
    f.press_button("Insert");
    assert_eq!(f.chips(), ["image"]);
    assert!(f.finds("Files · picture"));
}

#[tokio::test]
async fn a_conversation_is_inserted_and_answered() {
    let (mut f, _server) = Fixture::with_context().await;
    f.accept(false, false);
    f.review("talk").await;
    assert!(f.finds("Ping") && f.finds("Pong"));
    f.press_button("Insert messages");
    // The model does not take the image: nothing is lost.
    f.until(|f| f.open().sheet.is_some()).await;
    f.until(|f| f.finds("a-1 does not accept images: image."))
        .await;
    assert!(!f.is_busy());
    f.loaded().await;
    f.accept_all();
    f.press_button("Insert messages");
    f.requested().await;
    assert_eq!(f.texts(), ["Ping", "Pong", "", "Again", ""]);
    assert_eq!(f.request(0).messages.len(), 4);
    let first = f.open().messages[0].message.clone();
    let source = McpSource::McpPrompt {
        server_id: f.server(),
        name: "talk".into(),
    };
    let expected = MessagePart::Text {
        text: "Ping".into(),
        source: Some(source),
    };
    assert_eq!(first.parts, [expected]);
    f.answer_text("Hi");
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    f.assert_stored().await;
    f.until(|f| f.title() == Some("Ping")).await;
}

#[tokio::test]
async fn a_last_answer_is_not_answered() {
    let (mut f, _server) = Fixture::with_context().await;
    f.review("prefill").await;
    f.take_effects();
    f.press_button("Insert messages");
    f.until(|f| f.open().sheet.is_none()).await;
    assert_eq!(f.texts(), ["Count", "One,"]);
    assert!(!f.is_busy() && f.provider.sent.lock().unwrap().is_empty());
    assert!(f.effects.contains(&Effect::FocusComposer));
    f.assert_stored().await;
    f.until(|f| f.title() == Some("Count")).await;
}

#[tokio::test]
async fn messages_without_content_are_left_out() {
    let (mut f, _server) = Fixture::with_context().await;
    f.review("gaps").await;
    let Some(Sheet::Review(review)) = &f.open().sheet else {
        panic!("no review");
    };
    assert!(
        review.errors[0].starts_with("gone: "),
        "{:?}",
        review.errors
    );
    f.press_button("Insert messages");
    f.until(|f| f.open().sheet.is_none()).await;
    assert_eq!(f.texts(), ["Look", "Where?"]);

    // Nothing is left.
    for (prompt, expected) in [
        ("gone", "gone: "),
        ("huge", "The prompt has more than 250 KB of text."),
    ] {
        f.type_keys("/");
        f.until(|f| f.rows().len() == 7).await;
        // The menu would have to scroll.
        f.type_keys(prompt);
        f.press_button(&format!("files:{prompt}"));
        let error = |f: &Fixture| match &f.open().sheet {
            Some(Sheet::Prompt(prompt)) => prompt.form.error.clone(),
            _ => None,
        };
        f.until(|f| error(f).is_some()).await;
        assert!(error(&f).unwrap().starts_with(expected), "{:?}", error(&f));
        f.act(sheet(SheetAction::Close));
    }
}

#[tokio::test]
async fn texts_are_sent_while_prompts_load() {
    let (mut f, _server) = Fixture::with_context().await;
    f.type_keys("/");
    f.press_button("Start Files to load prompts");
    f.type_keys("etc");
    assert!(f.app.chat().menu(f.open()).is_some());
    f.type_keys(" is full");
    assert!(f.app.chat().menu(f.open()).is_none());
    f.press_and_send(Named::Enter);
    f.requested().await;
    assert_eq!(f.texts()[0], "/etc is full");
}

#[tokio::test]
async fn what_is_not_used_is_removed() {
    let (mut f, _server) = Fixture::with_context().await;
    for leave in [
        Message::Chat(sheet(SheetAction::Close)),
        Message::SessionOpened(None),
    ] {
        f.review("picture").await;
        f.take_effects();
        f.send(leave);
        let effects = f.take_effects();
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::Discard(ids) if ids.len() == 1)),
            "{effects:?}"
        );
    }
}
