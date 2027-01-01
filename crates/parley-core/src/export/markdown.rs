//! Chats and messages as Markdown.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};

use super::{SessionExport, attachment_name, called_tools, ending, is_shown, role_name};
use crate::domain::{Attachment, AttachmentId, AttachmentKind, Message, Role};

/// `paths` are those of the attachments, relative to the file; one that is not
/// there could not be written.
pub fn session_markdown(export: &SessionExport, paths: &BTreeMap<AttachmentId, String>) -> String {
    let title = escaped(&in_line(export.title()));
    let mut about = format!(
        "Exported from Parley on {}",
        export.time(export.exported_at)
    );
    let models = models(&export.messages);
    if !models.is_empty() {
        about = format!("{about} · {}", models.join(", "));
    }
    let mut sections = vec![format!("# {title}"), about];
    for message in export.messages.iter().filter(|m| is_shown(m)) {
        let model = message.model.as_deref();
        let model = model.filter(|_| message.role == Role::Assistant);
        let time = export.time(message.created_at);
        let heading: Vec<_> = [Some(role_name(message.role)), model, Some(&time)]
            .into_iter()
            .flatten()
            .collect();
        sections.push(format!("## {}", heading.join(" · ")));
        let thinking = message.thinking();
        if !thinking.trim().is_empty() {
            let thinking = closed(&thinking);
            sections.push(format!(
                "<details><summary>Thinking</summary>\n\n{thinking}\n\n</details>"
            ));
        }
        sections.extend(text(message));
        sections.extend(calls(message));
        let files = export.attachments_of(message);
        sections.extend(files.map(|file| link(file, paths.get(&file.id))));
        sections
            .extend(ending(&message.status).map(|note| format!("_{}_", escaped(&in_line(&note)))));
    }
    sections.join("\n\n") + "\n"
}

/// Attachments are only named.
pub fn message_markdown<'a>(
    message: &Message,
    attachments: impl IntoIterator<Item = &'a Attachment>,
) -> String {
    let names = attachments.into_iter().map(attachment_name);
    let names = names.map(|name| format!("Attachment: {}", escaped(&name)));
    let sections = text(message).into_iter().chain(calls(message)).chain(names);
    let sections: Vec<_> = sections.collect();
    sections.join("\n\n") + "\n"
}

fn calls(message: &Message) -> impl Iterator<Item = String> {
    called_tools(message).map(|name| format!("_Tool call: {}_", escaped(&in_line(name))))
}

fn text(message: &Message) -> Option<String> {
    let text = message.text();
    (!text.trim().is_empty()).then(|| closed(&text))
}

fn link(file: &Attachment, path: Option<&String>) -> String {
    let name = escaped(&attachment_name(file));
    let path = path.map(|path| encoded(path));
    match path {
        Some(path) if file.kind == AttachmentKind::Image => format!("![{name}](<{path}>)"),
        Some(path) => format!("[{name}](<{path}>)"),
        None => format!("{name} (file missing)"),
    }
}

/// What ends a link or means something else in it.
fn encoded(path: &str) -> String {
    let mut text = String::with_capacity(path.len());
    for c in path.chars() {
        if matches!(c, ':' | '%' | '#' | '?' | '<' | '>' | '\\' | '&') {
            let _ = write!(text, "%{:02X}", u32::from(c));
        } else {
            text.push(c);
        }
    }
    text
}

fn in_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn escaped(name: &str) -> String {
    let mut text = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '[' | ']' | '*' | '_' | '`' | '~' | '<' | '&' | '\\') {
            text.push('\\');
        }
        text.push(c);
    }
    text
}

/// Closes a code or HTML block that a stopped reply left open: it would swallow
/// what follows.
fn closed(text: &str) -> String {
    let text = text.trim_end();
    let followed = format!("{text}\n\nx");
    let open = Parser::new(&followed)
        .into_offset_iter()
        .find(|(event, range)| {
            let is_block = matches!(
                event,
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)) | Tag::HtmlBlock)
            );
            is_block && range.end == followed.len()
        });
    let Some((event, range)) = open else {
        return text.to_owned();
    };
    let block = followed[range].trim_start();
    if let Event::Start(Tag::HtmlBlock) = event {
        return format!("{text}\n{}", html_end(block));
    }
    let rest = block.trim_start_matches(if block.starts_with('~') { '~' } else { '`' });
    format!("{text}\n{}", &block[..block.len() - rest.len()])
}

/// Of a block that an empty line does not end.
fn html_end(block: &str) -> String {
    for (start, end) in [("<!--", "-->"), ("<?", "?>"), ("<![CDATA[", "]]>")] {
        if block.starts_with(start) {
            return end.into();
        }
    }
    let name = block.strip_prefix('<').unwrap_or_default();
    let name = &name[..name
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(name.len())];
    if name.is_empty() {
        // "<!DOCTYPE"
        return ">".into();
    }
    format!("</{name}>")
}

/// Each once, in the order they were used.
fn models(messages: &[Message]) -> Vec<&str> {
    let mut models = Vec::new();
    for model in messages.iter().filter_map(|m| m.model.as_deref()) {
        if !models.contains(&model) {
            models.push(model);
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::samples;

    #[test]
    fn paths_are_links() {
        assert_eq!(
            encoded("Fix #12 (50%)_files/a&b>.png"),
            "Fix %2312 (50%25)_files/a%26b%3E.png"
        );
    }

    #[test]
    fn tool_calls_are_named() {
        let export = samples::export(samples::tool_turn(), vec![]);
        let text = session_markdown(&export, &BTreeMap::new());
        let (_, text) = text.split_once("## Assistant").unwrap();
        assert!(text.contains("_Tool call: files\\_\\_read_"), "{text}");
        assert!(text.contains("It says hi."));
        assert!(
            !text.contains("## Tool") && !text.contains("secret"),
            "{text}"
        );
    }

    #[test]
    fn whole_chat() {
        let export = samples::chat();
        let ids = &export.messages[0].attachments;
        let paths = [
            (ids[0], "P_files/my shot.png"),
            (ids[1], "P_files/my shot (2).png"),
        ];
        let paths = paths.map(|(id, path)| (id, path.to_owned())).into();
        assert_eq!(
            session_markdown(&export, &paths),
            "\
# Parser ideas

Exported from Parley on 2026-12-01 11:02 · llama3.2, other

## You · 2026-12-01 10:02

What is *this*?

![my shot.png](<P_files/my shot.png>)

![my shot.png](<P_files/my shot (2).png>)

notes.txt (file missing)

## Assistant · llama3.2 · 2026-12-01 10:02

<details><summary>Thinking</summary>

Looks like a parser.

</details>

A **parser**.

## You · 2026-12-01 10:02

Go on

## Assistant · llama3.2 · 2026-12-01 10:02

```rust
fn main() {
```

_Stopped_

## Assistant · other · 2026-12-01 10:02

_Failed: Cannot reach it. (timeout)_
"
        );
    }

    #[test]
    fn one_message() {
        let export = samples::chat();
        let question = &export.messages[0];
        let files = export.attachments_of(question).skip(1);
        assert_eq!(
            message_markdown(question, files),
            "What is *this*?\n\nAttachment: my shot.png\n\nAttachment: notes.txt\n"
        );
        assert_eq!(message_markdown(&export.messages[1], []), "A **parser**.\n");
        let call = message_markdown(&samples::tool_turn()[1], []);
        assert!(call.starts_with("_Tool call: files"), "{call}");
    }

    #[test]
    fn open_code_blocks_are_closed() {
        for (text, expected) in [
            ("a", "a"),
            ("```\na\n```", "```\na\n```"),
            ("```\na", "```\na\n```"),
            ("````md\n```\na\n```", "````md\n```\na\n```\n````"),
            ("~~~\n```", "~~~\n```\n~~~"),
            // Ends with the list.
            ("- a\n  ```sh\n  ls", "- a\n  ```sh\n  ls"),
            (
                "1. ```sh\n   ls\n   ```\n2. b\n\nc",
                "1. ```sh\n   ls\n   ```\n2. b\n\nc",
            ),
            (
                "```py\n    ```\n    a\n    ```\n```",
                "```py\n    ```\n    a\n    ```\n```",
            ),
            ("``` not `code`", "``` not `code`"),
            ("a\n\n<!-- b", "a\n\n<!-- b\n-->"),
            ("<pre>\na\n\nb", "<pre>\na\n\nb\n</pre>"),
            ("<script>\na", "<script>\na\n</script>"),
            ("<!-- a -->\n<div>\nb", "<!-- a -->\n<div>\nb"),
            ("```\n```rust\n", "```\n```rust\n```"),
        ] {
            assert_eq!(closed(text), expected);
        }
    }
}
