use std::time::Duration;

use futures::stream::{BoxStream, SelectAll};
use iced_test::runtime::{Action, task, window as runtime_window};
use iced_test::simulator;
use parley_core::clock::FakeClock;
use parley_core::mcp::{McpTool, StartPolicy};
use parley_core::settings::SettingsStore;
use parley_mcp::ServerStatus;
use parley_platform::dialogs::FakeFileDialog;
use parley_platform::secrets::{MemorySecretStore, SecretError, SecretStore};

use super::form::Kind;
use super::*;
use crate::app;
use crate::chat::TOO_EARLY;
use crate::models::Models;
use crate::testing::mcp_server;
use crate::ui::settings::servers::view;

/// The section with its settings; effects run while the test waits.
struct Harness {
    servers: Servers,
    settings: Settings,
    models: Models,
    secrets: Arc<MemorySecretStore>,
    dialogs: Arc<FakeFileDialog>,
    clock: Arc<FakeClock>,
    running: SelectAll<BoxStream<'static, Action<Message>>>,
    store: Store,
    _dir: tempfile::TempDir,
}

impl Harness {
    fn new() -> Self {
        Self::with(MemorySecretStore::default())
    }

    fn with(secrets: MemorySecretStore) -> Self {
        let secrets = Arc::new(secrets);
        let mut services = Services::in_memory_with(secrets.clone());
        let dialogs = Arc::new(FakeFileDialog::default());
        services.dialogs = dialogs.clone();
        let clock = Arc::new(FakeClock::default());
        let settings = Settings::default();
        let dir = tempfile::tempdir().unwrap();
        let mut harness = Self {
            servers: Servers::new(services, clock.clone(), &settings),
            settings,
            models: Models::new(clock.clone(), || jiff::tz::TimeZone::UTC),
            secrets,
            dialogs,
            clock,
            running: SelectAll::new(),
            store: Store::open(dir.path()).unwrap(),
            _dir: dir,
        };
        harness.run(vec![Effect::Launch]);
        harness
    }

    fn send(&mut self, message: Message) {
        let (effects, _) = self.servers.update(message, &mut self.settings);
        self.run(effects);
    }

    fn run(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            let window = Some(window::Id::unique());
            let task = self.servers.perform(effect, Some(&self.store), window);
            self.running.extend(task::into_stream(task));
        }
    }

    async fn until(&mut self, condition: impl Fn(&Self) -> bool) {
        let start = std::time::Instant::now();
        while !condition(self) {
            assert!(start.elapsed().as_secs() < 10, "the condition never holds");
            let next = tokio::time::timeout(Duration::from_millis(20), self.running.next());
            match next.await {
                Ok(Some(Action::Output(message))) => self.send(message),
                Ok(Some(Action::Window(runtime_window::Action::Run(_, run)))) => {
                    run(&window::Headless);
                }
                _ => {}
            }
        }
    }

    fn form(&mut self, message: FormMessage) {
        self.send(Message::Form(message));
    }

    /// Fills in the form and saves it.
    async fn add(&mut self, name: &str, kind: Kind, target: &str, rows: &[(&str, &str)]) {
        self.send(Message::Add);
        self.form(FormMessage::Name(name.into()));
        self.form(FormMessage::Kind(kind));
        self.form(match kind {
            Kind::Stdio => FormMessage::Command(Redacted::new(target.into())),
            Kind::Http => FormMessage::Url(target.into()),
        });
        for (index, (name, value)) in rows.iter().enumerate() {
            self.form(FormMessage::AddRow);
            self.form(FormMessage::RowName(index, (*name).into()));
            self.type_value(index, value);
        }
        self.save().await;
    }

    fn type_value(&mut self, index: usize, value: &str) {
        self.form(FormMessage::RowValue(index, Redacted::new(value.into())));
    }

    async fn save(&mut self) {
        self.form(FormMessage::Save);
        self.until(|h| h.opened_form().is_none_or(|form| !form.is_saving))
            .await;
    }

    fn opened_form(&self) -> Option<&Form> {
        match &self.servers.page {
            Page::Form(form) => Some(form),
            _ => None,
        }
    }

    fn form_error(&self) -> Option<&str> {
        self.opened_form()?.error.as_deref()
    }

    fn import(&mut self, message: ImportMessage) {
        self.send(Message::ImportPage(message));
    }

    fn paste(&mut self, text: &str) {
        let paste = iced::widget::text_editor::Edit::Paste(Arc::new(text.to_owned()));
        let action = iced::widget::text_editor::Action::Edit(paste);
        self.import(ImportMessage::Edit(Redacted::new(action)));
    }

    fn server(&self, index: usize) -> &McpServer {
        &self.settings.mcp_servers[index]
    }

    fn stored(&self, index: usize) -> Option<String> {
        let item = self.secrets.get(&self.server(index).id.account()).unwrap();
        item.map(Redacted::into_inner)
    }

    fn finds(&self, text: &str) -> bool {
        simulator(view(&self.servers, &self.settings, &self.models))
            .find(text)
            .is_ok()
    }

    fn click(&mut self, text: &str) {
        let mut ui = simulator(view(&self.servers, &self.settings, &self.models));
        ui.click(text).unwrap();
        let messages: Vec<_> = ui.into_messages().collect();
        for message in messages {
            let app::Message::Servers(message) = message else {
                panic!("{message:?}");
            };
            self.send(message);
        }
    }

    fn answer(&mut self, run: bool) {
        self.clock.advance(TOO_EARLY);
        self.send(Message::Answer(run));
    }

    async fn result(&mut self) -> Result<String, String> {
        let id = self.server(0).id.clone();
        self.until(|h| h.servers.check_result(&id).is_some()).await;
        self.servers.check_result(&id).unwrap().clone()
    }
}

#[tokio::test]
async fn a_local_server_is_added() {
    let mut h = Harness::new();
    let command = "npx -y @modelcontextprotocol/server-filesystem ~/Documents";
    h.add("Files", Kind::Stdio, command, &[("MODE", "fast")])
        .await;
    assert!(matches!(h.servers.page, Page::List));
    let Transport::Stdio {
        command: program,
        args,
        env,
        ..
    } = &h.server(0).transport
    else {
        panic!("{:?}", h.settings);
    };
    assert_eq!((program.as_str(), args.len()), ("npx", 3));
    assert_eq!(env[0].value.as_deref(), Some("fast"));
    assert!(h.server(0).needs_confirmation());
    assert!(h.finds("Files") && h.finds("Local · Stopped"));
    if cfg!(unix) {
        assert!(h.finds("npx -y @modelcontextprotocol/server-filesystem ~/Documents"));
    }
    assert_eq!(h.stored(0), None);
    // Nothing waits for it.
    assert!(h.servers.question().is_none());
}

#[tokio::test]
async fn secrets_are_only_in_the_keychain() {
    let mut h = Harness::new();
    let header = ("Authorization", "Bearer abc");
    h.add("Remote", Kind::Http, "https://a.b/mcp", &[header])
        .await;
    assert_eq!(
        h.stored(0).as_deref(),
        Some(r#"{"Authorization":"Bearer abc"}"#)
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.toml");
    SettingsStore::new(file.clone()).save(&h.settings).unwrap();
    let text = std::fs::read_to_string(file).unwrap();
    assert!(
        text.contains("Authorization") && !text.contains("abc"),
        "{text}"
    );

    // Unchanged without typing them again.
    let id = h.server(0).id.clone();
    h.send(Message::Edit(id.clone()));
    assert!(
        h.finds("Stored; type to replace it") || h.opened_form().unwrap().rows()[0].is_stored()
    );
    h.form(FormMessage::Name("Other".into()));
    h.save().await;
    assert_eq!(h.server(0).name, "Other");
    assert!(h.stored(0).unwrap().contains("abc"));

    // Renamed, with another one.
    h.send(Message::Edit(id.clone()));
    h.form(FormMessage::RowName(0, "X-Key".into()));
    h.form(FormMessage::AddRow);
    h.form(FormMessage::RowName(1, "X-Other".into()));
    h.save().await;
    assert_eq!(h.form_error(), Some("Enter a value for X-Other."));
    h.type_value(1, "2");
    h.save().await;
    let expected = r#"{"X-Key":"Bearer abc","X-Other":"2"}"#;
    assert_eq!(h.stored(0).as_deref(), Some(expected));

    // Replaced and removed.
    h.send(Message::Edit(id.clone()));
    h.type_value(0, "1");
    h.form(FormMessage::RemoveRow(1));
    h.save().await;
    assert_eq!(h.stored(0).as_deref(), Some(r#"{"X-Key":"1"}"#));
    h.send(Message::Edit(id));
    h.form(FormMessage::RemoveRow(0));
    h.save().await;
    assert_eq!(h.stored(0), None);
}

#[tokio::test]
async fn variables_that_look_secret_are_secrets() {
    let mut h = Harness::new();
    let rows = [("GITHUB_TOKEN", "ghp"), ("PORT", "80")];
    h.add("Git", Kind::Stdio, "x", &rows).await;
    assert_eq!(h.server(0).secret_names(), ["GITHUB_TOKEN"]);
    // The user knows better.
    h.send(Message::Edit(h.server(0).id.clone()));
    h.form(FormMessage::RowSecret(0, false));
    assert_eq!(h.opened_form().unwrap().rows()[0].value.expose(), "");
    h.type_value(0, "public");
    h.form(FormMessage::RowSecret(1, true));
    h.save().await;
    assert_eq!(h.server(0).secret_names(), ["PORT"]);
    assert_eq!(h.stored(0).as_deref(), Some(r#"{"PORT":"80"}"#));
}

#[tokio::test]
async fn incomplete_forms_are_not_saved() {
    let mut h = Harness::new();
    h.add("A", Kind::Stdio, "x", &[]).await;
    for (name, kind, target, rows, expected) in [
        (" ", Kind::Stdio, "x", &[][..], "Enter a name."),
        (
            "A",
            Kind::Stdio,
            "x",
            &[],
            "There is already a server named A.",
        ),
        ("B", Kind::Stdio, " ", &[], "Enter a command."),
        ("B", Kind::Stdio, "x 'y", &[], "A quote is not closed."),
        (
            "B",
            Kind::Http,
            "a.b",
            &[],
            "The URL must begin with http:// or https://.",
        ),
        (
            "B",
            Kind::Stdio,
            "x",
            &[("A=B", "1")],
            "“A=B” is not a valid name of a variable.",
        ),
        (
            "B",
            Kind::Http,
            "http://x",
            &[("A B", "1")],
            "“A B” is not a valid name of a header.",
        ),
        (
            "B",
            Kind::Http,
            "http://x",
            &[("A", "1"), ("a", "2")],
            "There are two headers named a.",
        ),
        (
            "B",
            Kind::Stdio,
            "x",
            &[("", "1")],
            "Enter a name for each variable.",
        ),
    ] {
        h.add(name, kind, target, rows).await;
        assert_eq!(h.form_error(), Some(expected));
        assert!(h.finds(expected));
    }
    h.add("B", Kind::Stdio, "x", &[("A=B", "1")]).await;
    h.form(FormMessage::RemoveRow(0));
    h.form(FormMessage::Timeout("0".into()));
    h.save().await;
    let error = "Enter a time limit of 1 to 1800 seconds.";
    assert_eq!(h.form_error(), Some(error));
    h.form(FormMessage::Cancel);
    assert_eq!(h.settings.mcp_servers.len(), 1);
}

#[tokio::test]
async fn nothing_changes_if_the_keychain_fails() {
    let mut h = Harness::with(MemorySecretStore::failing(SecretError::Unavailable(
        "locked".into(),
    )));
    let row = ("KEY", "1");
    h.add("A", Kind::Stdio, "x", &[row]).await;
    assert!(h.form_error().is_some());
    assert_eq!(h.settings.mcp_servers, []);

    h.add("A", Kind::Stdio, "x", &[]).await;
    let before = h.settings.clone();
    h.send(Message::Edit(h.server(0).id.clone()));
    h.form(FormMessage::Command(Redacted::new("y".into())));
    h.form(FormMessage::AddRow);
    h.form(FormMessage::RowName(0, "KEY".into()));
    h.type_value(0, "1");
    h.save().await;
    assert!(h.form_error().is_some());
    assert_eq!(h.settings, before);

    h.send(Message::Import);
    h.paste(r#"{"a": {"command": "x", "env": {"KEY": "1"}}, "b": {"command": "x"}}"#);
    h.import(ImportMessage::Preview);
    h.import(ImportMessage::Add);
    h.until(|h| h.servers.error.is_some()).await;
    let names: Vec<_> = h.settings.mcp_servers.iter().map(|s| &s.name).collect();
    assert_eq!(names, ["A", "b"]);
}

#[tokio::test]
async fn a_removed_server_leaves_nothing() {
    let mut h = Harness::new();
    h.add("Git", Kind::Stdio, "x", &[("KEY", "1")]).await;
    let id = h.server(0).id.clone();
    let cache = ToolCache::default();
    h.store.save_tool_cache(id.clone(), cache).await.unwrap();
    h.click("Remove…");
    assert!(h.finds("Remove this server and its secrets?"));
    h.click("Keep");
    h.click("Remove…");
    h.click("Remove");
    assert_eq!(h.settings.mcp_servers, []);
    let secrets = h.secrets.clone();
    h.until(|_| secrets.get(&id.account()).unwrap().is_none())
        .await;
    for _ in 0..100 {
        h.until(|_| true).await;
        if h.store.tool_caches().await.unwrap().is_empty() {
            return;
        }
        let _ = tokio::time::timeout(Duration::from_millis(20), h.running.next()).await;
    }
    panic!("the tools are still stored");
}

#[tokio::test]
async fn a_command_runs_only_after_the_user_confirmed_it() {
    let mut h = Harness::new();
    let command = "parley-no-such-command --all";
    h.add(
        "Git",
        Kind::Stdio,
        command,
        &[("KEY", "1"), ("NODE_OPTIONS", "--require x")],
    )
    .await;
    h.click("Test connection");
    h.until(|h| h.servers.question().is_some()).await;
    let question = h.servers.question().unwrap();
    assert!(question.in_settings);
    assert!(h.finds("Waiting for you to confirm the command…"));
    let mut ui = simulator(crate::ui::question::view(h.servers.question().unwrap()));
    for shown in [
        "Run the command of “Git”?",
        command,
        "With the environment variables",
        "KEY (secret)\nNODE_OPTIONS=--require x",
    ] {
        assert!(ui.find(shown).is_ok(), "{shown}");
    }
    drop(ui);

    // The click was for what was there before.
    h.send(Message::Answer(true));
    assert!(h.servers.question().is_some());
    h.answer(false);
    assert!(h.servers.question().is_none());
    assert_eq!(h.result().await, Err("Server not approved".into()));
    assert!(h.server(0).needs_confirmation());

    h.click("Test connection");
    h.until(|h| h.servers.question().is_some()).await;
    h.answer(true);
    assert!(!h.server(0).needs_confirmation());
    let error = h.result().await.unwrap_err();
    assert!(
        error.contains("not found") && error.contains("Searched in"),
        "{error}"
    );

    // Another command is asked again.
    h.send(Message::Edit(h.server(0).id.clone()));
    h.form(FormMessage::Command(Redacted::new("other".into())));
    h.save().await;
    assert!(h.server(0).needs_confirmation());
}

#[tokio::test]
async fn keys_answer_only_once_a_button_was_chosen() {
    let mut h = Harness::new();
    h.add("Git", Kind::Stdio, "x", &[]).await;
    h.click("Test connection");
    h.until(|h| h.servers.question().is_some()).await;
    assert!(h.servers.on_key(DialogKey::Press).is_none());
    assert!(h.servers.on_key(DialogKey::Switch).is_none());
    let answer = h.servers.on_key(DialogKey::Press);
    assert!(matches!(answer, Some(Message::Answer(false))));
    h.servers.on_key(DialogKey::Switch);
    let answer = h.servers.on_key(DialogKey::Press);
    assert!(matches!(answer, Some(Message::Answer(true))));

    // Nobody would see the result.
    h.servers.settings_closed();
    h.until(|h| h.servers.question().is_none()).await;
    assert!(!h.servers.is_checking(&h.server(0).id));
}

#[tokio::test]
async fn a_test_lists_the_tools() {
    let http = mcp_server(&["read", "write", "find"]).await;
    let mut h = Harness::new();
    h.add("Files", Kind::Http, &http.uri(), &[]).await;
    h.click("▸ Tools");
    assert!(h.finds("Test the connection to see its tools."));
    h.click("Test connection");
    assert_eq!(h.result().await, Ok("fake 1.2 · 3 tools".into()));
    assert!(h.finds("Connected: fake 1.2 · 3 tools"));
    assert!(h.finds("HTTP · Stopped · 3 tools"));
    assert!(h.finds("read") && h.finds("find"));

    h.click("read");
    assert!(!h.server(0).is_tool_enabled("read"));
    h.click("Allow all");
    let server = h.server(0);
    assert_eq!(
        server.approval("find", &server.identity()),
        Approval::AlwaysAllow
    );
    h.click("Ask for all");
    assert_eq!(
        h.server(0).approval("find", &h.server(0).identity()),
        Approval::Ask
    );

    h.click("Restart");
    let id = h.server(0).id.clone();
    h.until(|h| h.servers.mcp().status(&id) == ServerStatus::Running)
        .await;
    h.click("Files");
    assert!(!h.server(0).enabled);
    assert_eq!(h.servers.mcp().status(&id), ServerStatus::Stopped);
    assert!(h.finds("HTTP · Turned off · 3 tools"));
    let stored = h.store.tool_caches().await.unwrap();
    assert_eq!(stored[0].1.tools.len(), 3);
}

#[tokio::test]
async fn a_failed_server_shows_why() {
    let mut h = Harness::new();
    h.add("Files", Kind::Http, "http://127.0.0.1:1", &[]).await;
    h.click("Test connection");
    let error = h.result().await.unwrap_err();
    assert!(h.finds(&error), "{error}");
    h.click("▸ Log");
    assert!(h.finds("The server wrote nothing."));
}

/// The program of the tests; it ends at once as it does not know the argument.
#[tokio::test]
async fn a_later_failure_replaces_the_result_of_a_test() {
    let mut h = Harness::new();
    let program = std::env::current_exe().unwrap();
    let command = format!("\"{}\" --no-such-option", program.display());
    h.add("Files", Kind::Stdio, &command, &[]).await;
    let id = h.server(0).id.clone();
    let check = Check {
        number: 0,
        work: None,
        result: Some(Ok("old result".into())),
    };
    h.servers.checks.insert(id.clone(), check);
    assert!(h.finds("Connected: old result"));
    let identity = h.server(0).identity();
    h.settings.mcp_servers[0].approved_command = Some(identity);
    h.servers.mcp().configure(&h.settings.mcp_servers);
    assert!(h.servers.mcp().test(&id).await.is_err());
    assert!(!h.finds("Connected: old result"));
    assert!(h.finds("The server stopped while it was starting"));
    let output = h.servers.mcp().output(&id);
    let last = output[output.len().saturating_sub(5)..].join("\n");
    assert!(last.contains("no-such-option") && h.finds(&last), "{last}");
}

#[tokio::test]
async fn servers_are_imported_without_running() {
    let json = r#"{"mcpServers": {
        "git": {"command": "docker", "env": {"GITHUB_TOKEN": "ghp"}},
        "old": {"type": "sse", "url": "https://a.b"},
        "remote": {"url": "https://a.b/mcp"},
        "unwanted": {"command": "x"}
    }}"#;
    let mut h = Harness::new();
    h.click("Import…");
    h.paste("{");
    h.click("Continue");
    assert!(h.finds("This is not valid JSON (line 1, column 1)."));

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.json");
    std::fs::write(&file, json).unwrap();
    *h.dialogs.files.lock().unwrap() = vec![file];
    h.click("Choose a file…");
    h.until(|h| matches!(&h.servers.page, Page::Import(i) if i.entries.is_some()))
        .await;
    assert!(h.finds("Skipped: legacy SSE transport not supported"));
    assert!(h.finds("Kept in the keychain: GITHUB_TOKEN"));
    h.click("unwanted");
    h.click("Add the selected");
    h.until(|h| matches!(h.servers.page, Page::List)).await;
    let names: Vec<_> = h.settings.mcp_servers.iter().map(|s| &s.name).collect();
    assert_eq!(names, ["git", "remote"]);
    assert_eq!(h.stored(0).as_deref(), Some(r#"{"GITHUB_TOKEN":"ghp"}"#));
    assert!(h.servers.question().is_none());
    for server in &h.settings.mcp_servers {
        let status = h.servers.mcp().status(&server.id);
        assert_eq!(status, ServerStatus::Stopped);
    }
}

#[tokio::test]
async fn servers_start_with_the_app_if_the_user_wants() {
    let http = mcp_server(&["read"]).await;
    let mut server = McpServer::new(
        "Files",
        Transport::Http {
            url: http.uri(),
            headers: vec![],
        },
    );
    server.start = StartPolicy::AtLaunch;
    let settings = Settings {
        mcp_servers: vec![server.clone()],
        ..Settings::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let mut servers = Servers::new(
        Services::in_memory(),
        Arc::new(FakeClock::default()),
        &settings,
    );
    let launched = servers.perform(Effect::Launch, Some(&store), None);
    let mut launched = task::into_stream(launched).unwrap();
    let found = async {
        while let Some(action) = launched.next().await {
            if let Action::Output(Message::Registry(Event::Tools(id, _))) = action {
                return id;
            }
        }
        panic!("it did not start");
    };
    let found = tokio::time::timeout(Duration::from_secs(10), found).await;
    assert_eq!(found.unwrap(), server.id);
}

#[test]
fn late_reports_of_the_registry_are_ignored() {
    let transport = Transport::Http {
        url: "http://a".into(),
        headers: vec![],
    };
    let server = McpServer::new("A", transport);
    let mut settings = Settings {
        mcp_servers: vec![server.clone()],
        ..Settings::default()
    };
    let approval = |identity: String| Event::Approval {
        server: server.id.clone(),
        identity,
        tool: "x".into(),
        approval: Approval::AlwaysAllow,
    };
    Servers::on_event(approval("other".into()), &mut settings);
    assert_eq!(
        settings.mcp_servers[0].approval("x", &settings.mcp_servers[0].identity()),
        Approval::Ask
    );
    Servers::on_event(approval(server.identity()), &mut settings);
    assert_eq!(
        settings.mcp_servers[0].approval("x", &settings.mcp_servers[0].identity()),
        Approval::AlwaysAllow
    );

    let tools = |id: &ServerId| Event::Tools(id.clone(), Arc::default());
    let known = Servers::on_event(tools(&server.id), &mut settings);
    assert!(matches!(known[..], [Effect::SaveTools(..)]));
    assert_eq!(Servers::on_event(tools(&"gone".into()), &mut settings), []);
}

#[test]
fn messages_do_not_show_secrets() {
    let secret = || Redacted::new("s3cret".to_owned());
    let paste = iced::widget::text_editor::Edit::Paste(Arc::new("s3cret".into()));
    let paste = iced::widget::text_editor::Action::Edit(paste);
    let typed = SecretChange {
        typed: Secrets::from_json(r#"{"A": "s3cret"}"#),
        kept: vec![],
    };
    let texts = [
        format!("{:?}", FormMessage::RowValue(0, secret())),
        format!("{:?}", FormMessage::Command(secret())),
        format!("{:?}", ImportMessage::Edit(Redacted::new(paste))),
        format!("{:?}", ImportMessage::FileRead(Ok(Some(secret())))),
        format!("{:?}", Effect::ChangeSecrets(1, "a".into(), typed)),
    ];
    for text in texts {
        assert!(!text.contains("s3cret"), "{text}");
    }
}

#[test]
fn what_servers_say_cannot_pretend_something_else() {
    let cache = ToolCache {
        server_name: "a\u{202e}b".into(),
        tools: vec![McpTool {
            name: "x".into(),
            description: String::new(),
            input_schema: serde_json::json!({}),
            read_only: None,
            destructive: None,
        }],
        ..ToolCache::default()
    };
    assert_eq!(found(&cache), "a\\u{202e}b · 1 tool");
}

#[tokio::test]
async fn what_a_server_may_ask_for() {
    use parley_core::endpoint::{Endpoint, PresetId, Protocol};
    use parley_core::mcp::SamplingModel;
    let mut h = Harness::new();
    h.settings.endpoints.push(Endpoint {
        id: "a".into(),
        name: "A".into(),
        protocol: Protocol::Ollama,
        preset: PresetId::Ollama,
        base_url: "http://localhost:11434".into(),
        default_model: Some("m".into()),
        needs_key: false,
    });
    h.add("Files", Kind::Stdio, "x", &[]).await;
    assert_eq!(h.server(0).sampling, SamplingPolicy::Ask);
    assert!(h.server(0).elicitation);
    let id = h.server(0).id.clone();

    h.send(Message::Edit(id.clone()));
    h.click("May ask you for input (forms and web pages)");
    h.form(FormMessage::SamplingEndpoint(Some("a".into())));
    h.form(FormMessage::SamplingModel(String::new()));
    for (tokens, model, error) in [
        ("0", "m", "Enter how many tokens"),
        ("many", "m", "Enter how many tokens"),
        ("500", " ", "Choose a model"),
    ] {
        h.form(FormMessage::MaxTokens(tokens.into()));
        h.form(FormMessage::SamplingModel(model.into()));
        h.save().await;
        assert!(h.form_error().unwrap().starts_with(error), "{error}");
    }
    // Its default model.
    h.form(FormMessage::SamplingEndpoint(None));
    h.form(FormMessage::SamplingEndpoint(Some("a".into())));
    h.save().await;
    let server = h.server(0);
    assert!(!server.elicitation);
    assert_eq!(server.sampling_max_tokens, 500);
    let fixed = SamplingModel::Fixed {
        endpoint_id: "a".into(),
        model: "m".into(),
    };
    assert_eq!(server.sampling_model, fixed);

    h.send(Message::AllowSampling(id.clone()));
    assert_eq!(h.server(0).sampling, SamplingPolicy::AlwaysAllow);
    h.send(Message::Edit(id));
    assert!(h.finds("The server uses the model without asking, and you pay for it."));
    h.form(FormMessage::Sampling(SamplingPolicy::Off));
    assert!(!h.finds("Max tokens of a reply"));
    // Nobody sees what is wrong here.
    h.form(FormMessage::MaxTokens(String::new()));
    h.form(FormMessage::SamplingModel(String::new()));
    h.save().await;
    assert_eq!(h.server(0).sampling, SamplingPolicy::Off);
}
