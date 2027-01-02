//! The form for adding or editing one MCP server.

use std::collections::BTreeMap;

use parley_core::Redacted;
use parley_core::endpoint::EndpointId;
use parley_core::mcp::{
    EnvVar, McpServer, OAuthClient, SamplingModel, SamplingPolicy, ServerId, StartPolicy, Transport,
};
use parley_core::os::Os;
use parley_core::settings::Settings;
use parley_mcp::{Secrets, check, command_line, looks_secret};

/// How the server is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Stdio,
    Http,
}

/// Which variable or header a message is about.
pub type RowIndex = usize;

#[derive(Debug, Clone)]
pub enum FormMessage {
    Kind(Kind),
    Name(String),
    /// May contain a secret.
    Command(Redacted<String>),
    Folder(String),
    Url(String),
    AddRow,
    RowName(RowIndex, String),
    RowValue(RowIndex, Redacted<String>),
    RowSecret(RowIndex, bool),
    RemoveRow(RowIndex),
    ClientId(String),
    ClientSecret(Redacted<String>),
    /// Use none.
    RemoveClientSecret,
    Scopes(String),
    Start(StartPolicy),
    Timeout(String),
    NewChats(bool),
    Sampling(SamplingPolicy),
    /// `None`: chosen for each request.
    SamplingEndpoint(Option<EndpointId>),
    SamplingModel(String),
    MaxTokens(String),
    Elicitation(bool),
    Save,
    Cancel,
}

/// An environment variable or a header.
#[derive(Debug, Default)]
pub struct Row {
    pub name: String,
    pub value: Redacted<String>,
    pub is_secret: bool,
    /// The user decided, not the name.
    has_chosen: bool,
    /// Its name in the keychain.
    stored_as: Option<String>,
}

impl Row {
    fn secret(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            is_secret: true,
            has_chosen: true,
            stored_as: Some(name.to_owned()),
            ..Self::default()
        }
    }

    /// The stored value is used unless another one is typed.
    pub fn is_stored(&self) -> bool {
        self.is_secret && self.stored_as.is_some()
    }

    fn is_unused(&self) -> bool {
        self.name.trim().is_empty() && self.value.expose().is_empty() && self.stored_as.is_none()
    }
}

/// What happens to the server's item in the keychain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecretChange {
    pub typed: Secrets,
    /// New and old names of the values that stay.
    pub kept: Vec<(String, String)>,
}

impl SecretChange {
    /// The item for these changes; `None`: nothing is left to keep.
    pub fn apply(&self, old: &Secrets) -> Option<Secrets> {
        let kept = self.kept.iter().filter_map(|(name, old_name)| {
            let value = old.get(old_name)?;
            Some((name.clone(), value.to_owned()))
        });
        let mut values: BTreeMap<String, String> = kept.collect();
        values.extend(self.typed.iter().map(|(n, v)| (n.to_owned(), v.to_owned())));
        (!values.is_empty()).then(|| Secrets::new(values))
    }
}

#[derive(Debug)]
#[expect(clippy::struct_excessive_bools, reason = "checkboxes")]
pub struct Form {
    /// `None`: a new server.
    pub id: Option<ServerId>,
    pub kind: Kind,
    pub name: String,
    pub command: String,
    pub folder: String,
    pub url: String,
    env: Vec<Row>,
    headers: Vec<Row>,
    pub client_id: String,
    pub client_secret: Redacted<String>,
    /// It is used unless another one is typed.
    pub has_client_secret: bool,
    pub scopes: String,
    pub start: StartPolicy,
    pub timeout: String,
    pub in_new_chats: bool,
    pub sampling: SamplingPolicy,
    pub sampling_endpoint: Option<EndpointId>,
    pub sampling_model: String,
    pub max_tokens: String,
    pub elicitation: bool,
    pub error: Option<String>,
    pub is_saving: bool,
}

impl Form {
    pub fn new() -> Self {
        Self {
            id: None,
            kind: Kind::Stdio,
            name: String::new(),
            command: String::new(),
            folder: String::new(),
            url: String::new(),
            env: vec![],
            headers: vec![],
            client_id: String::new(),
            client_secret: Redacted::default(),
            has_client_secret: false,
            scopes: String::new(),
            start: StartPolicy::default(),
            timeout: McpServer::DEFAULT_TIMEOUT_S.to_string(),
            in_new_chats: true,
            sampling: SamplingPolicy::default(),
            sampling_endpoint: None,
            sampling_model: String::new(),
            max_tokens: McpServer::DEFAULT_SAMPLING_MAX_TOKENS.to_string(),
            elicitation: true,
            error: None,
            is_saving: false,
        }
    }

    pub fn of(server: &McpServer) -> Self {
        let (sampling_endpoint, sampling_model) = match &server.sampling_model {
            SamplingModel::Auto => (None, String::new()),
            SamplingModel::Fixed { endpoint_id, model } => {
                (Some(endpoint_id.clone()), model.clone())
            }
        };
        let form = Self {
            id: Some(server.id.clone()),
            name: server.name.clone(),
            start: server.start,
            timeout: server.timeout_s.to_string(),
            in_new_chats: server.enabled_in_new_chats,
            sampling: server.sampling,
            sampling_endpoint,
            sampling_model,
            max_tokens: server.sampling_max_tokens.to_string(),
            elicitation: server.elicitation,
            ..Self::new()
        };
        match &server.transport {
            Transport::Stdio {
                command,
                args,
                cwd,
                env,
            } => Self {
                kind: Kind::Stdio,
                command: line(command, args),
                folder: cwd
                    .as_ref()
                    .map_or_default(|cwd| cwd.to_string_lossy().into_owned()),
                env: env
                    .iter()
                    .map(|var| match &var.value {
                        Some(value) => Row {
                            name: var.name.clone(),
                            value: Redacted::new(value.clone()),
                            has_chosen: true,
                            ..Row::default()
                        },
                        None => Row::secret(&var.name),
                    })
                    .collect(),
                ..form
            },
            Transport::Http {
                url,
                headers,
                client,
            } => Self {
                kind: Kind::Http,
                url: url.clone(),
                headers: headers.iter().map(|name| Row::secret(name)).collect(),
                client_id: client.id.clone().unwrap_or_default(),
                has_client_secret: client.has_secret,
                scopes: client.scopes.clone().unwrap_or_default(),
                ..form
            },
        }
    }

    pub fn rows(&self) -> &[Row] {
        match self.kind {
            Kind::Stdio => &self.env,
            Kind::Http => &self.headers,
        }
    }

    fn rows_mut(&mut self) -> &mut Vec<Row> {
        match self.kind {
            Kind::Stdio => &mut self.env,
            Kind::Http => &mut self.headers,
        }
    }

    /// Changes one of the fields.
    pub fn edit(&mut self, message: FormMessage) {
        let is_header = self.kind == Kind::Http;
        match message {
            FormMessage::Kind(kind) => self.kind = kind,
            FormMessage::Name(name) => self.name = name,
            FormMessage::Command(command) => self.command = command.into_inner(),
            FormMessage::Folder(folder) => self.folder = folder,
            FormMessage::Url(url) => self.url = url,
            FormMessage::Start(start) => self.start = start,
            FormMessage::Timeout(timeout) => self.timeout = timeout,
            FormMessage::NewChats(used) => self.in_new_chats = used,
            FormMessage::Sampling(policy) => self.sampling = policy,
            FormMessage::SamplingEndpoint(endpoint) => self.sampling_endpoint = endpoint,
            FormMessage::SamplingModel(model) => self.sampling_model = model,
            FormMessage::MaxTokens(tokens) => self.max_tokens = tokens,
            FormMessage::Elicitation(allowed) => self.elicitation = allowed,
            FormMessage::AddRow => self.rows_mut().push(Row {
                is_secret: is_header,
                has_chosen: is_header,
                ..Row::default()
            }),
            FormMessage::RemoveRow(index) => {
                let rows = self.rows_mut();
                if index < rows.len() {
                    rows.remove(index);
                }
            }
            FormMessage::RowName(index, name) => {
                if let Some(row) = self.rows_mut().get_mut(index) {
                    if !row.has_chosen {
                        row.is_secret = looks_secret(&name);
                    }
                    row.name = name;
                }
            }
            FormMessage::RowValue(index, value) => {
                if let Some(row) = self.rows_mut().get_mut(index) {
                    row.value = value;
                }
            }
            FormMessage::RowSecret(index, is_secret) => {
                if let Some(row) = self.rows_mut().get_mut(index) {
                    row.is_secret = is_secret;
                    row.has_chosen = true;
                    // It is not read from the keychain to be shown.
                    row.stored_as = None;
                }
            }
            FormMessage::ClientId(id) => self.client_id = id,
            FormMessage::ClientSecret(secret) => self.client_secret = secret,
            FormMessage::RemoveClientSecret => {
                self.client_secret = Redacted::default();
                self.has_client_secret = false;
            }
            FormMessage::Scopes(scopes) => self.scopes = scopes,
            FormMessage::Save | FormMessage::Cancel => return,
        }
        self.error = None;
    }

    /// The server as it is to be saved. The error is for the user.
    pub fn validated(&self, settings: &Settings) -> Result<(McpServer, SecretChange), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Enter a name.".into());
        }
        let mut others = settings.mcp_servers.iter();
        if others.any(|other| other.name == name && Some(&other.id) != self.id.as_ref()) {
            return Err(format!("There is already a server named {name}."));
        }
        let max = McpServer::MAX_CALL_TIME.as_secs();
        let timeout = self.timeout.trim().parse().ok();
        let timeout = timeout.filter(|&s: &u32| s > 0 && u64::from(s) <= max);
        let timeout =
            timeout.ok_or_else(|| format!("Enter a time limit of 1 to {max} seconds."))?;
        let tokens = self.max_tokens.trim().parse().ok();
        let tokens = tokens.filter(|tokens| *tokens > 0);
        // The fields are hidden then.
        let is_off = self.sampling == SamplingPolicy::Off;
        let tokens = tokens.or(is_off.then_some(McpServer::DEFAULT_SAMPLING_MAX_TOKENS));
        let tokens = tokens.ok_or("Enter how many tokens a model may write for the server.")?;
        let sampling_model = match &self.sampling_endpoint {
            None => SamplingModel::Auto,
            Some(_) if is_off && self.sampling_model.trim().is_empty() => SamplingModel::Auto,
            Some(endpoint) => {
                let model = self.sampling_model.trim();
                if model.is_empty() {
                    return Err("Choose a model for the server's requests.".into());
                }
                SamplingModel::Fixed {
                    endpoint_id: endpoint.clone(),
                    model: model.to_owned(),
                }
            }
        };
        let (rows, mut secrets) = self.checked_rows()?;
        let transport = match self.kind {
            Kind::Stdio => {
                let words = command_line::split(&self.command, Os::current())?;
                let mut words = words.into_iter();
                let command = words.next().filter(|command| !command.is_empty());
                let folder = self.folder.trim();
                Transport::Stdio {
                    command: command.ok_or("Enter a command.")?,
                    args: words.collect(),
                    cwd: (!folder.is_empty()).then(|| folder.into()),
                    env: rows,
                }
            }
            Kind::Http => {
                let url = self.url.trim();
                Transport::Http {
                    url: url.to_owned(),
                    headers: rows.into_iter().map(|row| row.name).collect(),
                    client: self.client(&mut secrets),
                }
            }
        };
        check(&transport)?;
        // Its tools may have been changed since the form was opened.
        let saved = self.id.as_ref().and_then(|id| settings.mcp_server(id));
        let server = saved.cloned();
        let server = server.unwrap_or_else(|| McpServer::new(name, transport.clone()));
        let server = McpServer {
            name: name.to_owned(),
            transport,
            start: self.start,
            timeout_s: timeout,
            enabled_in_new_chats: self.in_new_chats,
            sampling: self.sampling,
            sampling_model,
            sampling_max_tokens: tokens,
            elicitation: self.elicitation,
            ..server
        };
        Ok((server, secrets))
    }

    /// What is entered for the sign-in; its secret joins `secrets`.
    fn client(&self, secrets: &mut SecretChange) -> OAuthClient {
        let given = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        let id = given(&self.client_id);
        let name = OAuthClient::SECRET.to_owned();
        let typed = given(self.client_secret.expose());
        // A stored one is of no use without its ID.
        let is_kept = typed.is_none() && self.has_client_secret && id.is_some();
        let has_secret = typed.is_some() || is_kept;
        if let Some(typed) = typed {
            secrets.typed = Secrets::new([(name, typed)].into());
        } else if is_kept {
            secrets.kept.push((name.clone(), name));
        }
        OAuthClient {
            id,
            has_secret,
            scopes: given(&self.scopes),
        }
    }

    fn checked_rows(&self) -> Result<(Vec<EnvVar>, SecretChange), String> {
        let is_header = self.kind == Kind::Http;
        let what = if is_header { "header" } else { "variable" };
        let (mut vars, mut typed, mut kept) = (Vec::<EnvVar>::new(), BTreeMap::new(), vec![]);
        for row in self.rows().iter().filter(|row| !row.is_unused()) {
            let name = row.name.trim();
            if name.is_empty() {
                return Err(format!("Enter a name for each {what}."));
            }
            let value = row.value.expose();
            let value = match &row.stored_as {
                _ if !row.is_secret => Some(value.clone()),
                Some(stored) if value.is_empty() => {
                    kept.push((name.to_owned(), stored.clone()));
                    None
                }
                _ if value.is_empty() => return Err(format!("Enter a value for {name}.")),
                _ => {
                    typed.insert(name.to_owned(), value.clone());
                    None
                }
            };
            vars.push(EnvVar {
                name: name.to_owned(),
                value,
            });
        }
        let typed = Secrets::new(typed);
        Ok((vars, SecretChange { typed, kept }))
    }
}

/// The command with its arguments as the user types it.
pub fn line(command: &str, args: &[String]) -> String {
    let words = std::iter::once(command).chain(args.iter().map(String::as_str));
    command_line::join(words, Os::current())
}
