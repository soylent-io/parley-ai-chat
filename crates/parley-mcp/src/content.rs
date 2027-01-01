//! What a tool gave, as content for a chat.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use parley_core::domain::ResourceRef;
use parley_core::mcp::ServerId;
use parley_core::tools::{ToolContent, ToolOutput};
use rmcp::model::{CallToolResult, ContentBlock, Resource, ResourceContents};

use crate::resources::{are_short, file_name};

/// Of all text of a result, in bytes.
const MAX_TEXT: usize = 100 * 1024;
const MAX_IMAGE: usize = 5 * 1024 * 1024;
const MAX_IMAGES: usize = 5;
/// More, and those with very long URIs or names, are not listed, only in the text.
const MAX_RESOURCES: usize = 100;
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

pub const AUDIO: &str = "[audio omitted]";
pub const UNKNOWN: &str = "[unknown content omitted]";
pub const UNKNOWN_RESOURCE: &str = "[resource omitted]";

pub fn link(to: &Resource) -> String {
    format!("Resource: {} {}", to.name, to.uri)
}

pub fn omitted_blob(uri: &str) -> String {
    format!("[binary resource {uri} omitted]")
}

pub fn output(result: CallToolResult, server: &ServerId) -> ToolOutput {
    let mut content = Vec::new();
    let mut resources = Vec::new();
    let mut images = 0;
    let mut image = |data: &str, media_type: String| {
        let bytes = decoded(data, &media_type, images)?;
        images += 1;
        Ok::<_, String>(ToolContent::Image { media_type, bytes })
    };
    for block in result.content {
        let mut refer = |uri: &str, name: Option<String>, mime_type: Option<String>, embedded| {
            let optional = [&name, &mime_type].into_iter().flatten();
            let labels = optional.map(String::as_str).chain([uri]);
            if resources.len() == MAX_RESOURCES || !are_short(labels) {
                return;
            }
            resources.push(ResourceRef {
                server_id: server.clone(),
                uri: uri.to_owned(),
                name: name.unwrap_or_else(|| file_name(uri, "")),
                mime_type,
                embedded,
            });
        };
        let place = Some(content.len());
        content.push(match block {
            ContentBlock::Text(text) => ToolContent::Text(text.text),
            ContentBlock::Image(block) => image(&block.data, block.mime_type)
                .unwrap_or_else(|reason| ToolContent::Text(format!("[image omitted: {reason}]"))),
            ContentBlock::Audio(_) => ToolContent::Text(AUDIO.into()),
            ContentBlock::ResourceLink(link) => {
                let text = self::link(&link);
                refer(&link.uri, Some(link.name), link.mime_type, None);
                ToolContent::Text(text)
            }
            ContentBlock::Resource(resource) => match resource.resource {
                ResourceContents::TextResourceContents {
                    uri,
                    mime_type,
                    text,
                    ..
                } => {
                    refer(&uri, None, mime_type, place);
                    ToolContent::Text(format!("{}{text}", ResourceRef::heading(&uri)))
                }
                ResourceContents::BlobResourceContents {
                    uri,
                    mime_type,
                    blob,
                    ..
                } => {
                    let image = image(&blob, mime_type.clone().unwrap_or_default()).ok();
                    refer(&uri, None, mime_type, place.filter(|_| image.is_some()));
                    image.unwrap_or_else(|| ToolContent::Text(omitted_blob(&uri)))
                }
                _ => ToolContent::Text(UNKNOWN_RESOURCE.into()),
            },
            _ => ToolContent::Text(UNKNOWN.into()),
        });
    }
    if let Some(structured) = result.structured_content.filter(|_| content.is_empty()) {
        content.push(ToolContent::Text(structured.to_string()));
    }
    let (content, places) = truncated(content);
    for resource in &mut resources {
        let place = resource.embedded.and_then(|place| places[place]);
        // Nothing of a text may be left.
        let has_it = |place: &usize| match &content[*place] {
            ToolContent::Text(text) => text.starts_with(&ResourceRef::heading(&resource.uri)),
            ToolContent::Image { .. } => true,
        };
        resource.embedded = place.filter(has_it);
    }
    ToolOutput {
        content,
        is_error: result.is_error.unwrap_or(false),
        resources,
    }
}

/// `before`: the number of images so far. The error is the reason to leave it out.
pub fn decoded(data: &str, media_type: &str, before: usize) -> Result<Vec<u8>, String> {
    if before == MAX_IMAGES {
        return Err(format!("more than {MAX_IMAGES} images"));
    }
    if !IMAGE_TYPES.contains(&media_type) {
        return Err("unsupported format".into());
    }
    base64(data, MAX_IMAGE).map_err(|error| {
        match error {
            Undecoded::TooLarge => "larger than 5 MB",
            Undecoded::Invalid => "invalid data",
        }
        .into()
    })
}

pub enum Undecoded {
    TooLarge,
    Invalid,
}

/// At most `max` bytes, with or without padding.
pub fn base64(data: &str, max: usize) -> Result<Vec<u8>, Undecoded> {
    let data = data.trim();
    if data.len() / 4 * 3 > max + 2 {
        return Err(Undecoded::TooLarge);
    }
    let bytes = STANDARD
        .decode(data)
        .or_else(|_| STANDARD_NO_PAD.decode(data));
    let bytes = bytes.map_err(|_| Undecoded::Invalid)?;
    if bytes.len() > max {
        return Err(Undecoded::TooLarge);
    }
    Ok(bytes)
}

/// Cuts the text where all of it together is too long, and says so once.
/// Also where each part is now, if it was kept.
fn truncated(content: Vec<ToolContent>) -> (Vec<ToolContent>, Vec<Option<usize>>) {
    let mut room = MAX_TEXT;
    let mut left_out = 0;
    let mut kept = Vec::new();
    let mut places = Vec::new();
    // Where the note goes: after the last text that was kept.
    let mut last_text = None;
    for part in content {
        let ToolContent::Text(mut text) = part else {
            places.push(Some(kept.len()));
            kept.push(part);
            continue;
        };
        if left_out > 0 {
            left_out += text.chars().count();
            places.push(None);
            continue;
        }
        if text.len() > room {
            let end = text.floor_char_boundary(room);
            left_out = text[end..].chars().count();
            text.truncate(end);
        }
        room -= text.len();
        last_text = Some(kept.len());
        places.push(last_text);
        kept.push(ToolContent::Text(text));
    }
    if left_out > 0
        && let Some(ToolContent::Text(text)) = last_text.and_then(|last| kept.get_mut(last))
    {
        let _ = write!(text, "\n[Truncated: {left_out} more characters]");
    }
    (kept, places)
}

#[cfg(test)]
mod tests {
    use rmcp::model::Resource;
    use serde_json::json;

    use super::*;

    fn texts(result: CallToolResult) -> Vec<String> {
        let text = |part| match part {
            ToolContent::Text(text) => text,
            ToolContent::Image { media_type, bytes } => format!("{media_type} {}", bytes.len()),
        };
        output(result, &"s".into())
            .content
            .into_iter()
            .map(text)
            .collect()
    }

    fn image(data: &str, media_type: &str) -> ContentBlock {
        ContentBlock::image(data, media_type)
    }

    /// Images stay when texts before them are left out.
    #[test]
    fn places_follow_what_is_left_out() {
        let embedded =
            |uri: &str, text: &str| ContentBlock::resource(ResourceContents::text(text, uri));
        let blob = |uri: &str| {
            ContentBlock::resource(ResourceContents::BlobResourceContents {
                uri: uri.into(),
                mime_type: Some("image/png".into()),
                blob: "AAAA".into(),
                meta: None,
            })
        };
        let long = "x".repeat(MAX_TEXT + 1);
        let blocks = vec![
            embedded("a:cut", &long),
            embedded("a:gone", "b"),
            blob("a:1"),
            blob("a:2"),
        ];
        let output = output(CallToolResult::success(blocks), &"s".into());
        let places = output.resources.iter().map(|r| (&*r.uri, r.embedded));
        let expected = [
            ("a:cut", Some(0)),
            ("a:gone", None),
            ("a:1", Some(1)),
            ("a:2", Some(2)),
        ];
        assert_eq!(places.collect::<Vec<_>>(), expected);
        let result = CallToolResult::success(vec![embedded(&long, "b")]);
        assert_eq!(super::output(result, &"s".into()).resources, []);
        let many = vec![blob("a:1"); MAX_RESOURCES + 1];
        let output = super::output(CallToolResult::success(many), &"s".into());
        assert_eq!(output.resources.len(), MAX_RESOURCES);
    }

    #[test]
    fn blocks_become_text_or_images() {
        let text = ResourceContents::text("inside", "file:///a");
        let blob = ResourceContents::BlobResourceContents {
            uri: "file:///b".into(),
            mime_type: None,
            blob: "AAAA".into(),
            meta: None,
        };
        for (block, expected) in [
            (ContentBlock::text("hi"), "hi"),
            (image("AAAA", "image/png"), "image/png 3"),
            (image("AA", "image/webp"), "image/webp 1"),
            (
                image("AAAA", "image/tiff"),
                "[image omitted: unsupported format]",
            ),
            (image("?", "image/png"), "[image omitted: invalid data]"),
            (
                image(&"A".repeat(8 * 1024 * 1024), "image/png"),
                "[image omitted: larger than 5 MB]",
            ),
            (
                ContentBlock::ResourceLink(Resource::new("file:///c", "c")),
                "Resource: c file:///c",
            ),
            (ContentBlock::resource(text), "Resource file:///a:\ninside"),
            (
                ContentBlock::resource(blob),
                "[binary resource file:///b omitted]",
            ),
        ] {
            assert_eq!(texts(CallToolResult::success(vec![block])), [expected]);
        }
        let audio: ContentBlock =
            serde_json::from_value(json!({"type": "audio", "data": "AA", "mimeType": "audio/wav"}))
                .unwrap();
        assert_eq!(
            texts(CallToolResult::success(vec![audio])),
            ["[audio omitted]"]
        );
    }

    #[test]
    fn resources_are_kept_for_display() {
        let blob = |blob: &str, mime_type: Option<&str>| ResourceContents::BlobResourceContents {
            uri: "file:///x/b".into(),
            mime_type: mime_type.map(str::to_owned),
            blob: blob.into(),
            meta: None,
        };
        let link = Resource::new("https://h/c", "see").with_mime_type("text/html");
        let blocks = vec![
            ContentBlock::text("first"),
            ContentBlock::ResourceLink(link),
            ContentBlock::resource(ResourceContents::text("in", "file:///a")),
            ContentBlock::resource(blob("AAAA", Some("image/png"))),
            ContentBlock::resource(blob("AAAA", None)),
            ContentBlock::text("x".repeat(MAX_TEXT)),
            // Its text is dropped.
            ContentBlock::resource(ResourceContents::text("in", "file:///d")),
        ];
        let output = output(CallToolResult::success(blocks), &"s".into());
        let resources = output.resources.iter().map(|resource| {
            let (name, mime_type) = (&*resource.name, resource.mime_type.as_deref());
            (&*resource.uri, name, mime_type, resource.embedded)
        });
        assert_eq!(
            resources.collect::<Vec<_>>(),
            [
                ("https://h/c", "see", Some("text/html"), None),
                ("file:///a", "a", Some("text/plain"), Some(2)),
                ("file:///x/b", "b", Some("image/png"), Some(3)),
                ("file:///x/b", "b", None, None),
                ("file:///d", "d", Some("text/plain"), None),
            ]
        );
        assert!(matches!(output.content[3], ToolContent::Image { .. }));
    }

    #[test]
    fn only_some_images_are_kept() {
        let images = vec![image("AAAA", "image/png"); MAX_IMAGES + 1];
        let texts = texts(CallToolResult::success(images));
        assert_eq!(texts[MAX_IMAGES - 1], "image/png 3");
        assert_eq!(texts[MAX_IMAGES], "[image omitted: more than 5 images]");
    }

    #[test]
    fn structured_content_only_without_other() {
        let result = CallToolResult::structured(json!({"a": 1}));
        assert_eq!(texts(result.clone()).len(), 1);
        let mut alone = result;
        alone.content.clear();
        assert_eq!(texts(alone), [r#"{"a":1}"#]);
    }

    #[test]
    fn errors_stay_errors() {
        let server = "s".into();
        let no = CallToolResult::error(vec![ContentBlock::text("no")]);
        let failed = output(no, &server);
        assert!(failed.is_error);
        assert!(!output(CallToolResult::success(vec![]), &server).is_error);
    }

    #[test]
    fn long_text_is_cut_once() {
        let long = "ä".repeat(MAX_TEXT / 2 + 10);
        let cut = texts(CallToolResult::success(vec![ContentBlock::text(&long)]));
        let expected = format!("{}\n[Truncated: 10 more characters]", &long[..MAX_TEXT]);
        assert_eq!(cut, [expected]);

        let parts = ["a".repeat(MAX_TEXT - 1), "bcd".into(), "efg".into()];
        let parts = parts.iter().map(ContentBlock::text).collect();
        let cut = texts(CallToolResult::success(parts));
        assert_eq!(cut.len(), 2);
        assert_eq!(cut[1], "b\n[Truncated: 5 more characters]");

        let exact = texts(CallToolResult::success(vec![ContentBlock::text(
            "a".repeat(MAX_TEXT),
        )]));
        assert_eq!(exact[0].len(), MAX_TEXT);
    }
}
