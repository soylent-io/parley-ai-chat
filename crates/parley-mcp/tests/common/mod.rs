//! A server with tools for each case.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, CustomRequest,
    DiscoverResult, ErrorCode, Implementation, InputRequiredResult, JsonObject, ListToolsResult,
    PaginatedRequestParams, ProgressNotificationParam, ProtocolVersion, ServerCapabilities,
    ServerConfig, ServerRequest, SubscriptionFilter, Tool, ToolAnnotations,
};
use rmcp::service::{PeerRequestOptions, RequestContext, SubscriptionContext};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};
use tokio::sync::Notify;

#[derive(Clone, Default)]
pub struct Echo {
    /// Only protocol versions before 2026-07-28.
    pub is_old: bool,
    /// It knows `server/discover` all the same.
    pub can_discover: bool,
    pub state: Arc<State>,
}

#[derive(Default)]
pub struct State {
    has_grown: AtomicBool,
    grown: Notify,
}

/// Sends the client the request in `arguments` and returns its answer. `endless`: asks
/// again and again. `give_up`: takes the request back after `ms`.
async fn ask(
    is_old: bool,
    request: CallToolRequestParams,
    context: &RequestContext<RoleServer>,
) -> Result<CallToolResponse, ErrorData> {
    let arguments = Value::Object(request.arguments.unwrap_or_default());
    let answer = if is_old {
        let method = arguments["method"].as_str().unwrap_or_default();
        let params = arguments.get("params").cloned();
        let asked = ServerRequest::CustomRequest(CustomRequest::new(method, params));
        let options = PeerRequestOptions::no_options();
        let asked = context.peer.send_cancellable_request(asked, options).await;
        let asked = asked.map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        if arguments["give_up"] == true {
            let pause = Duration::from_millis(arguments["ms"].as_u64().unwrap_or_default());
            tokio::time::sleep(pause).await;
            let _ = asked.cancel(None).await;
            "gave up".into()
        } else {
            match asked.await_response().await {
                Ok(answer) => json!(answer).to_string(),
                Err(error) => error.to_string(),
            }
        }
    } else {
        let is_asked = request.request_state.as_deref() == Some("asked");
        let answer = request.input_responses.filter(|_| is_asked);
        match answer {
            Some(answers) if arguments["endless"] != true => json!(answers["it"]).to_string(),
            _ => {
                let asked = json!({"it": arguments});
                let asked = serde_json::from_value(asked).expect("a known request");
                let asked = InputRequiredResult::new(Some(asked), Some("asked".into()));
                return Ok(asked.into());
            }
        }
    };
    Ok(CallToolResult::success(vec![ContentBlock::text(answer)]).into())
}

fn object(value: Value) -> Arc<JsonObject> {
    Arc::new(serde_json::from_value(value).expect("an object"))
}

#[expect(clippy::unused_async_trait_impl, reason = "reads better")]
impl ServerHandler for Echo {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .build();
        ServerConfig::new(capabilities).with_server_info(Implementation::new("echo", "1.2"))
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        if self.is_old {
            vec![ProtocolVersion::V_2025_06_18, ProtocolVersion::V_2025_11_25].into()
        } else {
            vec![ProtocolVersion::V_2025_11_25, ProtocolVersion::V_2026_07_28].into()
        }
    }

    fn accepted_subscription_filter(
        &self,
        requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        Some(requested.supported_by(&self.get_info().capabilities))
    }

    async fn discover(
        &self,
        _context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        if self.is_old && !self.can_discover {
            return Err(ErrorData::new(
                ErrorCode::METHOD_NOT_FOUND,
                "unknown method",
                None,
            ));
        }
        let versions = self.supported_protocol_versions().into_owned();
        Ok(DiscoverResult::from_server_info(versions, self.get_info()))
    }

    async fn listen(&self, context: SubscriptionContext) -> Result<(), ErrorData> {
        loop {
            tokio::select! {
                () = context.cancelled() => return Ok(()),
                () = self.state.grown.notified() => {
                    let _ = context.sink().notify_tool_list_changed().await;
                }
            }
        }
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let names = [
            "echo", "fail", "refuse", "sleep", "progress", "image", "grow", "exit", "env", "child",
            "ask",
        ];
        let mut tools: Vec<Tool> = names
            .into_iter()
            .map(|name| Tool::new(name, format!("Runs {name}"), object(json!({}))))
            .collect();
        tools[0].annotations = Some(ToolAnnotations::new().read_only(true));
        if self.state.has_grown.load(Ordering::SeqCst) {
            tools.push(Tool::new("new", "", object(json!({"type": "object"}))));
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if request.name == "ask" {
            return ask(self.is_old, request, &context).await;
        }
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        let number = |name: &str| arguments[name].as_u64().unwrap_or_default();
        let text = |name: &str| arguments[name].as_str().unwrap_or_default().to_owned();
        let pause = Duration::from_millis(number("ms"));
        let answer = match request.name.as_ref() {
            "echo" => text("text"),
            "fail" => {
                let text = vec![ContentBlock::text("it failed")];
                return Ok(CallToolResult::error(text).into());
            }
            "refuse" => return Err(ErrorData::invalid_params("bad arguments", None)),
            "sleep" => {
                tokio::select! {
                    () = context.ct.cancelled() => eprintln!("cancelled"),
                    () = tokio::time::sleep(pause) => {}
                }
                "slept".into()
            }
            "progress" => {
                let token = context.meta.get_progress_token();
                for step in 1..=u32::try_from(number("steps")).unwrap_or_default() {
                    tokio::time::sleep(pause).await;
                    if let Some(token) = token.clone() {
                        let progress = ProgressNotificationParam::new(token, f64::from(step));
                        let _ = context.peer.notify_progress(progress).await;
                    }
                }
                "done".into()
            }
            "image" => {
                let image = ContentBlock::image("iVBORw==", "image/png");
                return Ok(CallToolResult::success(vec![image]).into());
            }
            "grow" => {
                self.state.has_grown.store(true, Ordering::SeqCst);
                self.state.grown.notify_waiters();
                if self.is_old {
                    let _ = context.peer.notify_tool_list_changed().await;
                }
                "grown".into()
            }
            "exit" => {
                eprintln!("goodbye");
                std::process::exit(3);
            }
            "env" => std::env::var(text("name")).unwrap_or_default(),
            "child" => {
                // Stays when its parent ends.
                let program = std::env::current_exe().expect("a path");
                let mut command = std::process::Command::new(program);
                let child = command
                    .arg("--linger")
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
                child.expect("a child").id().to_string()
            }
            _ => return Err(ErrorData::invalid_params("unknown tool", None)),
        };
        Ok(CallToolResult::success(vec![ContentBlock::text(answer)]).into())
    }
}
