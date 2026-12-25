//! Opens links in the user's browser.

use std::io;
use std::sync::Mutex;

pub trait Opener: Send + Sync {
    /// Opens an `http`, `https` or `mailto` link with the default app; other
    /// schemes could start programs and are refused. Blocking.
    fn open_url(&self, url: &str) -> io::Result<()>;
}

/// The default browser and mail app.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemOpener;

impl Opener for SystemOpener {
    fn open_url(&self, url: &str) -> io::Result<()> {
        if !is_allowed(url) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a web or mail link",
            ));
        }
        opener::open_browser(url).map_err(io::Error::other)
    }
}

/// Records the links instead of opening them (tests).
#[derive(Debug, Default)]
pub struct RecordingOpener {
    pub opened: Mutex<Vec<String>>,
    /// Report a failure.
    pub fails: bool,
}

impl Opener for RecordingOpener {
    fn open_url(&self, url: &str) -> io::Result<()> {
        if let Ok(mut opened) = self.opened.lock() {
            opened.push(url.to_owned());
        }
        if self.fails {
            Err(io::ErrorKind::NotFound.into())
        } else {
            Ok(())
        }
    }
}

/// Whether [`Opener::open_url`] opens links like this one.
pub fn is_allowed(url: &str) -> bool {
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
                SystemOpener.open_url(url).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{url}"
            );
        }
    }
}
