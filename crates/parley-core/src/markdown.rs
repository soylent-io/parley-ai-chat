//! What the chat and the exports read from Markdown in the same way.

/// Links that may be opened: web and mail.
pub fn is_allowed_link(url: &str) -> bool {
    is_web_link(url) || has_scheme(url, &["mailto"])
}

pub fn is_web_link(url: &str) -> bool {
    has_scheme(url, &["http", "https"])
}

fn has_scheme(url: &str, allowed: &[&str]) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        allowed
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    })
}

/// The language in what follows a code fence, as in "rust,ignore" or "js {1,3}";
/// may be empty.
pub fn code_language(info: &str) -> &str {
    let is_end = |c: char| c.is_whitespace() || matches!(c, ',' | '{' | ':');
    info.split(is_end).next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_mail_links() {
        for url in [
            "https://example.com",
            "HTTP://example.com",
            "mailto:a@example.com",
        ] {
            assert!(is_allowed_link(url), "{url}");
        }
        for url in ["file:///etc/passwd", "/bin/sh", "calc.exe", "", "-a", "x:y"] {
            assert!(!is_allowed_link(url), "{url}");
        }
    }

    #[test]
    fn languages() {
        for (info, expected) in [
            ("rust", "rust"),
            ("rust,ignore", "rust"),
            ("js {1,3}", "js"),
            ("rust:src/main.rs", "rust"),
            ("", ""),
        ] {
            assert_eq!(code_language(info), expected, "{info}");
        }
    }
}
