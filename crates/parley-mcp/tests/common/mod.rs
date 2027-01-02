//! A server with tools, resources and prompts for each case.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, CompleteRequestParams, CompleteResult,
    CompletionInfo, ContentBlock, CustomRequest, DiscoverResult, ErrorCode, GetPromptRequestParams,
    GetPromptResponse, GetPromptResult, Implementation, InputRequiredResult, InputResponses,
    JsonObject, ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult,
    ListToolsResult, PaginatedRequestParams, ProgressNotificationParam, Prompt, PromptArgument,
    PromptMessage, PromptsCapability, ProtocolVersion, ReadResourceRequestParams,
    ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ResourceTemplate,
    ResourcesCapability, Role, ServerCapabilities, ServerConfig, ServerRequest, SubscriptionFilter,
    Tool, ToolAnnotations,
};
use rmcp::service::{PeerRequestOptions, RequestContext, SubscriptionContext};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};
use tokio::sync::Notify;

#[derive(Clone, Default)]
#[expect(clippy::struct_excessive_bools, reason = "flags of the command line")]
pub struct Echo {
    /// Only protocol versions before 2026-07-28.
    pub is_old: bool,
    /// It knows `server/discover` all the same.
    pub can_discover: bool,
    /// Each page of its resources has a next one.
    pub is_endless: bool,
    /// It does not tell of new resources and prompts, and its answers may be kept.
    pub is_silent: bool,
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

impl Echo {
    fn ttl_ms(&self) -> Option<u64> {
        self.is_silent.then_some(60_000)
    }
}

fn object(value: Value) -> Arc<JsonObject> {
    Arc::new(serde_json::from_value(value).expect("an object"))
}

#[expect(clippy::unused_async_trait_impl, reason = "reads better")]
impl ServerHandler for Echo {
    fn get_info(&self) -> ServerConfig {
        let mut capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .enable_resources()
            .enable_resources_list_changed()
            .enable_prompts()
            .enable_prompts_list_changed()
            .enable_completions()
            .build();
        if self.is_silent {
            capabilities.resources = Some(ResourcesCapability::default());
            capabilities.prompts = Some(PromptsCapability::default());
        }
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
                    let sink = context.sink();
                    let _ = sink.notify_tool_list_changed().await;
                    let _ = sink.notify_resource_list_changed().await;
                    let _ = sink.notify_prompt_list_changed().await;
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
            "ask", "links",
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
            "links" => {
                let link = Resource::new("file:///notes.md", "notes");
                let site = Resource::new("https://example.com/", "site");
                let embedded = ResourceContents::text("inside", "file:///inside.txt");
                let blocks = vec![
                    ContentBlock::ResourceLink(link),
                    ContentBlock::ResourceLink(site),
                    ContentBlock::resource(embedded),
                ];
                return Ok(CallToolResult::success(blocks).into());
            }
            "grow" => {
                self.state.has_grown.store(true, Ordering::SeqCst);
                self.state.grown.notify_waiters();
                if self.is_old {
                    let _ = context.peer.notify_tool_list_changed().await;
                    let _ = context.peer.notify_resource_list_changed().await;
                    let _ = context.peer.notify_prompt_list_changed().await;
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

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let mut resources = vec![
            Resource::new("file:///notes.md", "notes")
                .with_title("My notes")
                .with_mime_type("text/markdown")
                .with_size(7),
            Resource::new("file:///logo.png", "logo").with_mime_type("image/png"),
            Resource::new("file:///locked", "locked"),
        ];
        if self.state.has_grown.load(Ordering::SeqCst) {
            resources.push(Resource::new("file:///new", "new"));
        }
        let mut result = ListResourcesResult::with_all_items(resources);
        result.next_cursor = self.is_endless.then(|| "more".into());
        result.ttl_ms = self.ttl_ms();
        Ok(result)
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        let memo = ResourceTemplate::new("memo://{topic}/{page}", "memo");
        Ok(ListResourceTemplatesResult::with_all_items(vec![memo]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let uri = request.uri;
        let contents = match uri.as_str() {
            "file:///notes.md" => vec![
                ResourceContents::text("# Notes", &uri).with_mime_type("text/markdown"),
                ResourceContents::text("more", "file:///more.txt"),
            ],
            "file:///logo.png" => {
                vec![ResourceContents::blob(LOGO, &uri).with_mime_type("image/png")]
            }
            "file:///locked" => match unlocked(request.input_responses) {
                Ok(answer) => vec![ResourceContents::text(answer, &uri)],
                Err(asked) => return Ok((*asked).into()),
            },
            "memo://grown" => {
                let has_grown = self.state.has_grown.load(Ordering::SeqCst);
                vec![ResourceContents::text(has_grown.to_string(), &uri)]
            }
            _ if uri.starts_with("memo://") => vec![ResourceContents::text(&uri, &uri)],
            _ => return Err(ErrorData::resource_not_found("no such resource", None)),
        };
        let mut result = ReadResourceResult::new(contents);
        result.ttl_ms = self.ttl_ms();
        Ok(result.into())
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        let arguments = vec![
            PromptArgument::new("name").with_required(true),
            PromptArgument::new("tone").with_description("How to say it"),
        ];
        let plain = |name| Prompt::new(name, None::<String>, None);
        let mut prompts = vec![
            Prompt::new("greet", Some("Says hello"), Some(arguments)).with_title("Greeting"),
            plain("talk"),
            plain("prefill"),
            plain("picture"),
            plain("locked"),
        ];
        if self.state.has_grown.load(Ordering::SeqCst) {
            prompts.push(plain("new"));
        }
        Ok(ListPromptsResult::with_all_items(prompts))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        let user = |text: &str| PromptMessage::new_text(Role::User, text);
        let assistant = |text: &str| PromptMessage::new_text(Role::Assistant, text);
        let messages = match request.name.as_str() {
            "greet" => {
                let arguments = Value::Object(request.arguments.unwrap_or_default());
                vec![user(&format!("Greet {arguments}"))]
            }
            "talk" => vec![user("Ping"), assistant("Pong"), user("Again")],
            "prefill" => vec![user("Count"), assistant("One,")],
            "picture" => vec![PromptMessage::new(
                Role::User,
                ContentBlock::image(LOGO, "image/png"),
            )],
            "locked" => match unlocked(request.input_responses) {
                Ok(answer) => vec![user(&answer)],
                Err(asked) => return Ok((*asked).into()),
            },
            _ => return Err(ErrorData::invalid_params("unknown prompt", None)),
        };
        Ok(GetPromptResult::new(messages).into())
    }

    /// The values tell what was asked.
    async fn complete(
        &self,
        request: CompleteRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CompleteResult, ErrorData> {
        let earlier = request.context.and_then(|context| context.arguments);
        let mut earlier: Vec<_> = earlier.unwrap_or_default().into_iter().collect();
        earlier.sort();
        let earlier = earlier
            .into_iter()
            .map(|(name, value)| format!(" {name}={value}"));
        let earlier: String = earlier.collect();
        let argument = request.argument;
        let values = vec![
            format!("{}1", argument.value),
            format!(
                "{}:{}{earlier}",
                request.r#ref.reference_type(),
                argument.name
            ),
        ];
        let values = CompletionInfo::with_all_values(values);
        let values = values.map_err(|error| ErrorData::internal_error(error, None))?;
        Ok(CompleteResult::new(values))
    }
}

/// A PNG with one pixel.
const LOGO: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// The answer of the client, or what to ask it.
fn unlocked(answers: Option<InputResponses>) -> Result<String, Box<InputRequiredResult>> {
    if let Some(answers) = answers {
        return Ok(json!(answers["key"]).to_string());
    }
    let schema = json!({"type": "object", "properties": {"code": {"type": "string"}}});
    let params = json!({"mode": "form", "message": "Code?", "requestedSchema": schema});
    let asked = json!({"key": {"method": "elicitation/create", "params": params}});
    let asked = serde_json::from_value(asked).expect("a known request");
    Err(InputRequiredResult::new(Some(asked), None).into())
}
