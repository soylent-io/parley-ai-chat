//! The system's file dialogs.

use std::path::PathBuf;
use std::sync::Mutex;

use futures::FutureExt;
use futures::future::{BoxFuture, ready};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

/// The window a dialog belongs to.
pub trait Parent: HasWindowHandle + HasDisplayHandle {}

impl<T: HasWindowHandle + HasDisplayHandle + ?Sized> Parent for T {}

pub trait FileDialog: Send + Sync {
    /// Opens a dialog to choose any number of files; none if it is cancelled. To
    /// be called on the main thread.
    fn pick_files(&self, title: &str, parent: &dyn Parent) -> BoxFuture<'static, Vec<PathBuf>>;
}

/// The native dialogs; on Linux those of the XDG portal.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemFileDialog;

impl FileDialog for SystemFileDialog {
    fn pick_files(&self, title: &str, parent: &dyn Parent) -> BoxFuture<'static, Vec<PathBuf>> {
        let picked = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_parent(parent)
            .pick_files();
        let paths = picked.map(|files| {
            let files = files.unwrap_or_default().into_iter();
            files.map(|file| file.path().to_owned()).collect()
        });
        paths.boxed()
    }
}

/// Answers with fixed paths (tests).
#[derive(Debug, Default)]
pub struct FakeFileDialog {
    pub files: Mutex<Vec<PathBuf>>,
}

impl FileDialog for FakeFileDialog {
    fn pick_files(&self, _title: &str, _parent: &dyn Parent) -> BoxFuture<'static, Vec<PathBuf>> {
        let files = self.files.lock().map(|files| files.clone());
        ready(files.unwrap_or_default()).boxed()
    }
}
