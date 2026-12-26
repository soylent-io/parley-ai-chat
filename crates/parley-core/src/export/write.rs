//! Writing files: complete or not at all.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use tempfile::NamedTempFile;

use super::json::session_json;
use super::markdown::session_markdown;
use super::names::numbered;
use super::{Format, SessionExport, attachment_name};
use crate::domain::{Attachment, AttachmentId};

/// Where a file goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Chosen by the user, who was asked about replacing a file.
    File(PathBuf),
    /// This name in this folder, or a free one like it.
    In(PathBuf, String),
}

impl Target {
    /// Runs `write` with the path of the file. In a folder the name is taken
    /// before: another file may be saved at the same time.
    fn with_path(&self, write: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<PathBuf> {
        let (dir, name) = match self {
            Self::File(path) => return write(path).map(|()| path.clone()),
            Self::In(dir, name) => (dir, name),
        };
        fs::create_dir_all(dir)?;
        let others = (1..).map(|number| numbered(name, number));
        for name in std::iter::once(name.clone()).chain(others) {
            let path = dir.join(name);
            // Windows has another error for a folder with this name.
            if path.symlink_metadata().is_ok() {
                continue;
            }
            match File::create_new(&path) {
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
            return match write(&path) {
                Ok(()) => Ok(path),
                Err(error) => {
                    let _ = fs::remove_file(&path);
                    Err(error)
                }
            };
        }
        unreachable!("there is always a free number")
    }
}

/// Returns the path of the file.
pub fn write_file(target: &Target, contents: impl Read) -> io::Result<PathBuf> {
    target.with_path(|path| write(path, contents, || false))
}

/// Leaves no file and is an error if `cancelled` is set before the end.
pub fn write_unless(
    cancelled: &AtomicBool,
    target: &Target,
    contents: impl Read,
) -> io::Result<PathBuf> {
    target.with_path(|path| write(path, contents, || cancelled.load(Ordering::Relaxed)))
}

/// Writes the attachments into a folder next to the file, then the file.
/// `source` is where an attachment is stored.
pub fn write_session(
    target: &Target,
    export: &SessionExport,
    format: Format,
    source: impl Fn(&Attachment) -> PathBuf,
) -> io::Result<PathBuf> {
    target.with_path(|path| {
        let mut files = Files::next_to(path)?;
        let result = files.write_all(export, source).and_then(|paths| {
            let text = match format {
                Format::Markdown => session_markdown(export, &paths),
                Format::Json => session_json(export, &paths),
            };
            write(path, text.as_bytes(), || false)
        });
        if result.is_err() {
            files.remove();
        }
        result
    })
}

/// Into a temporary file that then gets the name.
fn write(path: &Path, mut contents: impl Read, is_cancelled: impl Fn() -> bool) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidFilename))?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".parley-");
    // Like other new files; temporary ones are private.
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    let mut file: NamedTempFile = builder.tempfile_in(dir)?;
    io::copy(&mut contents, &mut file)?;
    // Shows on network drives that there was no space. Some cannot do it.
    if let Err(error) = file.as_file().sync_all()
        && matches!(
            error.kind(),
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
        )
    {
        return Err(error);
    }
    if is_cancelled() {
        return Err(io::Error::other("cancelled"));
    }
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// The folder with the attachments of an export.
struct Files {
    dir: PathBuf,
    /// The folder's name.
    name: String,
    created_dir: bool,
    /// Not those that were already there.
    created: Vec<PathBuf>,
    /// In lower case: not every file system tells them apart.
    taken: HashSet<String>,
}

impl Files {
    fn next_to(path: &Path) -> io::Result<Self> {
        let stem = path
            .file_stem()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidFilename))?;
        let name = format!("{}_files", stem.to_string_lossy());
        Ok(Self {
            dir: path.with_file_name(&name),
            name,
            created_dir: false,
            created: Vec::new(),
            taken: HashSet::new(),
        })
    }

    /// The paths relative to the export. An attachment whose stored file is gone
    /// has none.
    fn write_all(
        &mut self,
        export: &SessionExport,
        source: impl Fn(&Attachment) -> PathBuf,
    ) -> io::Result<BTreeMap<AttachmentId, String>> {
        let mut paths = BTreeMap::new();
        // By contents and name.
        let mut written: HashMap<(&str, String), String> = HashMap::new();
        let messages = export.messages.iter();
        for file in messages.flat_map(|message| export.attachments_of(message)) {
            let name = attachment_name(file);
            let key = (file.sha256.as_str(), name.clone());
            if let Some(path) = written.get(&key) {
                paths.insert(file.id, path.clone());
                continue;
            }
            let source = source(file);
            if !source.is_file() {
                tracing::warn!(attachment = %file.id, "a stored attachment is missing");
                continue;
            }
            let name = self.add(&name, &source)?;
            let path = format!("{}/{name}", self.name);
            written.insert(key, path.clone());
            paths.insert(file.id, path);
        }
        Ok(paths)
    }

    /// Copies the file under this name or, if another file has it, a similar one.
    fn add(&mut self, name: &str, source: &Path) -> io::Result<String> {
        if !self.created_dir && !self.dir.is_dir() {
            match fs::create_dir(&self.dir) {
                Ok(()) => self.created_dir = true,
                // By another export at the same time.
                Err(_) if self.dir.is_dir() => {}
                Err(error) => return Err(error),
            }
        }
        let others = (2..).map(|number| numbered(name, number));
        for name in std::iter::once(name.to_owned()).chain(others) {
            if !self.taken.insert(name.to_lowercase()) {
                continue;
            }
            let path = self.dir.join(&name);
            if path.symlink_metadata().is_err() {
                write(&path, File::open(source)?, || false)?;
                self.created.push(path);
                return Ok(name);
            }
            // From an earlier export.
            if has_same_contents(&path, source).unwrap_or(false) {
                return Ok(name);
            }
        }
        unreachable!("there is always a free number")
    }

    /// After a failure. What cannot be removed stays.
    fn remove(&self) {
        for path in &self.created {
            let _ = fs::remove_file(path);
        }
        if self.created_dir {
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

fn has_same_contents(a: &Path, b: &Path) -> io::Result<bool> {
    let (of_a, of_b) = (fs::metadata(a)?, fs::metadata(b)?);
    if !of_a.is_file() || of_a.len() != of_b.len() {
        return Ok(false);
    }
    // Attachments are small.
    Ok(fs::read(a)? == fs::read(b)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::samples;

    fn names(dir: &Path) -> Vec<String> {
        let entries = fs::read_dir(dir).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Attachment contents by hash, like in the store.
    fn stored(dir: &Path) -> impl Fn(&Attachment) -> PathBuf {
        let dir = dir.join("stored");
        fs::create_dir_all(&dir).unwrap();
        for sha256 in ["aa", "bb", "cc"] {
            fs::write(dir.join(sha256), format!("contents {sha256}")).unwrap();
        }
        move |file| dir.join(&file.sha256)
    }

    #[test]
    fn files_get_free_names_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        // Is created.
        let target = Target::In(dir.path().join("new"), "main.rs".into());
        let first = write_file(&target, &b"1"[..]).unwrap();
        let second = write_file(&target, &b"2"[..]).unwrap();
        assert_eq!(names(&dir.path().join("new")), ["main (1).rs", "main.rs"]);
        assert_eq!(fs::read(first).unwrap(), b"1");
        assert_eq!(fs::read(second).unwrap(), b"2");
    }

    #[test]
    fn cancelled_files_are_not_left() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        fs::write(&old, "old").unwrap();
        let cancelled = AtomicBool::new(true);
        for target in [
            Target::File(old.clone()),
            Target::In(dir.path().into(), "new".into()),
        ] {
            write_unless(&cancelled, &target, &b"text"[..]).unwrap_err();
        }
        assert_eq!(names(dir.path()), ["old"]);
        assert_eq!(fs::read_to_string(old).unwrap(), "old");
    }

    #[cfg(unix)]
    #[test]
    fn what_cannot_be_read_is_not_reused() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink("nowhere", &link).unwrap();
        let mut files = Files::next_to(&dir.path().join("A.md")).unwrap();
        fs::create_dir(&files.dir).unwrap();
        fs::rename(&link, files.dir.join("a.txt")).unwrap();
        let source = dir.path().join("source");
        fs::write(&source, "text").unwrap();
        assert_eq!(files.add("a.txt", &source).unwrap(), "a (2).txt");
    }

    #[test]
    fn files_saved_at_the_same_time_get_their_own_names() {
        let dir = tempfile::tempdir().unwrap();
        let target = Target::In(dir.path().into(), "a.txt".into());
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| write_file(&target, &b"text"[..]).unwrap());
            }
        });
        assert_eq!(names(dir.path()).len(), 8);
    }

    #[test]
    fn a_chosen_file_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "old").unwrap();
        let source = dir.path().join("source");
        fs::write(&source, "new").unwrap();
        let target = Target::File(path.clone());
        assert_eq!(
            write_file(&target, File::open(&source).unwrap()).unwrap(),
            path
        );
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(names(dir.path()), ["a.txt", "source"]);
    }

    #[cfg(unix)]
    #[test]
    fn new_files_have_ordinary_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode();
        let ordinary = dir.path().join("a");
        fs::write(&ordinary, "").unwrap();
        let path = write_file(&Target::File(dir.path().join("b")), &b""[..]).unwrap();
        assert_eq!(mode(&path), mode(&ordinary));
    }

    #[test]
    fn attachments_go_into_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let source = stored(dir.path());
        let out = dir.path().join("out");
        let target = Target::In(out.clone(), "Parser.md".into());
        let export = samples::chat();
        for (format, name) in [
            (Format::Markdown, "Parser.md"),
            (Format::Json, "Parser.json"),
        ] {
            let target = match format {
                Format::Markdown => target.clone(),
                Format::Json => Target::File(out.join(name)),
            };
            let path = write_session(&target, &export, format, &source).unwrap();
            assert_eq!(path, out.join(name));
            let text = fs::read_to_string(path).unwrap();
            assert!(text.contains("Parser_files/my shot (2).png"), "{text}");
        }
        // The second export found the files of the first one.
        assert_eq!(names(&out), ["Parser.json", "Parser.md", "Parser_files"]);
        let files = out.join("Parser_files");
        assert_eq!(
            names(&files),
            ["my shot (2).png", "my shot.png", "notes.txt"]
        );
        let contents = |name| fs::read_to_string(files.join(name)).unwrap();
        assert_eq!(contents("my shot.png"), "contents aa");
        assert_eq!(contents("my shot (2).png"), "contents bb");
    }

    #[test]
    fn files_of_the_user_are_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let source = stored(dir.path());
        let files = dir.path().join("P_files");
        fs::create_dir(&files).unwrap();
        fs::write(files.join("my shot.png"), "mine").unwrap();
        let target = Target::File(dir.path().join("P.md"));
        write_session(&target, &samples::chat(), Format::Markdown, source).unwrap();
        assert_eq!(fs::read(files.join("my shot.png")).unwrap(), b"mine");
        assert_eq!(
            names(&files),
            [
                "my shot (2).png",
                "my shot (3).png",
                "my shot.png",
                "notes.txt"
            ]
        );
    }

    #[test]
    fn no_folder_without_attachments() {
        let dir = tempfile::tempdir().unwrap();
        let mut export = samples::chat();
        export.messages.remove(0);
        let target = Target::File(dir.path().join("P.json"));
        write_session(&target, &export, Format::Json, |_| unreachable!()).unwrap();
        assert_eq!(names(dir.path()), ["P.json"]);
    }

    #[test]
    fn a_missing_attachment_does_not_stop_the_export() {
        let dir = tempfile::tempdir().unwrap();
        let target = Target::File(dir.path().join("P.md"));
        let path = write_session(&target, &samples::chat(), Format::Markdown, |_| {
            dir.path().join("gone")
        });
        let text = fs::read_to_string(path.unwrap()).unwrap();
        assert!(text.contains("notes.txt (file missing)"));
        assert_eq!(names(dir.path()), ["P.md"]);
    }

    #[test]
    fn a_failure_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let source = stored(dir.path());
        // A folder has the name of the export.
        fs::create_dir_all(dir.path().join("P.md/x")).unwrap();
        let target = Target::File(dir.path().join("P.md"));
        let result = write_session(&target, &samples::chat(), Format::Markdown, source);
        assert!(result.is_err());
        assert_eq!(names(dir.path()), ["P.md", "stored"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_folder_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let set = |mode| fs::set_permissions(dir.path(), fs::Permissions::from_mode(mode));
        set(0o500).unwrap();
        let is_root = File::create(dir.path().join("probe")).is_ok();
        let result = write_file(&Target::File(dir.path().join("a")), &b"a"[..]);
        set(0o700).unwrap();
        if !is_root {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        }
    }
}
