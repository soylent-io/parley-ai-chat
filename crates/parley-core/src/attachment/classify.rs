//! What kind of file something is.

use image::ImageFormat;

use crate::domain::AttachmentKind;

/// How much of a file decides about its kind.
pub(super) const SNIFFED: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    Image(ImageFormat),
    Pdf,
    /// With the media type of a known file name extension.
    Text(Option<&'static str>),
}

impl Class {
    pub fn kind(self) -> AttachmentKind {
        match self {
            Self::Image(_) => AttachmentKind::Image,
            Self::Pdf => AttachmentKind::Pdf,
            Self::Text(_) => AttachmentKind::Text,
        }
    }
}

/// Extensions of text files, by media type. Files with other names are text if
/// they look like it.
const TEXT_TYPES: &[(&str, &[&str])] = &[
    ("text/markdown", &["md", "markdown"]),
    ("text/csv", &["csv"]),
    ("text/tab-separated-values", &["tsv"]),
    ("text/html", &["html", "htm"]),
    ("text/css", &["css"]),
    ("text/javascript", &["js", "mjs", "cjs", "jsx"]),
    ("application/json", &["json"]),
    ("application/yaml", &["yaml", "yml"]),
    ("application/toml", &["toml"]),
    ("application/xml", &["xml"]),
    ("image/svg+xml", &["svg"]),
    (
        "text/plain",
        &[
            "txt",
            "text",
            "log",
            "rst",
            "tex",
            "ini",
            "cfg",
            "conf",
            "env",
            "properties",
            "diff",
            "patch",
            "rs",
            "py",
            "ts",
            "tsx",
            "c",
            "h",
            "cc",
            "cpp",
            "hpp",
            "cs",
            "java",
            "kt",
            "swift",
            "go",
            "rb",
            "php",
            "pl",
            "lua",
            "r",
            "scala",
            "sh",
            "bash",
            "zsh",
            "ps1",
            "bat",
            "cmd",
            "sql",
            "graphql",
            "proto",
            "vue",
            "scss",
            "tf",
        ],
    ),
];

/// `bytes` may be only the start of the file. `None`: nothing Parley can attach.
pub(super) fn classify(file_name: &str, bytes: &[u8]) -> Option<Class> {
    if bytes.starts_with(b"%PDF-") {
        return Some(Class::Pdf);
    }
    if let Ok(format) = image::guess_format(bytes)
        && matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
        )
    {
        return Some(Class::Image(format));
    }
    let known = known_text_type(file_name);
    (known.is_some() || looks_like_text(bytes)).then_some(Class::Text(known))
}

fn known_text_type(file_name: &str) -> Option<&'static str> {
    let (_, extension) = file_name.rsplit_once('.')?;
    let extension = extension.to_lowercase();
    let known = TEXT_TYPES
        .iter()
        .find(|(_, extensions)| extensions.contains(&extension.as_str()));
    known.map(|(media_type, _)| *media_type)
}

fn looks_like_text(bytes: &[u8]) -> bool {
    if let Some(mut units) = utf_16(bytes) {
        return !units.any(|unit| unit == 0);
    }
    let start = &bytes[..bytes.len().min(SNIFFED)];
    let is_utf8 = match std::str::from_utf8(start) {
        Ok(_) => true,
        // A character cut off at the end.
        Err(error) => error.error_len().is_none() && start.len() == SNIFFED,
    };
    is_utf8 && !start.contains(&0)
}

/// The code units after the byte order mark, if there is one.
fn utf_16(bytes: &[u8]) -> Option<impl Iterator<Item = u16>> {
    let unit: fn([u8; 2]) -> u16 = match bytes.get(..2)? {
        [0xff, 0xfe] => u16::from_le_bytes,
        [0xfe, 0xff] => u16::from_be_bytes,
        _ => return None,
    };
    let (units, _) = bytes[2..].as_chunks::<2>();
    Some(units.iter().map(move |pair| unit(*pair)))
}

/// Converts UTF-16, which some Windows programs write.
pub(super) fn to_utf8(bytes: Vec<u8>) -> Vec<u8> {
    let Some(units) = utf_16(&bytes) else {
        return bytes;
    };
    let units: Vec<_> = units.collect();
    String::from_utf16_lossy(&units).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        let image = |format| Some(Class::Image(format));
        let mut cut = vec![b'a'; SNIFFED - 1];
        cut.extend("é and more".bytes());
        let mut broken = cut.clone();
        broken.truncate(SNIFFED - 1);
        broken[100] = 0xff;
        for (name, bytes, expected) in [
            (
                "a.png",
                &b"\x89PNG\r\n\x1a\n...."[..],
                image(ImageFormat::Png),
            ),
            ("a", b"\xff\xd8\xff\xe0....", image(ImageFormat::Jpeg)),
            ("a.txt", b"GIF89a....", image(ImageFormat::Gif)),
            ("a", b"RIFF\0\0\0\0WEBPVP8 ", image(ImageFormat::WebP)),
            ("a.txt", b"%PDF-1.7\n", Some(Class::Pdf)),
            (
                "a.RS",
                b"fn main() {}",
                Some(Class::Text(Some("text/plain"))),
            ),
            ("a.json", b"{}", Some(Class::Text(Some("application/json")))),
            // The extension is enough.
            ("a.csv", b"caf\xe9", Some(Class::Text(Some("text/csv")))),
            ("Makefile", b"all:\n", Some(Class::Text(None))),
            (".gitignore", b"target\n", Some(Class::Text(None))),
            ("cut", &cut, Some(Class::Text(None))),
            ("broken", &broken, None),
            // Complete, but it ends within a character.
            ("short", b"caf\xc3", None),
            ("nul", b"a\0b", None),
            ("utf-16", b"\xff\xfea\0", Some(Class::Text(None))),
            ("not utf-16", b"\xff\xfea\0\0\0", None),
            ("a.zip", b"PK\x03\x04\x14\0\0\0", None),
            ("a.bmp", b"BM\x9a\0\0\0", None),
            ("a.docx", b"PK\x03\x04\x14\0\x06\0", None),
        ] {
            assert_eq!(classify(name, bytes), expected, "{name}");
        }
    }

    #[test]
    fn utf_16_becomes_utf_8() {
        let text = "é😀\n";
        for (mark, bytes) in [
            (
                [0xff, 0xfe],
                text.encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>(),
            ),
            (
                [0xfe, 0xff],
                text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            ),
        ] {
            assert_eq!(to_utf8([&mark[..], &bytes].concat()), text.as_bytes());
        }
        assert_eq!(to_utf8(b"a".to_vec()), b"a");
    }
}
