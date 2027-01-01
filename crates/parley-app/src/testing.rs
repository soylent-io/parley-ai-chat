//! Helpers for the tests of several modules.

use std::time::Duration;

use iced::advanced::renderer::Headless;
use iced::advanced::shell;
use iced::futures::StreamExt;
use iced::{Event, Task, mouse, window};
use iced_test::runtime::user_interface::{Cache, UserInterface};
use iced_test::runtime::{Action, task};
use serde_json::{Value, json};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use crate::app::{App, Message};

/// High enough for all sections of the Settings window.
pub const SETTINGS_SIZE: iced::Size = iced::Size::new(680.0, 2000.0);

/// Draws without a window.
pub async fn renderer() -> iced::Renderer {
    let settings = iced::advanced::renderer::Settings::default();
    let renderer = <iced::Renderer as Headless>::new(settings, Some("vello-cpu"));
    renderer.await.unwrap()
}

/// The first message of the task and when it came.
pub async fn first_message<T: Send + 'static>(task: Task<T>) -> (T, Duration) {
    let start = tokio::time::Instant::now();
    match task::into_stream(task).unwrap().next().await {
        Some(Action::Output(message)) => (message, start.elapsed()),
        _ => panic!("no message"),
    }
}

/// An MCP server of the 2025-11-25 protocol with these tools. Each answers with its
/// name and arguments.
pub async fn mcp_server(tools: &'static [&'static str]) -> MockServer {
    mcp_server_with(tools, |_, _| None).await
}

/// [`mcp_server`] that also has resources and prompts: `answer` gets the method and its
/// parameters first.
pub async fn mcp_server_with(
    tools: &'static [&'static str],
    answer_first: fn(&str, &Value) -> Option<Value>,
) -> MockServer {
    let server = MockServer::start().await;
    let answer = move |request: &Request| {
        let Ok(request) = request.body_json::<Value>() else {
            return ResponseTemplate::new(405);
        };
        let Some(id) = request.get("id") else {
            return ResponseTemplate::new(202);
        };
        let params = &request["params"];
        let method = request["method"].as_str().unwrap_or_default();
        let result = match method {
            _ if let Some(result) = answer_first(method, params) => result,
            "initialize" => json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fake", "version": "1.2"},
            }),
            "tools/list" => {
                let tools = tools.iter().map(|name| {
                    json!({"name": name, "description": "A tool", "inputSchema": {"type": "object"}})
                });
                json!({"tools": tools.collect::<Vec<_>>()})
            }
            "tools/call" => {
                let text = format!("{} {}", params["name"], params["arguments"]);
                json!({"content": [{"type": "text", "text": text}]})
            }
            _ => {
                let error = json!({"code": -32601, "message": "unknown method"});
                let error = json!({"jsonrpc": "2.0", "id": id, "error": error});
                return ResponseTemplate::new(200).set_body_json(error);
            }
        };
        let answer = json!({"jsonrpc": "2.0", "id": id, "result": result});
        ResponseTemplate::new(200).set_body_json(answer)
    };
    Mock::given(any()).respond_with(answer).mount(&server).await;
    server
}

/// An MCP server of the 2026-07-28 protocol with the tool and the prompt "ask", which ask
/// for this first. The tool answers with what it got.
pub async fn asking_server(asked: Value) -> MockServer {
    let server = MockServer::start().await;
    let answer = move |request: &Request| {
        let Ok(request) = request.body_json::<Value>() else {
            return ResponseTemplate::new(405);
        };
        let result = match request["method"].as_str().unwrap_or_default() {
            "server/discover" => json!({
                "resultType": "complete",
                "supportedVersions": ["2026-07-28"],
                "capabilities": {"tools": {}, "prompts": {}},
                "serverInfo": {"name": "fake", "version": "1"},
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            "tools/list" => json!({
                "resultType": "complete",
                "tools": [{"name": "ask", "inputSchema": {"type": "object"}}],
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            "prompts/list" => json!({
                "resultType": "complete",
                "prompts": [{"name": "ask"}],
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            "tools/call" | "prompts/get" => match &request["params"]["inputResponses"] {
                Value::Null => json!({
                    "resultType": "input_required",
                    "inputRequests": {"it": asked},
                }),
                answers => json!({
                    "resultType": "complete",
                    "content": [{"type": "text", "text": answers["it"].to_string()}],
                }),
            },
            _ => return ResponseTemplate::new(202),
        };
        let answer = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
        ResponseTemplate::new(200).set_body_json(answer)
    };
    Mock::given(any()).respond_with(answer).mount(&server).await;
    server
}

/// Between two frames of a [`Screen`].
const FRAME: Duration = Duration::from_millis(16);

/// Unlike the simulator, keeps the state of the widgets from view to view.
pub struct Screen {
    /// Of the last frame. Not the real time, which depends on the load.
    now: std::time::Instant,
    renderer: iced::Renderer,
    cache: Cache,
}

impl Screen {
    pub async fn new() -> Self {
        Self {
            now: std::time::Instant::now(),
            renderer: renderer().await,
            cache: Cache::default(),
        }
    }

    /// Draws the app, runs the operation and sends the events.
    pub fn show(
        &mut self,
        app: &App,
        window: window::Id,
        operation: Option<&mut dyn iced::advanced::widget::Operation>,
        cursor: mouse::Cursor,
        events: impl IntoIterator<Item = Event>,
    ) -> Vec<Message> {
        let mut ui = UserInterface::build(
            app.view(window),
            crate::geometry::DEFAULT_SIZE,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        if let Some(operation) = operation {
            ui.operate(&self.renderer, operation);
        }
        self.now += FRAME;
        let redraw = window::Event::RedrawRequested(self.now);
        let events: Vec<_> = std::iter::once(Event::Window(redraw))
            .chain(events)
            .collect();
        let mut messages = shell::Bus::new();
        let _ = ui.update(
            &window::Headless,
            &shell::Waker::noop(),
            &events,
            cursor,
            &mut self.renderer,
            &mut messages,
        );
        self.cache = ui.into_cache();
        messages.drain().map(|(message, _)| message).collect()
    }
}
