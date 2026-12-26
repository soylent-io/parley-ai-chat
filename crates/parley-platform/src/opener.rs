//! Opens links in the user's browser and shows files in the file manager.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use parley_core::markdown::is_allowed_link;
use parley_core::os::Os;

pub trait Opener: Send + Sync {
    /// Opens an `http`, `https` or `mailto` link with the default app; other
    /// schemes could start programs and are refused. Blocking.
    fn open_url(&self, url: &str) -> io::Result<()>;

    /// Shows a file, selected, in the file manager; on Linux only its folder if
    /// the file manager cannot do that. Blocking.
    fn reveal(&self, path: &Path) -> io::Result<()>;
}

/// What the button for [`Opener::reveal`] says.
pub const fn reveal_label(os: Os) -> &'static str {
    match os {
        Os::MacOs => "Reveal in Finder",
        Os::Windows => "Show in Explorer",
        Os::Linux => "Show in folder",
    }
}

/// The default browser and mail app.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemOpener;

impl Opener for SystemOpener {
    fn open_url(&self, url: &str) -> io::Result<()> {
        if !is_allowed_link(url) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a web or mail link",
            ));
        }
        opener::open_browser(url).map_err(io::Error::other)
    }

    fn reveal(&self, path: &Path) -> io::Result<()> {
        // Not every file manager reports it.
        path.metadata()?;
        opener::reveal(path).map_err(io::Error::other)
    }
}

/// Records the links instead of opening them (tests).
#[derive(Debug, Default)]
pub struct RecordingOpener {
    pub opened: Mutex<Vec<String>>,
    pub revealed: Mutex<Vec<PathBuf>>,
    /// Report a failure.
    pub fails: bool,
}

impl Opener for RecordingOpener {
    fn open_url(&self, url: &str) -> io::Result<()> {
        if let Ok(mut opened) = self.opened.lock() {
            opened.push(url.to_owned());
        }
        self.result()
    }

    fn reveal(&self, path: &Path) -> io::Result<()> {
        if let Ok(mut revealed) = self.revealed.lock() {
            revealed.push(path.to_owned());
        }
        self.result()
    }
}

impl RecordingOpener {
    fn result(&self) -> io::Result<()> {
        if self.fails {
            Err(io::ErrorKind::NotFound.into())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_labels() {
        assert_eq!(reveal_label(Os::MacOs), "Reveal in Finder");
        assert_eq!(reveal_label(Os::Windows), "Show in Explorer");
        assert_eq!(reveal_label(Os::Linux), "Show in folder");
    }

    #[test]
    fn a_missing_file_is_not_revealed() {
        let dir = tempfile::tempdir().unwrap();
        let error = SystemOpener.reveal(&dir.path().join("a")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn other_links_are_not_opened() {
        for url in ["file:///etc/passwd", "/bin/sh", "calc.exe"] {
            assert_eq!(
                SystemOpener.open_url(url).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{url}"
            );
        }
    }
}
