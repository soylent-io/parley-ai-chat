//! Reads the `mcpServers` JSON of other clients.

use std::collections::BTreeMap;

use parley_core::mcp::{EnvVar, McpServer, Transport};
use serde_json::{Map, Value};

use crate::Secrets;

/// One server of the JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportEntry {
    pub name: String,
    /// Or why it cannot be used, for the user.
    pub server: Result<(McpServer, Secrets), String>,
}

/// The servers of `{"mcpServers": {…}}` or of the map alone, by name. `taken` are
/// the names of the servers there are. The error is for the user.
pub fn parse_import(json: &str, taken: &[&str]) -> Result<Vec<ImportEntry>, String> {
    // Not the error's text beyond the place: it may quote a secret.
    let value: Value = serde_json::from_str(json).map_err(|error| {
        format!(
            "This is not valid JSON (line {}, column {}).",
            error.line(),
            error.column()
        )
    })?;
    let Value::Object(mut file) = value else {
        return Err("Expected a JSON object with servers.".into());
    };
    let servers = match file.remove("mcpServers") {
        Some(Value::Object(servers)) => servers,
        Some(_) => return Err("“mcpServers” is not an object.".into()),
        None => file,
    };
    if servers.is_empty() {
        return Err("There are no servers in it.".into());
    }
    if !servers.values().all(Value::is_object) {
        return Err("Expected an object with “mcpServers”.".into());
    }
    let mut taken: Vec<String> = taken.iter().map(|&name| name.to_owned()).collect();
    let entries = servers.into_iter().map(|(name, entry)| {
        let server = entry.as_object().ok_or_else(|| "not an object".to_owned());
        let server = server.and_then(parse_server).map(|(transport, secrets)| {
            let name = unique_name(&name, &taken);
            taken.push(name.clone());
            (McpServer::new(name, transport), secrets)
        });
        ImportEntry { name, server }
    });
    Ok(entries.collect())
}

/// `name`, or `name (2)` and so on if there is one.
pub fn unique_name(name: &str, taken: &[String]) -> String {
    let is_taken = |name: &str| taken.iter().any(|other| other == name);
    let name = match name.trim() {
        "" => "Server",
        name => name,
    };
    if !is_taken(name) {
        return name.to_owned();
    }
    let numbered = (2..).map(|number| format!("{name} ({number})"));
    let mut free = numbered.filter(|name| !is_taken(name));
    free.next().unwrap_or_default()
}

fn parse_server(entry: &Map<String, Value>) -> Result<(Transport, Secrets), String> {
    let text = |key: &str| entry.get(key).and_then(Value::as_str);
    match text("type").or_else(|| text("transport")) {
        Some("sse") => return Err("legacy SSE transport not supported".into()),
        None | Some("stdio" | "http" | "streamable-http" | "streamableHttp") => {}
        Some(_) => return Err("unknown transport".into()),
    }
    if let Some(command) = text("command").filter(|command| !command.trim().is_empty()) {
        let args = match entry.get("args") {
            None | Some(Value::Null) => vec![],
            Some(Value::Array(args)) => args
                .iter()
                .map(|arg| plain(arg).ok_or("an argument is not text"))
                .collect::<Result<_, _>>()?,
            Some(_) => return Err("“args” is not a list".into()),
        };
        let mut secrets = BTreeMap::new();
        let env = strings(entry, "env")?.into_iter().map(|(name, value)| {
            let value = if looks_secret(&name) {
                secrets.insert(name.clone(), value);
                None
            } else {
                Some(value)
            };
            EnvVar { name, value }
        });
        let transport = Transport::Stdio {
            command: command.to_owned(),
            args,
            cwd: text("cwd").map(Into::into),
            env: env.collect(),
        };
        return Ok((transport, Secrets::new(secrets)));
    }
    let Some(url) = text("url").or_else(|| text("httpUrl")) else {
        return Err("neither a command nor a URL".into());
    };
    check_url(url)?;
    let headers = strings(entry, "headers")?;
    let transport = Transport::Http {
        url: url.to_owned(),
        headers: headers.keys().cloned().collect(),
    };
    Ok((transport, Secrets::new(headers)))
}

/// The error is for the user.
pub fn check_url(url: &str) -> Result<(), String> {
    match url::Url::parse(url) {
        Ok(url) if matches!(url.scheme(), "http" | "https") && url.has_host() => Ok(()),
        _ => Err("the URL must begin with http:// or https://".into()),
    }
}

fn strings(entry: &Map<String, Value>, key: &str) -> Result<BTreeMap<String, String>, String> {
    let values = match entry.get(key) {
        None | Some(Value::Null) => return Ok(BTreeMap::new()),
        Some(Value::Object(values)) => values,
        Some(_) => return Err(format!("“{key}” is not an object")),
    };
    let strings = values.iter().map(|(name, value)| {
        let value = plain(value).ok_or_else(|| format!("“{key}”: {name} is not text"))?;
        Ok((name.clone(), value))
    });
    strings.collect()
}

/// Numbers and switches are often written without quotes.
fn plain(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(switch) => Some(switch.to_string()),
        _ => None,
    }
}

/// The value of such a variable is kept in the keychain.
pub fn looks_secret(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let words = ["KEY", "TOKEN", "SECRET", "PASSWORD", "AUTH"];
    words.iter().any(|word| name.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE_DESKTOP: &str = r#"{
        "globalShortcut": "",
        "mcpServers": {
            "filesystem": {
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/Users/me/Documents"]
            },
            "github": {
                "command": "docker",
                "args": ["run", "-i", "--rm", "ghcr.io/github/github-mcp-server"],
                "env": {"GITHUB_TOKEN": "ghp_1", "LOG_LEVEL": "debug", "PORT": 80},
                "cwd": "/tmp"
            },
            "remote": {"type": "http", "url": "https://a.b/mcp", "headers": {"X-Api": "k"}},
            "old": {"type": "sse", "url": "https://a.b/sse"}
        }
    }"#;

    #[test]
    fn claude_desktop_config() {
        let mut entries = parse_import(CLAUDE_DESKTOP, &["github"]).unwrap();
        // In the order of the file only with a feature of `serde_json`.
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let [files, github, old, remote] = &entries[..] else {
            panic!("{entries:?}");
        };
        let (server, secrets) = files.server.as_ref().unwrap();
        assert_eq!(server.name, "filesystem");
        assert!(secrets.is_empty() && server.needs_confirmation());
        let Transport::Stdio { command, args, .. } = &server.transport else {
            panic!("{server:?}");
        };
        assert_eq!((command.as_str(), args.len()), ("npx", 3));

        let (server, secrets) = github.server.as_ref().unwrap();
        assert_eq!(server.name, "github (2)");
        assert_eq!(server.secret_names(), ["GITHUB_TOKEN"]);
        assert_eq!(secrets.get("GITHUB_TOKEN"), Some("ghp_1"));
        let Transport::Stdio { env, cwd, .. } = &server.transport else {
            panic!("{server:?}");
        };
        assert_eq!(cwd.as_deref(), Some("/tmp".as_ref()));
        let port = env.iter().find(|var| var.name == "PORT").unwrap();
        assert_eq!(port.value.as_deref(), Some("80"));

        let reason = "legacy SSE transport not supported";
        assert_eq!(old.server, Err(reason.to_owned()));

        let (server, secrets) = remote.server.as_ref().unwrap();
        let expected = Transport::Http {
            url: "https://a.b/mcp".into(),
            headers: vec!["X-Api".into()],
        };
        assert_eq!(server.transport, expected);
        assert_eq!(secrets.get("X-Api"), Some("k"));
        // Values are not for logs.
        assert!(!format!("{entries:?}").contains("ghp_1"));
    }

    #[test]
    fn bare_maps_and_unusable_entries() {
        let json = r#"{
            "a": {"command": "x"},
            "b": {"args": []},
            "c": {"url": "ftp://x"},
            "d": {"command": "x", "args": "y"},
            "e": {"command": "x", "env": {"A": []}},
            "f": {"type": "pigeon", "url": "https://x"},
            "g": {"url": "http://localhost:1"}
        }"#;
        let entries = parse_import(json, &[]).unwrap();
        let errors: Vec<_> = entries
            .iter()
            .map(|entry| entry.server.as_ref().err().map_or("", String::as_str))
            .collect();
        let expected = [
            "",
            "neither a command nor a URL",
            "the URL must begin with http:// or https://",
            "“args” is not a list",
            "“env”: A is not text",
            "unknown transport",
            "",
        ];
        assert_eq!(errors, expected);
    }

    #[test]
    fn malformed_json() {
        for (json, expected) in [
            ("{", "This is not valid JSON (line 1, column 1)."),
            ("[]", "Expected a JSON object with servers."),
            ("{}", "There are no servers in it."),
            (r#"{"mcpServers": {}}"#, "There are no servers in it."),
            (r#"{"mcpServers": []}"#, "“mcpServers” is not an object."),
            (
                r#"{"theme": "dark"}"#,
                "Expected an object with “mcpServers”.",
            ),
        ] {
            assert_eq!(parse_import(json, &[]), Err(expected.to_owned()), "{json}");
        }
    }

    #[test]
    fn names_stay_unique() {
        let taken = ["A".to_owned(), "A (2)".to_owned()];
        assert_eq!(unique_name("A", &taken), "A (3)");
        assert_eq!(unique_name(" B ", &taken), "B");
        assert_eq!(unique_name(" ", &taken), "Server");
    }
}
