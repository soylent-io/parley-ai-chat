//! File names that are valid on macOS, Windows and Linux.

use image::ImageFormat;

use crate::domain::Attachment;
use crate::markdown::code_language;

/// In characters, with the extension.
const MAX_CHARS: usize = 100;
/// Linux allows 255 bytes; leaves room for " (2)" and "_files".
const MAX_BYTES: usize = 200;

/// `stem.extension`, with what a file name cannot have replaced.
pub fn file_name(stem: &str, extension: &str) -> String {
    name_with_ending(stem, "", extension)
}

/// The stem is shortened, not `ending`, which is valid in a file name.
pub(super) fn name_with_ending(stem: &str, ending: &str, extension: &str) -> String {
    let extension: String = extension.chars().filter(|c| c.is_alphanumeric()).collect();
    let suffix = match extension.as_str() {
        "" => ending.to_owned(),
        extension => format!("{ending}.{extension}"),
    };
    let allowed = |c: char| if is_forbidden(c) { '-' } else { c };
    let stem: String = stem.chars().map(allowed).collect();
    let is_edge = |c: char| c == '.' || c.is_whitespace();
    let mut stem = stem.trim_matches(is_edge).to_owned();
    let too_long = |stem: &str| {
        stem.chars().count() + suffix.chars().count() > MAX_CHARS
            || stem.len() + suffix.len() > MAX_BYTES
    };
    while too_long(&stem) && stem.pop().is_some() {}
    let stem = match stem.trim_end_matches(is_edge) {
        "" => "Untitled",
        stem => stem,
    };
    let mark = if is_reserved(stem) { "_" } else { "" };
    format!("{mark}{stem}{suffix}")
}

fn is_forbidden(c: char) -> bool {
    matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        || c.is_control()
        // They can make a name look like another one.
        || matches!(c, '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Devices on Windows, with any extension.
fn is_reserved(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or_default().trim_end();
    let base = base.to_ascii_uppercase();
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let number = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"));
    number.is_some_and(|number| {
        let mut digits = number.chars();
        matches!(digits.next(), Some('1'..='9' | '¹' | '²' | '³')) && digits.next().is_none()
    })
}

/// The original name. Images may have been converted when they were attached, so
/// their extension follows what is stored.
pub fn attachment_name(attachment: &Attachment) -> String {
    let (stem, extension) = split(&attachment.file_name);
    let Some(format) = ImageFormat::from_mime_type(&attachment.media_type) else {
        return file_name(stem, extension);
    };
    let fitting = format.extensions_str();
    let fits = |known: &&str| extension.eq_ignore_ascii_case(known);
    if fitting.iter().any(fits) {
        file_name(stem, extension)
    } else if ImageFormat::from_extension(extension).is_some() {
        file_name(stem, fitting[0])
    } else {
        // Not an extension, as in "Screenshot 10.24.55".
        file_name(&attachment.file_name, fitting[0])
    }
}

/// The name of a code block's file; `language` is what follows its fence.
pub fn code_file_name(title: &str, language: Option<&str>) -> String {
    let language = code_language(language.unwrap_or_default()).to_ascii_lowercase();
    match language.as_str() {
        "dockerfile" | "docker" => "Dockerfile".into(),
        "makefile" | "make" => "Makefile".into(),
        language => file_name(title, extension_for(language)),
    }
}

/// `language` is in lower case.
fn extension_for(language: &str) -> &'static str {
    match language {
        "rust" | "rs" => "rs",
        "python" | "python3" | "py" => "py",
        "javascript" | "js" | "node" => "js",
        "jsx" => "jsx",
        "typescript" | "ts" => "ts",
        "tsx" => "tsx",
        "shell" | "bash" | "sh" | "zsh" => "sh",
        "fish" => "fish",
        "powershell" | "ps1" | "pwsh" => "ps1",
        "batch" | "bat" | "cmd" => "bat",
        "yaml" | "yml" => "yaml",
        "json" => "json",
        "jsonl" => "jsonl",
        "toml" => "toml",
        "ini" => "ini",
        "xml" => "xml",
        "csv" => "csv",
        "sql" => "sql",
        "html" => "html",
        "css" => "css",
        "scss" => "scss",
        "svg" => "svg",
        "vue" => "vue",
        "c" => "c",
        "h" => "h",
        "c++" | "cpp" | "cc" | "cxx" => "cpp",
        "hpp" => "hpp",
        "csharp" | "cs" | "c#" => "cs",
        "fsharp" | "fs" | "f#" => "fs",
        "objective-c" | "objectivec" | "objc" => "m",
        "go" | "golang" => "go",
        "java" => "java",
        "kotlin" | "kt" => "kt",
        "scala" => "scala",
        "swift" => "swift",
        "dart" => "dart",
        "ruby" | "rb" => "rb",
        "php" => "php",
        "perl" | "pl" => "pl",
        "lua" => "lua",
        "r" => "r",
        "julia" | "jl" => "jl",
        "haskell" | "hs" => "hs",
        "elixir" | "ex" => "ex",
        "erlang" | "erl" => "erl",
        "clojure" | "clj" => "clj",
        "ocaml" | "ml" => "ml",
        "zig" => "zig",
        "nix" => "nix",
        "terraform" | "tf" | "hcl" => "tf",
        "protobuf" | "proto" => "proto",
        "graphql" => "graphql",
        "latex" | "tex" => "tex",
        "typst" | "typ" => "typ",
        "markdown" | "md" => "md",
        "diff" | "patch" => "diff",
        _ => "txt",
    }
}

/// The name without its extension, and the extension.
fn split(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && is_extension(extension) => (stem, extension),
        _ => (name, ""),
    }
}

/// Not the rest of a name like "Dr. Smith".
fn is_extension(text: &str) -> bool {
    text.len() <= 16 && text.chars().all(char::is_alphanumeric)
}

/// "a (2).txt"
pub(super) fn numbered(name: &str, number: u32) -> String {
    match split(name) {
        (stem, "") => format!("{stem} ({number})"),
        (stem, extension) => format!("{stem} ({number}).{extension}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::AttachmentKind;
    use crate::export::samples::attachment;

    #[test]
    fn names_are_valid_everywhere() {
        for (stem, expected) in [
            ("Fix a/b: tests", "Fix a-b- tests.md"),
            ("a\\b*c?d\"e<f>g|h", "a-b-c-d-e-f-g-h.md"),
            ("two\nlines\t", "two-lines-.md"),
            ("  ..name.. ", "name.md"),
            ("", "Untitled.md"),
            (" . ", "Untitled.md"),
            ("CON", "_CON.md"),
            ("nul.txt", "_nul.txt.md"),
            ("com1", "_com1.md"),
            ("LPT¹", "_LPT¹.md"),
            ("COM10", "COM10.md"),
            ("Console", "Console.md"),
            ("evil\u{202E}gpj", "evil-gpj.md"),
            ("数学 😀", "数学 😀.md"),
        ] {
            assert_eq!(file_name(stem, "md"), expected, "{stem:?}");
        }
        assert_eq!(file_name("a", ""), "a");
        assert_eq!(file_name("a", "x/y"), "a.xy");
    }

    #[test]
    fn long_names_are_cut() {
        let name = file_name(&"a".repeat(300), "json");
        assert_eq!(name.chars().count(), 100);
        assert!(name.ends_with("a.json"));
        let name = file_name(&"数".repeat(300), "md");
        assert!(name.len() <= MAX_BYTES && name.ends_with("数.md"), "{name}");
        let name = name_with_ending(&"数".repeat(60), " - reply 2026-12-01 1002", "pdf");
        assert!(name.len() <= MAX_BYTES && name.ends_with("数 - reply 2026-12-01 1002.pdf"));
        let name = file_name(&format!("CON{}x", " ".repeat(120)), "md");
        assert_eq!(name, "_CON.md");
        // Not a space before the dot.
        let name = file_name(&format!("{} b", "a".repeat(96)), "md");
        assert_eq!(name, format!("{}.md", "a".repeat(96)));
    }

    #[test]
    fn code_files() {
        for (language, expected) in [
            (Some("python"), "T.py"),
            (Some("Rust,ignore"), "T.rs"),
            (Some("js title=\"a\""), "T.js"),
            (Some("bash"), "T.sh"),
            (Some("c++"), "T.cpp"),
            (Some("yml"), "T.yaml"),
            (Some("markdown"), "T.md"),
            (Some("dockerfile"), "Dockerfile"),
            (Some("Makefile"), "Makefile"),
            (Some("klingon"), "T.txt"),
            (Some(""), "T.txt"),
            (None, "T.txt"),
        ] {
            assert_eq!(code_file_name("T", language), expected, "{language:?}");
        }
    }

    #[test]
    fn attachments_get_the_extension_of_what_is_stored() {
        for (name, media_type, expected) in [
            ("a.png", "image/png", "a.png"),
            ("a.gif", "image/png", "a.png"),
            ("a.PNG", "image/jpeg", "a.jpg"),
            ("a.JPEG", "image/jpeg", "a.JPEG"),
            ("photo", "image/jpeg", "photo.jpg"),
            ("a.b.rs", "text/plain", "a.b.rs"),
            ("Makefile", "text/plain", "Makefile"),
            (".env", "text/plain", "env"),
            ("Dr. Smith notes", "text/plain", "Dr. Smith notes"),
            ("Shot 10.24.55", "image/png", "Shot 10.24.55.png"),
            ("photo v1.2 final", "image/png", "photo v1.2 final.png"),
            ("../../x.pdf", "application/pdf", "-..-x.pdf"),
        ] {
            let mut file = attachment("aa", name, AttachmentKind::Other);
            file.media_type = media_type.into();
            assert_eq!(attachment_name(&file), expected, "{name}");
        }
    }

    #[test]
    fn numbers_go_before_the_extension() {
        assert_eq!(numbered("main.rs", 2), "main (2).rs");
        assert_eq!(numbered("Makefile", 1), "Makefile (1)");
        assert_eq!(numbered("Dr. Smith", 1), "Dr. Smith (1)");
    }
}
