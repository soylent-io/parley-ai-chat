//! A Typst world with a fixed set of files.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};

use crate::fonts::Fonts;

static LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));

/// Bundled for `import "/mitex/formula.typ"`.
static MITEX: LazyLock<Vec<Source>> = LazyLock::new(|| {
    [
        (
            "/mitex/formula.typ",
            include_str!("../assets/mitex/formula.typ"),
        ),
        (
            "/mitex/prelude.typ",
            include_str!("../assets/mitex/prelude.typ"),
        ),
        (
            "/mitex/standard.typ",
            include_str!("../assets/mitex/standard.typ"),
        ),
    ]
    .map(|(path, text)| Source::new(file_id(path), text.into()))
    .into()
});

/// Serves only the files it was given and those in `/mitex`. There are no
/// packages, no network and no file system.
pub struct FixedWorld {
    fonts: Arc<Fonts>,
    main: FileId,
    sources: HashMap<FileId, Source>,
    files: HashMap<FileId, Bytes>,
    /// For tests: whether something tried to read a file.
    refused: Mutex<Vec<String>>,
}

impl FixedWorld {
    /// `main` is the text of the document at `path`.
    pub fn new(fonts: Arc<Fonts>, path: &'static str, main: &str) -> Self {
        let main = Source::new(file_id(path), main.into());
        let id = main.id();
        let sources = MITEX.iter().cloned().chain([main]);
        Self {
            fonts,
            main: id,
            sources: sources.map(|source| (source.id(), source)).collect(),
            files: HashMap::new(),
            refused: Mutex::default(),
        }
    }

    /// Typst never forgets a path, so use the same ones for every document.
    #[must_use]
    pub fn with_file(mut self, path: &str, contents: Bytes) -> Self {
        self.set_file(path, contents);
        self
    }

    pub fn set_file(&mut self, path: &str, contents: Bytes) {
        self.files.insert(file_id(path), contents);
    }

    /// Files the document asked for in vain.
    pub fn refused(&self) -> Vec<String> {
        let refused = self.refused.lock();
        refused.unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn refuse(&self, id: FileId) -> FileError {
        let path = id.get().vpath().get_with_slash().to_owned();
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        refused.push(path.clone());
        FileError::NotFound(path.into())
    }
}

/// `path` starts with a slash and has only plain segments.
fn file_id(path: &str) -> FileId {
    let path = VirtualPath::new(path).expect("a valid path");
    FileId::new(RootedPath::new(VirtualRoot::Project, path))
}

impl World for FixedWorld {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        let source = self.sources.get(&id).cloned();
        source.ok_or_else(|| self.refuse(id))
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let file = self.files.get(&id).cloned();
        file.ok_or_else(|| self.refuse(id))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }

    /// Not known: documents get their dates as data.
    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

#[cfg(test)]
mod tests {
    use typst_layout::PagedDocument;

    use super::*;

    fn compile(main: &str) -> (Result<(), String>, Vec<String>) {
        let world = FixedWorld::new(Arc::new(Fonts::embedded()), "/main.typ", main)
            .with_file("/data.json", Bytes::new(b"[1]"));
        let output = typst::compile::<PagedDocument>(&world).output;
        let result = output.map(drop).map_err(|e| e[0].message.to_string());
        (result, world.refused())
    }

    #[test]
    fn known_files_are_served() {
        let (result, refused) = compile(
            "#import \"/mitex/formula.typ\": formula\n\
             #assert(json(\"/data.json\") == (1,))",
        );
        assert_eq!(result, Ok(()));
        assert_eq!(refused, [""; 0]);
    }

    #[test]
    fn everything_else_is_refused() {
        for main in [
            "#read(\"/etc/passwd\")",
            "#read(\"data.txt\")",
            "#include \"/other.typ\"",
            "#import \"/mitex/other.typ\"",
            "#import \"@preview/mitex:0.2.4\": *",
        ] {
            let (result, refused) = compile(main);
            assert!(result.is_err(), "{main}");
            assert_eq!(refused.len(), 1, "{main}: {refused:?}");
        }
    }
}
