//! What a tool gave, as content for a chat.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use parley_core::tools::{ToolContent, ToolOutput};
use rmcp::model::{CallToolResult, ContentBlock, ResourceContents};

/// Of all text of a result, in bytes.
const MAX_TEXT: usize = 100 * 1024;
const MAX_IMAGE: usize = 5 * 1024 * 1024;
const MAX_IMAGES: usize = 5;
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

pub fn output(result: CallToolResult) -> ToolOutput {
    let mut content = Vec::new();
    let mut images = 0;
    for block in result.content {
        content.push(match block {
            ContentBlock::Text(text) => ToolContent::Text(text.text),
            ContentBlock::Image(image) => match decoded(&image.mime_type, &image.data, images) {
                Ok(bytes) => {
                    images += 1;
                    ToolContent::Image {
                        media_type: image.mime_type,
                        bytes,
                    }
                }
                Err(reason) => ToolContent::Text(format!("[image omitted: {reason}]")),
            },
            ContentBlock::Audio(_) => ToolContent::Text("[audio omitted]".into()),
            ContentBlock::ResourceLink(link) => {
                ToolContent::Text(format!("Resource: {} {}", link.name, link.uri))
            }
            ContentBlock::Resource(resource) => ToolContent::Text(match resource.resource {
                ResourceContents::TextResourceContents { uri, text, .. } => {
                    format!("Resource {uri}:\n{text}")
                }
                ResourceContents::BlobResourceContents { uri, .. } => {
                    format!("[binary resource {uri} omitted]")
                }
                _ => "[resource omitted]".into(),
            }),
            _ => ToolContent::Text("[unknown content omitted]".into()),
        });
    }
    if let Some(structured) = result.structured_content.filter(|_| content.is_empty()) {
        content.push(ToolContent::Text(structured.to_string()));
    }
    ToolOutput {
        content: truncated(content),
        is_error: result.is_error.unwrap_or(false),
    }
}

/// `before`: the number of images so far. The error is the reason to leave it out.
pub fn decoded(media_type: &str, data: &str, before: usize) -> Result<Vec<u8>, String> {
    if before == MAX_IMAGES {
        return Err(format!("more than {MAX_IMAGES} images"));
    }
    if !IMAGE_TYPES.contains(&media_type) {
        return Err("unsupported format".into());
    }
    if data.len() / 4 * 3 > MAX_IMAGE + 2 {
        return Err("larger than 5 MB".into());
    }
    let data = data.trim();
    let bytes = STANDARD
        .decode(data)
        .or_else(|_| STANDARD_NO_PAD.decode(data));
    let bytes = bytes.map_err(|_| "invalid data".to_owned())?;
    if bytes.len() > MAX_IMAGE {
        return Err("larger than 5 MB".into());
    }
    Ok(bytes)
}

/// Cuts the text where all of it together is too long, and says so once.
fn truncated(content: Vec<ToolContent>) -> Vec<ToolContent> {
    let mut room = MAX_TEXT;
    let mut left_out = 0;
    let mut kept = Vec::new();
    // Where the note goes: after the last text that was kept.
    let mut last_text = None;
    for part in content {
        let ToolContent::Text(mut text) = part else {
            kept.push(part);
            continue;
        };
        if left_out > 0 {
            left_out += text.chars().count();
            continue;
        }
        if text.len() > room {
            let end = text.floor_char_boundary(room);
            left_out = text[end..].chars().count();
            text.truncate(end);
        }
        room -= text.len();
        last_text = Some(kept.len());
        kept.push(ToolContent::Text(text));
    }
    if left_out > 0
        && let Some(ToolContent::Text(text)) = last_text.and_then(|last| kept.get_mut(last))
    {
        let _ = write!(text, "\n[Truncated: {left_out} more characters]");
    }
    kept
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
        output(result).content.into_iter().map(text).collect()
    }

    fn image(data: &str, media_type: &str) -> ContentBlock {
        ContentBlock::image(data, media_type)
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
        let failed = output(CallToolResult::error(vec![ContentBlock::text("no")]));
        assert!(failed.is_error);
        assert!(!output(CallToolResult::success(vec![])).is_error);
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
