//! Configured MCP servers (`[[mcp_servers]]` in `settings.toml`) and what is known
//! of their tools. Running them is for `parley-mcp`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::endpoint::EndpointId;
use crate::settings::{Settings, lenient, lenient_on};
use crate::tools::Approval;

/// Identifies a server; also part of its account name in the keychain.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ServerId(String);

impl ServerId {
    /// A new random id.
    pub fn random() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Of the item with its secrets.
    pub fn account(&self) -> String {
        format!("mcp:{self}")
    }

    /// Of the item with the tokens of its sign-in.
    pub fn sign_in_account(&self) -> String {
        format!("mcp-oauth:{self}")
    }
}

impl From<&str> for ServerId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

impl fmt::Display for ServerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One server, without its secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServer {
    pub id: ServerId,
    pub name: String,
    #[serde(default = "on", deserialize_with = "lenient_on")]
    pub enabled: bool,
    #[serde(default, deserialize_with = "lenient")]
    pub start: StartPolicy,
    /// For chats that do not say otherwise.
    #[serde(default = "on", deserialize_with = "lenient_on")]
    pub enabled_in_new_chats: bool,
    /// How long a call may take without progress.
    #[serde(default = "default_timeout")]
    pub timeout_s: u32,
    /// The [`Self::identity`] the user confirmed. Nothing runs without it.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub approved_command: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub sampling: SamplingPolicy,
    /// For one sampling request.
    #[serde(
        default = "default_sampling_max_tokens",
        deserialize_with = "lenient_max_tokens"
    )]
    pub sampling_max_tokens: u32,
    /// It may ask the user for input.
    #[serde(default = "on", deserialize_with = "lenient_on")]
    pub elicitation: bool,
    pub transport: Transport,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "SamplingModel::is_auto"
    )]
    pub sampling_model: SamplingModel,
    /// By the server's names; those missing have the default.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub tools: BTreeMap<String, ToolSetting>,
}

fn on() -> bool {
    true
}

fn default_timeout() -> u32 {
    McpServer::DEFAULT_TIMEOUT_S
}

fn default_sampling_max_tokens() -> u32 {
    McpServer::DEFAULT_SAMPLING_MAX_TOKENS
}

fn lenient_max_tokens<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let tokens = lenient::<_, Option<u32>>(d)?.filter(|tokens| *tokens > 0);
    Ok(tokens.unwrap_or_else(default_sampling_max_tokens))
}

/// Whether the server may ask a model for a reply, which costs the user money.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SamplingPolicy {
    Off,
    /// The user sees each request and its reply.
    #[default]
    Ask,
    AlwaysAllow,
}

impl SamplingPolicy {
    pub const ALL: [Self; 3] = [Self::Off, Self::Ask, Self::AlwaysAllow];
}

impl fmt::Display for SamplingPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Off => "Off",
            Self::Ask => "Ask",
            Self::AlwaysAllow => "Always allow",
        })
    }
}

/// The model for sampling requests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SamplingModel {
    /// By the hints of the request, unless it is always allowed, and the chat.
    #[default]
    Auto,
    Fixed {
        endpoint_id: EndpointId,
        model: String,
    },
}

impl SamplingModel {
    fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartPolicy {
    #[default]
    OnFirstUse,
    AtLaunch,
}

impl StartPolicy {
    pub const ALL: [Self; 2] = [Self::OnFirstUse, Self::AtLaunch];
}

impl fmt::Display for StartPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OnFirstUse => "On first use",
            Self::AtLaunch => "When Parley starts",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Transport {
    /// A child process.
    Stdio {
        command: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        env: Vec<EnvVar>,
    },
    /// Streamable HTTP.
    Http {
        url: String,
        /// Names; the values are secrets.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        headers: Vec<String>,
        /// For the sign-in; only without headers.
        #[serde(
            default,
            deserialize_with = "lenient",
            skip_serializing_if = "OAuthClient::is_default"
        )]
        client: OAuthClient,
    },
}

/// What the user entered for signing in with OAuth. Most servers need none of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OAuthClient {
    /// Of a client registered by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// It is kept with the secrets, as [`Self::SECRET`].
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_secret: bool,
    /// To ask for instead of those the server names; separated by spaces.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scopes: Option<String>,
}

impl OAuthClient {
    pub const SECRET: &str = "client_secret";

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    pub name: String,
    /// `None`: it is a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl EnvVar {
    /// Where the server's command is searched first, unless that is a secret.
    pub fn search_path(&self) -> Option<&str> {
        let is_path =
            self.name == "PATH" || (cfg!(windows) && self.name.eq_ignore_ascii_case("PATH"));
        self.value.as_deref().filter(|_| is_path)
    }
}

/// What the user chose for a tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSetting {
    #[serde(default = "on", deserialize_with = "lenient_on")]
    pub enabled: bool,
    /// The [`McpServer::identity`] for which it runs without asking.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub always_allowed: Option<String>,
}

impl Default for ToolSetting {
    fn default() -> Self {
        Self {
            enabled: true,
            always_allowed: None,
        }
    }
}

/// What a server may ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offers {
    pub sampling: bool,
    pub elicitation: bool,
}

impl McpServer {
    pub const DEFAULT_TIMEOUT_S: u32 = 120;
    pub const DEFAULT_SAMPLING_MAX_TOKENS: u32 = 4096;
    /// However much progress it reports.
    pub const MAX_CALL_TIME: Duration = Duration::from_mins(30);

    /// With the defaults.
    pub fn new(name: impl Into<String>, transport: Transport) -> Self {
        Self {
            id: ServerId::random(),
            name: name.into(),
            enabled: true,
            start: StartPolicy::default(),
            enabled_in_new_chats: true,
            timeout_s: Self::DEFAULT_TIMEOUT_S,
            approved_command: None,
            sampling: SamplingPolicy::default(),
            sampling_max_tokens: Self::DEFAULT_SAMPLING_MAX_TOKENS,
            elicitation: true,
            transport,
            sampling_model: SamplingModel::default(),
            tools: BTreeMap::new(),
        }
    }

    /// The server is told of it when it is connected.
    pub fn offers(&self) -> Offers {
        Offers {
            sampling: self.sampling != SamplingPolicy::Off,
            elicitation: self.elicitation,
        }
    }

    /// Changes with everything that decides which program answers, but not with the
    /// values of headers and of variables other than `PATH`, nor with the sign-in.
    pub fn identity(&self) -> String {
        let parts = match &self.transport {
            Transport::Stdio {
                command,
                args,
                cwd,
                env,
            } => serde_json::json!([
                "stdio",
                command,
                args,
                cwd.as_ref().map(|cwd| cwd.to_string_lossy()),
                sorted(env.iter().map(|var| match var.search_path() {
                    // Not the name of another variable: those have no `=`.
                    Some(path) => format!("{}={path}", var.name),
                    None => var.name.clone(),
                })),
            ]),
            Transport::Http { url, headers, .. } => {
                serde_json::json!(["http", url, sorted(headers)])
            }
        };
        hex(&parts.to_string())
    }

    /// Its command must be confirmed before it runs.
    pub fn needs_confirmation(&self) -> bool {
        matches!(self.transport, Transport::Stdio { .. })
            && self.approved_command != Some(self.identity())
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_s.max(1).into()).min(Self::MAX_CALL_TIME)
    }

    pub fn is_tool_enabled(&self, tool: &str) -> bool {
        self.tools.get(tool).is_none_or(|setting| setting.enabled)
    }

    /// `identity`: [`Self::identity`], as it takes a while to compute.
    pub fn approval(&self, tool: &str, identity: &str) -> Approval {
        let allowed = self.tools.get(tool).and_then(|t| t.always_allowed.as_ref());
        if allowed.is_some_and(|allowed| allowed == identity) {
            Approval::AlwaysAllow
        } else {
            Approval::Ask
        }
    }

    pub fn set_approval(&mut self, tool: &str, approval: Approval) {
        let allowed = (approval == Approval::AlwaysAllow).then(|| self.identity());
        self.change_tool(tool, |setting| setting.always_allowed = allowed);
    }

    pub fn enable_tool(&mut self, tool: &str, enabled: bool) {
        self.change_tool(tool, |setting| setting.enabled = enabled);
    }

    /// Keeps only what differs from the default.
    fn change_tool(&mut self, tool: &str, change: impl FnOnce(&mut ToolSetting)) {
        let mut setting = self.tools.remove(tool).unwrap_or_default();
        change(&mut setting);
        if setting != ToolSetting::default() {
            self.tools.insert(tool.to_owned(), setting);
        }
    }

    /// The names of the variables or headers whose values are secrets.
    pub fn secret_names(&self) -> Vec<&str> {
        match &self.transport {
            Transport::Stdio { env, .. } => {
                let secret = env.iter().filter(|var| var.value.is_none());
                secret.map(|var| var.name.as_str()).collect()
            }
            Transport::Http {
                headers, client, ..
            } => {
                let secret = client.has_secret.then_some(OAuthClient::SECRET);
                headers.iter().map(String::as_str).chain(secret).collect()
            }
        }
    }

    /// Where the user can sign in to it: its URL.
    pub fn sign_in_url(&self) -> Option<&str> {
        self.sign_in_client().map(|(url, _)| url)
    }

    /// The same, with what the user entered for it.
    pub fn sign_in_client(&self) -> Option<(&str, &OAuthClient)> {
        match &self.transport {
            Transport::Http {
                url,
                headers,
                client,
            } if headers.is_empty() => Some((url, client)),
            _ => None,
        }
    }
}

fn sorted<T: Ord>(names: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut names: Vec<_> = names.into_iter().collect();
    names.sort_unstable();
    names
}

/// SHA-256 as hex.
pub fn hex(text: &str) -> String {
    use fmt::Write as _;
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

impl Settings {
    pub fn mcp_server(&self, id: &ServerId) -> Option<&McpServer> {
        self.mcp_servers.iter().find(|server| server.id == *id)
    }

    pub fn mcp_server_mut(&mut self, id: &ServerId) -> Option<&mut McpServer> {
        self.mcp_servers.iter_mut().find(|server| server.id == *id)
    }
}

/// What a chat uses besides the defaults. Not copies of them, so a server that is
/// added later can be used in older chats.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolOverrides {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    servers: BTreeMap<ServerId, bool>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    tools: BTreeMap<ServerId, BTreeMap<String, bool>>,
}

impl ToolOverrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether the chat uses this server, if it is enabled at all.
    pub fn uses(&self, server: &McpServer) -> bool {
        let chosen = self.servers.get(&server.id);
        chosen.copied().unwrap_or(server.enabled_in_new_chats)
    }

    /// Whether the chat uses this tool while it uses the server.
    pub fn uses_tool(&self, server: &McpServer, tool: &str) -> bool {
        let chosen = self.tools.get(&server.id).and_then(|tools| tools.get(tool));
        chosen
            .copied()
            .unwrap_or_else(|| server.is_tool_enabled(tool))
    }

    /// Nothing is kept for what the default is anyway.
    pub fn set_server(&mut self, server: &McpServer, used: bool) {
        if used == server.enabled_in_new_chats {
            self.servers.remove(&server.id);
        } else {
            self.servers.insert(server.id.clone(), used);
        }
    }

    pub fn set_tool(&mut self, server: &McpServer, tool: &str, used: bool) {
        let tools = self.tools.entry(server.id.clone()).or_default();
        if used == server.is_tool_enabled(tool) {
            tools.remove(tool);
        } else {
            tools.insert(tool.to_owned(), used);
        }
        if tools.is_empty() {
            self.tools.remove(&server.id);
        }
    }
}

/// A tool as its server describes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpTool {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub input_schema: Value,
    /// The server says so; only shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destructive: Option<bool>,
}

/// The tools a server offered when it last ran.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolCache {
    /// Of the server that listed them ([`McpServer::identity`]).
    pub identity: String,
    /// What the server calls itself.
    #[serde(default)]
    pub server_name: String,
    #[serde(default)]
    pub server_version: String,
    pub tools: Vec<McpTool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stdio(command: &str, args: &[&str]) -> McpServer {
        let transport = Transport::Stdio {
            command: command.into(),
            args: args.iter().map(|&arg| arg.into()).collect(),
            cwd: None,
            env: vec![],
        };
        McpServer {
            id: "s".into(),
            ..McpServer::new("Files", transport)
        }
    }

    fn with_env(vars: &[(&str, Option<&str>)]) -> McpServer {
        let mut server = stdio("npx", &["-y", "files"]);
        if let Transport::Stdio { env, .. } = &mut server.transport {
            *env = vars
                .iter()
                .map(|(name, value)| EnvVar {
                    name: (*name).into(),
                    value: value.map(str::to_owned),
                })
                .collect();
        }
        server
    }

    fn http(url: &str, headers: &[&str]) -> McpServer {
        let transport = Transport::Http {
            url: url.into(),
            headers: headers.iter().map(|&name| name.into()).collect(),
            client: OAuthClient::default(),
        };
        McpServer::new("Remote", transport)
    }

    fn with_client(url: &str) -> McpServer {
        let transport = Transport::Http {
            url: url.into(),
            headers: vec![],
            client: OAuthClient {
                id: Some("parley-1".into()),
                has_secret: true,
                scopes: Some("read write".into()),
            },
        };
        McpServer::new("Remote", transport)
    }

    #[test]
    fn the_sign_in_is_not_part_of_the_identity() {
        let (plain, client) = (http("https://a", &[]), with_client("https://a"));
        assert_eq!(plain.identity(), client.identity());
        assert_eq!(client.secret_names(), [OAuthClient::SECRET]);
        assert_eq!(client.sign_in_url(), Some("https://a"));
        assert_eq!(http("https://a", &["X"]).sign_in_url(), None);
        assert_eq!(stdio("npx", &[]).sign_in_url(), None);
    }

    #[test]
    fn identity_follows_the_program_not_the_values() {
        let base = with_env(&[("A", Some("1")), ("B", None)]);
        let same = with_env(&[("B", None), ("A", Some("2"))]);
        assert_eq!(base.identity(), same.identity());
        let renamed = McpServer {
            name: "Other".into(),
            ..base.clone()
        };
        assert_eq!(base.identity(), renamed.identity());

        let mut moved = base.clone();
        if let Transport::Stdio { cwd, .. } = &mut moved.transport {
            *cwd = Some("/tmp".into());
        }
        let others = [
            moved,
            with_env(&[("A", Some("1"))]),
            // The command is searched there.
            with_env(&[("PATH", Some("/a"))]),
            with_env(&[("PATH", Some("/b"))]),
            with_env(&[("PATH", None)]),
            stdio("npx", &["-y", "files"]),
            stdio("npx", &["-y files"]),
            stdio("uvx", &["-y", "files"]),
            http("https://a", &[]),
            http("https://b", &[]),
            http("https://a", &["X"]),
        ];
        let mut identities: Vec<_> = others.iter().map(McpServer::identity).collect();
        identities.push(base.identity());
        identities.sort();
        identities.dedup();
        assert_eq!(identities.len(), others.len() + 1);
    }

    #[test]
    fn a_changed_command_ends_confirmation_and_approvals() {
        let mut server = stdio("npx", &["files"]);
        assert!(server.needs_confirmation());
        server.approved_command = Some(server.identity());
        server.set_approval("read", Approval::AlwaysAllow);
        assert!(!server.needs_confirmation());
        assert_eq!(
            server.approval("read", &server.identity()),
            Approval::AlwaysAllow
        );
        assert_eq!(server.approval("write", &server.identity()), Approval::Ask);

        server.transport = stdio("npx", &["files", "/"]).transport;
        assert!(server.needs_confirmation());
        assert_eq!(server.approval("read", &server.identity()), Approval::Ask);

        assert!(!http("https://a", &[]).needs_confirmation());
    }

    #[test]
    fn only_changed_tools_are_kept() {
        let mut server = stdio("npx", &[]);
        server.enable_tool("a", false);
        server.set_approval("a", Approval::AlwaysAllow);
        server.set_approval("b", Approval::Ask);
        assert_eq!(server.tools.len(), 1);
        assert!(!server.is_tool_enabled("a"));
        server.enable_tool("a", true);
        server.set_approval("a", Approval::Ask);
        assert_eq!(server.tools, BTreeMap::new());
    }

    #[test]
    fn overrides_come_before_the_defaults() {
        let mut server = stdio("npx", &[]);
        server.enable_tool("off", false);
        let mut chat = ToolOverrides::default();
        assert!(chat.uses(&server) && chat.uses_tool(&server, "on"));
        assert!(!chat.uses_tool(&server, "off"));
        chat.set_server(&server, false);
        chat.set_tool(&server, "off", true);
        chat.set_tool(&server, "on", false);
        assert!(!chat.uses(&server) && !chat.uses_tool(&server, "on"));
        assert!(chat.uses_tool(&server, "off"));
        let json = serde_json::to_string(&chat).unwrap();
        assert_eq!(serde_json::from_str::<ToolOverrides>(&json).unwrap(), chat);
        // Back to the defaults.
        chat.set_server(&server, true);
        chat.set_tool(&server, "off", false);
        chat.set_tool(&server, "on", true);
        assert!(chat.is_empty());
    }

    #[test]
    fn servers_round_trip_without_their_secrets() {
        let mut server = with_env(&[("TOKEN", None), ("MODE", Some("fast"))]);
        server.set_approval("read.file", Approval::AlwaysAllow);
        server.sampling = SamplingPolicy::AlwaysAllow;
        server.sampling_max_tokens = 100;
        server.sampling_model = SamplingModel::Fixed {
            endpoint_id: "e".into(),
            model: "m".into(),
        };
        server.elicitation = false;
        assert_eq!(server.secret_names(), ["TOKEN"]);
        let settings = Settings {
            mcp_servers: vec![
                server,
                http("https://a/mcp", &["Authorization"]),
                with_client("https://b/mcp"),
            ],
            ..Settings::default()
        };
        let text = toml::to_string_pretty(&settings).unwrap();
        assert!(text.contains("[[mcp_servers]]"), "{text}");
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
    }

    #[test]
    fn missing_and_odd_values_take_the_defaults() {
        let text = r#"
            [[mcp_servers]]
            id = "a"
            name = "A"
            start = "sometimes"
            sampling = "maybe"
            sampling_max_tokens = 0
            elicitation = 3
            transport = { type = "http", url = "https://a" }
            sampling_model = { type = "fixed" }
            [[mcp_servers]]
            id = "b"
            name = "From a newer version"
            transport = { type = "pigeon" }
        "#;
        let settings: Settings = toml::from_str(text).unwrap();
        let expected = McpServer {
            id: "a".into(),
            ..http("https://a", &[])
        };
        let expected = McpServer {
            name: "A".into(),
            ..expected
        };
        assert_eq!(settings.mcp_servers, [expected]);
    }
}
