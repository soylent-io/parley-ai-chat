//! Opens links in the user's browser.

use std::io;

/// Opens an `http`, `https` or `mailto` link with the default app; other
/// schemes could start programs and are refused. Blocking.
pub fn open_url(url: &str) -> io::Result<()> {
    if !is_allowed(url) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a web or mail link",
        ));
    }
    opener::open_browser(url).map_err(io::Error::other)
}

fn is_allowed(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        ["http", "https", "mailto"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    })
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
            assert!(is_allowed(url), "{url}");
        }
        for url in ["file:///etc/passwd", "/bin/sh", "calc.exe", "", "-a", "x:y"] {
            assert_eq!(
                open_url(url).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{url}"
            );
        }
    }
}
