//! Resources and prompts, in the form the app needs.

use std::collections::HashSet;

use iri_string::spec::UriSpec;
use iri_string::template::UriTemplateStr;
use iri_string::template::simple_context::SimpleContext;
use parley_core::attachment::{Data, Item, wrapped_resource};
use parley_core::domain::{McpSource, Role};
use parley_core::mcp::ServerId;
use parley_core::text::{is_hidden, shortened};
use percent_encoding::percent_decode_str;
use rmcp::model::{self, ContentBlock, ResourceContents};

use crate::content::{self, Undecoded};

/// The largest kind of attachment is not larger.
const MAX_BLOB: usize = 32_000_000;
/// Of the URI, the names and the type of something together, in bytes. They are stored
/// and shown whole, so what has longer ones is left out.
const MAX_LABELS: usize = 4 * 1024;
const NO_IMAGE: &str = "[image omitted]";
/// In characters.
const MAX_DESCRIPTION: usize = 1000;
/// In characters.
const MAX_FILE_NAME: usize = 100;

/// What a server lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed<T> {
    pub items: Vec<T>,
    /// There are more.
    pub is_cut: bool,
}

impl<T> Default for Listed<T> {
    fn default() -> Self {
        Self {
            items: vec![],
            is_cut: false,
        }
    }
}

impl<T> Listed<T> {
    pub(crate) fn of<U: Into<T>>(listed: Listed<U>) -> Self
    where
        T: Labels,
    {
        let items = listed.items.into_iter().map(Into::into);
        Self {
            items: items.filter(|item: &T| are_short(item.labels())).collect(),
            is_cut: listed.is_cut,
        }
    }
}

/// What is shown of it, except its description.
pub(crate) trait Labels {
    fn labels(&self) -> impl Iterator<Item = &str>;
}

impl Labels for Resource {
    fn labels(&self) -> impl Iterator<Item = &str> {
        let optional = [&self.title, &self.mime_type].into_iter().flatten();
        [&self.uri, &self.name]
            .into_iter()
            .chain(optional)
            .map(|s| &**s)
    }
}

impl Labels for Template {
    fn labels(&self) -> impl Iterator<Item = &str> {
        let names = [&self.uri, &self.name].into_iter();
        names.chain(&self.title).map(|s| &**s)
    }
}

impl Labels for Prompt {
    fn labels(&self) -> impl Iterator<Item = &str> {
        let arguments = self.arguments.iter();
        let arguments = arguments.flat_map(|of| [&of.name].into_iter().chain(&of.title));
        let names = [&self.name].into_iter().chain(&self.title);
        names.chain(arguments).map(|s| &**s)
    }
}

pub(crate) fn are_short<'a>(labels: impl IntoIterator<Item = &'a str>) -> bool {
    labels.into_iter().map(str::len).sum::<usize>() <= MAX_LABELS
}

/// Those that can be shown.
pub(crate) fn suggested(mut values: Vec<String>) -> Vec<String> {
    values.retain(|value| are_short([&**value]));
    values
}

fn description(text: Option<String>) -> Option<String> {
    text.map(|text| shortened(&text, MAX_DESCRIPTION).into_owned())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resources {
    pub resources: Listed<Resource>,
    pub templates: Listed<Template>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    pub uri: String,
    pub name: String,
    pub title: Option<String>,
    pub mime_type: Option<String>,
    pub size: Option<u64>,
}

impl From<model::Resource> for Resource {
    fn from(resource: model::Resource) -> Self {
        Self {
            uri: resource.uri,
            name: resource.name,
            title: resource.title,
            mime_type: resource.mime_type,
            size: resource.size,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// RFC 6570.
    pub uri: String,
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// Each once, in their order, or why it cannot be used, for the user.
    pub variables: Result<Vec<Variable>, String>,
}

impl From<model::ResourceTemplate> for Template {
    fn from(template: model::ResourceTemplate) -> Self {
        Self {
            variables: variables(&template.uri_template),
            uri: template.uri_template,
            name: template.name,
            title: template.title,
            description: description(template.description),
        }
    }
}

/// A variable of a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    /// Without it the URI is hardly meant; those of a query can be left out.
    pub is_required: bool,
}

fn parsed(uri: &str) -> Result<&UriTemplateStr, String> {
    UriTemplateStr::new(uri).map_err(|error| format!("The template is not valid: {error}"))
}

fn variables(uri: &str) -> Result<Vec<Variable>, String> {
    let template = parsed(uri)?;
    let optional: HashSet<&str> = optional_expressions(uri)
        .flat_map(|expression| expression.split(','))
        .map(|variable| variable.split([':', '*']).next().unwrap_or_default())
        .collect();
    let mut seen = HashSet::new();
    let names = template.variables().map(|name| name.as_str());
    let variables = names
        .filter(|name| seen.insert(*name))
        .map(|name| Variable {
            name: name.to_owned(),
            is_required: !optional.contains(name),
        });
    Ok(variables.collect())
}

impl Template {
    /// The URI with these values. Empty ones are left out.
    pub fn expanded<'a>(
        &self,
        values: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<String, String> {
        let mut context = SimpleContext::new();
        for (name, value) in values {
            if !value.is_empty() {
                context.insert(name, value);
            }
        }
        let expanded = parsed(&self.uri)?.expand::<UriSpec, _>(&context);
        let uri = expanded.map_err(|error| format!("The template cannot be filled: {error}"))?;
        Ok(uri.to_string())
    }
}

/// What is in `{?…}`, `{&…}` and `{#…}`.
fn optional_expressions(template: &str) -> impl Iterator<Item = &str> {
    let expressions = template.split('{').skip(1);
    expressions.filter_map(|rest| rest.split('}').next()?.strip_prefix(['?', '&', '#']))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub arguments: Vec<Argument>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub is_required: bool,
}

impl From<model::Prompt> for Prompt {
    fn from(prompt: model::Prompt) -> Self {
        let arguments = prompt.arguments.unwrap_or_default().into_iter();
        let arguments = arguments.map(|argument| Argument {
            name: argument.name,
            title: argument.title,
            description: description(argument.description),
            is_required: argument.required.unwrap_or(false),
        });
        Self {
            name: prompt.name,
            title: prompt.title,
            description: description(prompt.description),
            arguments: arguments.collect(),
        }
    }
}

/// What the user sees: the title if there is one, else the name.
macro_rules! shown_name {
    ($($named:ty),*) => {$(
        impl $named {
            pub fn shown_name(&self) -> &str {
                self.title.as_ref().unwrap_or(&self.name)
            }
        }
    )*};
}

shown_name!(Resource, Template, Prompt, Argument);

/// What to complete the value of an argument for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Completed {
    /// By its URI.
    Template(String),
    /// By its name.
    Prompt(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub of: Completed,
    pub argument: String,
    /// As far as it is written.
    pub value: String,
    /// The arguments filled in before it.
    pub earlier: Vec<(String, String)>,
}

/// A message of a prompt; each has one piece of content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptMessage {
    /// Not [`Role::Tool`].
    pub role: Role,
    pub content: PromptContent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptContent {
    Text(String),
    Item(Item),
    /// To be read.
    Link(Resource),
}

/// What one of the contents of a resource is. `name`: of the resource. The error is
/// for the user.
pub(crate) fn item(
    server: &ServerId,
    contents: ResourceContents,
    name: &str,
) -> Result<Item, String> {
    let (uri, mime_type, data) = match contents {
        ResourceContents::TextResourceContents {
            uri,
            mime_type,
            text,
            ..
        } => (uri, mime_type, Ok(Data::Text(text))),
        ResourceContents::BlobResourceContents {
            uri,
            mime_type,
            blob,
            ..
        } => (uri, mime_type, decoded(&blob).map(Data::Bytes)),
        _ => return Err(format!("{name}: The contents are of an unknown kind.")),
    };
    let file_name = file_name(&uri, name);
    if !are_short([&uri, mime_type.as_deref().unwrap_or_default()]) {
        return Err(format!("{file_name}: The URI is too long."));
    }
    match data {
        Ok(data) => Ok(Item {
            file_name,
            media_type: mime_type.clone(),
            data,
            source: Some(McpSource::McpResource {
                server_id: server.clone(),
                uri,
                mime_type,
            }),
        }),
        Err(error) => Err(format!("{file_name}: {error}")),
    }
}

fn decoded(blob: &str) -> Result<Vec<u8>, String> {
    content::base64(blob, MAX_BLOB).map_err(|error| match error {
        Undecoded::TooLarge => {
            let max = MAX_BLOB / 1_000_000;
            format!("The contents are larger than {max} MB.")
        }
        Undecoded::Invalid => "The contents are not valid.".into(),
    })
}

/// The last segment of the URI's path, or the resource's name.
pub fn file_name(uri: &str, name: &str) -> String {
    let path = uri.split(['?', '#']).next().unwrap_or_default();
    let path = path.split_once(':').map_or(path, |(_, path)| path);
    // Without a path there is only an authority.
    let path = match path.strip_prefix("//") {
        Some(path) => path.split_once('/').map_or("", |(_, path)| path),
        None => path,
    };
    let segment = path.trim_end_matches('/').rsplit('/').next();
    let segment = percent_decode_str(segment.unwrap_or_default()).decode_utf8_lossy();
    [&*segment, name]
        .into_iter()
        .map(clean)
        .find(|name| !name.trim_matches(['.', ' ']).is_empty())
        .unwrap_or_else(|| "resource".into())
}

/// On one line, without what separates folders. A long name keeps its end, for the
/// extension.
fn clean(name: &str) -> String {
    let is_bad = |c: char| is_hidden(c) || matches!(c, '/' | '\\' | '\n' | '\t');
    let mut name: String = name.chars().filter(|&c| !is_bad(c)).collect();
    let count = name.chars().count();
    if let Some((start, _)) = name.char_indices().nth(count.saturating_sub(MAX_FILE_NAME)) {
        name.drain(..start);
    }
    name
}

/// For the chat. The user's may have attachments, those of an assistant only text.
pub(crate) fn prompt_message(
    server: &ServerId,
    prompt: &str,
    message: model::PromptMessage,
) -> PromptMessage {
    let role = match message.role {
        model::Role::User => Role::User,
        model::Role::Assistant => Role::Assistant,
    };
    let is_user = role == Role::User;
    let text = PromptContent::Text;
    let content = match message.content {
        ContentBlock::Text(content) => text(content.text),
        ContentBlock::Image(image) if !are_short([&*image.mime_type]) => text(NO_IMAGE.into()),
        ContentBlock::Image(image) if is_user => match decoded(&image.data) {
            Ok(bytes) => PromptContent::Item(Item {
                file_name: "image".into(),
                media_type: Some(image.mime_type),
                data: Data::Bytes(bytes),
                source: Some(McpSource::McpPrompt {
                    server_id: server.clone(),
                    name: prompt.to_owned(),
                }),
            }),
            Err(error) => text(format!("[image omitted: {error}]")),
        },
        ContentBlock::Image(_) => text(NO_IMAGE.into()),
        ContentBlock::Audio(_) => text(content::AUDIO.into()),
        ContentBlock::ResourceLink(link) if is_user => {
            let link = Resource::from(link);
            if are_short(link.labels()) {
                PromptContent::Link(link)
            } else {
                text(content::UNKNOWN_RESOURCE.into())
            }
        }
        ContentBlock::ResourceLink(link) => text(content::link(&link)),
        ContentBlock::Resource(resource) if is_user => {
            match item(server, resource.resource, "resource") {
                Ok(item) => PromptContent::Item(item),
                Err(error) => text(format!("[resource omitted: {error}]")),
            }
        }
        ContentBlock::Resource(resource) => text(match resource.resource {
            ResourceContents::TextResourceContents {
                uri,
                mime_type,
                text,
                ..
            } => wrapped_resource(&uri, mime_type.as_deref().unwrap_or("text/plain"), &text),
            ResourceContents::BlobResourceContents { uri, .. } => content::omitted_blob(&uri),
            _ => content::UNKNOWN_RESOURCE.into(),
        }),
        _ => text(content::UNKNOWN.into()),
    };
    PromptMessage { role, content }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn template(uri: &str) -> Template {
        model::ResourceTemplate::new(uri, "t").into()
    }

    #[test]
    fn templates_are_filled() {
        let values = [
            ("a", "x y"),
            ("path", "b/c"),
            ("q", "1&2"),
            ("empty", ""),
            ("city", "Zürich"),
            ("ü", "never used"),
        ];
        for (uri, variables, expected) in [
            // Level 1
            ("x://{a}/readme", &["a!"][..], "x://x%20y/readme"),
            ("x://{a}/{a}", &["a!"], "x://x%20y/x%20y"),
            // Level 2
            ("x://h/{+path}{#a}", &["path!", "a"], "x://h/b/c#x%20y"),
            // Level 3
            (
                "x://h{/path}{?q,empty}{&a}",
                &["path!", "q", "empty", "a"],
                "x://h/b%2Fc?q=1%262&a=x%20y",
            ),
            ("x://{a:1}{?q*}", &["a!", "q"], "x://x?q=1%262"),
            ("x://plain", &[], "x://plain"),
            ("x://{city}", &["city!"], "x://Z%C3%BCrich"),
        ] {
            let template = template(uri);
            let found = template.variables.clone().unwrap().into_iter();
            let found = found.map(|v| v.name + if v.is_required { "!" } else { "" });
            assert_eq!(found.collect::<Vec<_>>(), variables, "{uri}");
            assert_eq!(template.expanded(values).unwrap(), expected);
        }
        for uri in ["x://{a", "x://{}", "x://{a b}"] {
            let error = template(uri).variables.unwrap_err();
            assert!(error.starts_with("The template is not valid"), "{error}");
            assert!(template(uri).expanded(values).is_err());
        }
    }

    #[test]
    fn what_has_long_names_is_left_out() {
        let long = "x".repeat(MAX_LABELS);
        let listed = Listed {
            items: vec![
                model::Resource::new("x:a", "a"),
                model::Resource::new(format!("x:{long}"), "b"),
                model::Resource::new("x:c", "c").with_title(long.clone()),
            ],
            is_cut: true,
        };
        let listed = Listed::<Resource>::of(listed);
        assert!(listed.is_cut && listed.items.len() == 1);
        let uri = format!("x:/{long}");
        let error = item(&"s".into(), ResourceContents::text("a", &uri), "a").unwrap_err();
        assert!(error.ends_with("x: The URI is too long."), "{error}");
        let link = json!({"type": "resource_link", "uri": uri, "name": "a"});
        let content = message("user", &link).content;
        assert_eq!(content, PromptContent::Text("[resource omitted]".into()));
        let image = json!({"type": "image", "data": "AAAA", "mimeType": format!("text/{long}")});
        let content = message("user", &image).content;
        assert_eq!(content, PromptContent::Text(NO_IMAGE.into()));
        assert_eq!(suggested(vec![format!("{long}x"), "a".into()]), ["a"]);
        let prompt = model::Prompt::new("p", Some(long), None);
        let described = Prompt::from(prompt).description.unwrap();
        assert_eq!(described.chars().count(), MAX_DESCRIPTION + 1);
    }

    #[test]
    fn file_names_are_from_the_uri() {
        let long = format!("x:/{}.txt", "a".repeat(200));
        let cut = format!("{}.txt", "a".repeat(MAX_FILE_NAME - 4));
        for (uri, name, expected) in [
            ("file:///a/notes.md", "n", "notes.md"),
            ("file:///a/my%20notes.md?x=/y#z", "n", "my notes.md"),
            ("https://host/a/", "n", "a"),
            ("https://host", "n", "n"),
            ("memo:insights", "n", "insights"),
            ("x://h/a%2F..%2Fb", "n", "a..b"),
            ("x://h/%2E%2E", "", "resource"),
            ("x://h/", "a/b\u{202e}\n", "ab"),
            (&long, "n", &cut),
        ] {
            assert_eq!(file_name(uri, name), expected, "{uri}");
        }
    }

    fn message(role: &str, content: &Value) -> PromptMessage {
        let message = serde_json::from_value(json!({"role": role, "content": content}));
        prompt_message(&"s".into(), "p", message.unwrap())
    }

    fn resource(file_name: &str, media_type: Option<&str>, data: Data) -> PromptContent {
        PromptContent::Item(Item {
            file_name: file_name.into(),
            media_type: media_type.map(str::to_owned),
            data,
            source: Some(McpSource::McpResource {
                server_id: "s".into(),
                uri: format!("file:///{file_name}"),
                mime_type: media_type.map(str::to_owned),
            }),
        })
    }

    #[test]
    fn messages_of_prompts() {
        let text = |text: &str| PromptContent::Text(text.into());
        let image = PromptContent::Item(Item {
            file_name: "image".into(),
            media_type: Some("image/png".into()),
            data: Data::Bytes(vec![0, 0, 0]),
            source: Some(McpSource::McpPrompt {
                server_id: "s".into(),
                name: "p".into(),
            }),
        });
        let link = PromptContent::Link(Resource {
            uri: "file:///c".into(),
            name: "c".into(),
            title: None,
            mime_type: None,
            size: None,
        });
        let embedded = |resource: Value| json!({"type": "resource", "resource": resource});
        for (content, user, assistant) in [
            (json!({"type": "text", "text": "hi"}), text("hi"), "hi"),
            (
                json!({"type": "image", "data": "AAAA", "mimeType": "image/png"}),
                image,
                "[image omitted]",
            ),
            (
                json!({"type": "image", "data": "?", "mimeType": "image/png"}),
                text("[image omitted: The contents are not valid.]"),
                "[image omitted]",
            ),
            (
                json!({"type": "audio", "data": "AA", "mimeType": "audio/wav"}),
                text("[audio omitted]"),
                "[audio omitted]",
            ),
            (
                json!({"type": "resource_link", "uri": "file:///c", "name": "c"}),
                link,
                "Resource: c file:///c",
            ),
            (
                embedded(json!({"uri": "file:///a", "mimeType": "text/x", "text": "in"})),
                resource("a", Some("text/x"), Data::Text("in".into())),
                "<resource uri=\"file:///a\" mime=\"text/x\">\nin\n</resource>",
            ),
            (
                embedded(json!({"uri": "file:///b", "blob": "AAAA"})),
                resource("b", None, Data::Bytes(vec![0, 0, 0])),
                "[binary resource file:///b omitted]",
            ),
        ] {
            let message_of = |role| message(role, &content);
            let expected = PromptMessage {
                role: Role::User,
                content: user,
            };
            assert_eq!(message_of("user"), expected);
            assert_eq!(message_of("assistant").content, text(assistant));
        }
    }

    #[test]
    fn contents_that_cannot_be_used() {
        let blob = |blob: String| ResourceContents::blob(blob, "file:///a.bin");
        for (contents, expected) in [
            (blob("?".into()), "a.bin: The contents are not valid."),
            (
                blob("A".repeat(MAX_BLOB / 3 * 4 + 100)),
                "a.bin: The contents are larger than 32 MB.",
            ),
        ] {
            assert_eq!(item(&"s".into(), contents, "n"), Err(expected.into()));
        }
    }
}
