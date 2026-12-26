//! The system's file dialogs.

use std::path::{Path, PathBuf};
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

    /// Asks where to save a file, starting in `dir` with `name`; also asks before
    /// a file is replaced. `None` if it is cancelled. To be called on the main
    /// thread.
    fn save_file(
        &self,
        title: &str,
        dir: &Path,
        name: &str,
        parent: &dyn Parent,
    ) -> BoxFuture<'static, Option<PathBuf>>;

    /// Lets the user choose a folder, starting in `dir`. To be called on the main
    /// thread.
    fn pick_folder(
        &self,
        title: &str,
        dir: &Path,
        parent: &dyn Parent,
    ) -> BoxFuture<'static, Option<PathBuf>>;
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

    fn save_file(
        &self,
        title: &str,
        dir: &Path,
        name: &str,
        parent: &dyn Parent,
    ) -> BoxFuture<'static, Option<PathBuf>> {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_directory(dir)
            .set_file_name(name)
            .set_parent(parent);
        // Windows adds the extension to a name typed without one.
        #[cfg(windows)]
        let dialog = match Path::new(name).extension().and_then(|e| e.to_str()) {
            Some(extension) => dialog.add_filter(extension.to_uppercase(), &[extension]),
            None => dialog,
        };
        let picked = dialog.save_file();
        let path = picked.map(|file| file.map(|file| file.path().to_owned()));
        path.boxed()
    }

    fn pick_folder(
        &self,
        title: &str,
        dir: &Path,
        parent: &dyn Parent,
    ) -> BoxFuture<'static, Option<PathBuf>> {
        let picked = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_directory(dir)
            .set_parent(parent)
            .pick_folder();
        let path = picked.map(|folder| folder.map(|folder| folder.path().to_owned()));
        path.boxed()
    }
}

/// Answers with fixed paths (tests).
#[derive(Debug, Default)]
pub struct FakeFileDialog {
    pub files: Mutex<Vec<PathBuf>>,
    /// The folder to save in, with the suggested name, or to choose; `None`
    /// cancels.
    pub folder: Mutex<Option<PathBuf>>,
    /// Where the last dialog started, and the suggested name.
    pub asked: Mutex<Option<(PathBuf, String)>>,
}

impl FakeFileDialog {
    fn answer(&self, dir: &Path, name: &str) -> Option<PathBuf> {
        if let Ok(mut asked) = self.asked.lock() {
            *asked = Some((dir.to_owned(), name.to_owned()));
        }
        self.folder.lock().ok()?.clone()
    }
}

impl FileDialog for FakeFileDialog {
    fn pick_files(&self, _title: &str, _parent: &dyn Parent) -> BoxFuture<'static, Vec<PathBuf>> {
        let files = self.files.lock().map(|files| files.clone());
        ready(files.unwrap_or_default()).boxed()
    }

    fn save_file(
        &self,
        _title: &str,
        dir: &Path,
        name: &str,
        _parent: &dyn Parent,
    ) -> BoxFuture<'static, Option<PathBuf>> {
        let folder = self.answer(dir, name);
        ready(folder.map(|folder| folder.join(name))).boxed()
    }

    fn pick_folder(
        &self,
        _title: &str,
        dir: &Path,
        _parent: &dyn Parent,
    ) -> BoxFuture<'static, Option<PathBuf>> {
        ready(self.answer(dir, "")).boxed()
    }
}
