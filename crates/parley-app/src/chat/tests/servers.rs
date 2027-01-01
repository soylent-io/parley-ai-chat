//! MCP servers in a chat.

use parley_core::mcp::{McpServer, Transport};
use parley_mcp::ServerStatus;
use serde_json::{Value, json};

use super::*;
use crate::servers;
use crate::shortcut::Shortcut;
use crate::testing::mcp_server;

fn capable() -> Capabilities {
    Capabilities {
        tools: true,
        ..Capabilities::default()
    }
}

impl Fixture {
    pub async fn with_servers(servers: Vec<McpServer>) -> Self {
        let mut settings = with_endpoints(&["a"]);
        settings.mcp_servers = servers;
        let secrets = Arc::new(MemorySecretStore::default());
        let mut f = Self::with_registry(settings, secrets, true, async |_| {}).await;
        *f.provider.unlisted.lock().unwrap() = capable();
        f.new_chat().await;
        f
    }

    pub fn call(&self, name: &str, input: Value) {
        self.answer_calls(&[(name, input)]);
    }

    pub fn asks(&self) -> bool {
        self.finds("Run the command of “Local”?")
    }
}

pub fn http(name: &str, url: String) -> McpServer {
    let transport = Transport::Http {
        url,
        headers: vec![],
    };
    McpServer::new(name, transport)
}

pub fn local() -> McpServer {
    let transport = Transport::Stdio {
        command: "parley-no-such-command".into(),
        args: vec![],
        cwd: None,
        env: vec![],
    };
    McpServer::new("Local", transport)
}

#[tokio::test]
async fn a_turn_uses_the_tools_of_a_server() {
    let server = mcp_server(&["find", "files.read"]).await;
    let files = http("Files", server.uri());
    let mut f = Fixture::with_servers(vec![files.clone()]).await;
    // Its tools are not known yet: it starts first.
    f.ask("Hello").await;
    let request = f.request(0);
    let names: Vec<_> = request.tools.iter().map(|tool| &tool.name).collect();
    assert_eq!(names, ["files__find", "files__files_read"]);
    f.call("files__files_read", json!({"path": "x"}));
    f.until(|f| f.finds("Always allow for this tool")).await;
    assert!(f.finds("Files · files.read"));
    f.clock.advance(TOO_EARLY);
    f.press_button("Always allow for this tool");
    f.requested().await;
    let sent = f.request(1);
    let sent = format!("{:?}", sent.messages.last().unwrap());
    assert!(sent.contains("files.read"), "{sent}");
    f.answer_text("Done.");
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    let saved = &f.app.settings().mcp_servers[0];
    let saved = saved.approval("files.read", &saved.identity());
    assert_eq!(saved, parley_core::tools::Approval::AlwaysAllow);

    // Dock mode: nothing stops with the window.
    let mcp = f.app.servers().mcp().clone();
    assert_eq!(mcp.status(&files.id), ServerStatus::Running);
    f.send(Message::WindowClosed(f.window));
    assert_eq!(mcp.status(&files.id), ServerStatus::Running);
}

#[tokio::test]
async fn the_command_question_covers_the_window() {
    let mut f = Fixture::with_servers(vec![local()]).await;
    f.type_text("Hello");
    f.act(Action::Send);
    f.until(Fixture::asks).await;
    // Nothing else reacts.
    f.act(Action::Stop);
    assert!(f.is_busy());
    // Too early.
    f.send(Message::Shortcut(f.window, Shortcut::Escape));
    assert!(f.asks());
    f.clock.advance(TOO_EARLY);
    f.send(Message::Shortcut(f.window, Shortcut::Escape));
    assert!(!f.asks());
    f.requested().await;
    assert_eq!(f.request(0).tools, []);
    f.answer_text("Hi.");
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    // It was refused, so it is not asked with each message.
    f.ask("Again").await;
    assert!(!f.asks());
}

#[tokio::test]
async fn run_saves_the_confirmation() {
    let mut f = Fixture::with_servers(vec![local()]).await;
    f.type_text("Hello");
    f.act(Action::Send);
    f.until(Fixture::asks).await;
    f.clock.advance(TOO_EARLY);
    f.press_button("Run");
    assert!(!f.app.settings().mcp_servers[0].needs_confirmation());
    f.requested().await;
    let status = f
        .app
        .servers()
        .mcp()
        .status(&f.app.settings().mcp_servers[0].id);
    assert!(matches!(status, ServerStatus::Failed(_)), "{status:?}");
}

/// Another dialog is open when the question comes.
#[tokio::test]
async fn the_question_waits_for_another_dialog() {
    let mut f = Fixture::with_servers(vec![local()]).await;
    f.type_text("Hello");
    f.act(Action::Send);
    let session = f.open().id;
    f.send(Message::Sidebar(sidebar::Action::Delete(session)));
    let app = f.app.servers().mcp().clone();
    f.until(|_| !app.pending().is_empty()).await;
    f.until(|f| f.app.servers().question().is_some()).await;
    assert!(!f.asks());
    f.clock.advance(TOO_EARLY);
    f.send(Message::DialogChoice(Choice::Cancel));
    assert!(f.asks());
    // It is new to the user.
    f.press_button("Run");
    assert!(f.asks());
    f.clock.advance(TOO_EARLY);
    f.press_button("Cancel");
    assert!(!f.asks());
}

#[tokio::test]
async fn the_tools_panel() {
    let server = mcp_server(&["find", "list"]).await;
    let files = http("Files", server.uri());
    let mut off = local();
    off.enabled = false;
    let mut f = Fixture::with_servers(vec![files.clone(), off]).await;
    f.act(Action::TogglePanel(Panel::Tools));
    assert!(f.finds("This chat uses 0 tools."));
    assert!(f.finds("Turned off"));
    f.ask("Hello").await;
    f.answer_text("Hi.");
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    assert!(f.finds("This chat uses 2 tools.") && f.finds("Running"));
    f.press_button("▸ 2 tools");
    f.press_button("list");
    assert!(f.finds("This chat uses 1 tool."));
    f.ask("Again").await;
    assert_eq!(f.request(1).tools.len(), 1);
    f.answer_text("Hi.");
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    f.press_button("Files");
    assert!(f.finds("This chat uses 0 tools."));
    f.ask("And again").await;
    assert_eq!(f.request(2).tools, []);
    // Other chats are as before.
    f.new_chat().await;
    assert!(f.finds("This chat uses 2 tools."));
}

/// What servers report must not keep the buttons of a card from working.
#[tokio::test]
async fn reports_of_servers_do_not_block_cards() {
    let server = mcp_server(&["find"]).await;
    let mut f = Fixture::with_servers(vec![http("Files", server.uri())]).await;
    f.ask("Hello").await;
    f.call("files__find", json!({}));
    f.until(|f| f.finds("Allow once")).await;
    f.clock.advance(TOO_EARLY);
    let changed = || Message::Servers(servers::Message::Registry(parley_mcp::Event::Changed));
    f.send(changed());
    f.press_button("Allow once");
    f.requested().await;

    f.call("files__find", json!({}));
    f.until(|f| f.finds("Allow once")).await;
    f.act(Action::TogglePanel(Panel::Tools));
    f.clock.advance(TOO_EARLY);
    // The panel may be another height now.
    f.send(changed());
    f.press_button("Allow once");
    assert!(f.finds("Allow once"));
    f.clock.advance(TOO_EARLY);
    f.press_button("Allow once");
    f.requested().await;
}
