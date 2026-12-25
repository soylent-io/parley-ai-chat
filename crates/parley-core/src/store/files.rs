//! Attachment contents: files named by their SHA-256 in one directory.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read, Write as _};
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::AttachmentSource;

const TEMP_PREFIX: &str = ".tmp-";

#[derive(Debug, Clone)]
pub(super) struct AttachmentFiles {
    dir: PathBuf,
}

/// Contents written under a temporary name; dropping it deletes the file.
pub(super) struct Staged {
    file: NamedTempFile,
    pub sha256: String,
    pub byte_size: u64,
}

impl AttachmentFiles {
    pub fn create(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    pub fn path(&self, sha256: &str) -> PathBuf {
        self.dir.join(sha256)
    }

    pub fn stage(&self, source: AttachmentSource) -> io::Result<Staged> {
        match source {
            AttachmentSource::Bytes(bytes) => self.stage_from(bytes.as_slice()),
            AttachmentSource::Path(path) => self.stage_from(File::open(path)?),
        }
    }

    fn stage_from(&self, mut source: impl Read) -> io::Result<Staged> {
        let mut file = tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .tempfile_in(&self.dir)?;
        let mut hash = Sha256::new();
        let mut byte_size = 0;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = match source.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            hash.update(&buffer[..read]);
            file.write_all(&buffer[..read])?;
            byte_size += read as u64;
        }
        file.as_file().sync_all()?;
        let sha256 = hash
            .finalize()
            .iter()
            .fold(String::with_capacity(64), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            });
        Ok(Staged {
            file,
            sha256,
            byte_size,
        })
    }

    /// Moves the contents to their final name unless they are already there.
    pub fn publish(&self, staged: Staged) -> io::Result<()> {
        let path = self.path(&staged.sha256);
        if !path.try_exists()? {
            staged.file.persist(path).map_err(|e| e.error)?;
            // The new name must be on disk before the row; not all file systems
            // can do this.
            #[cfg(unix)]
            let _ = File::open(&self.dir).and_then(|dir| dir.sync_all());
        }
        Ok(())
    }

    /// Returns whether the file is gone. A failure is only logged: the next
    /// sweep tries again (Windows cannot delete a file another program uses).
    pub fn remove(&self, name: &str) -> bool {
        match fs::remove_file(self.path(name)) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => true,
            Err(error) => {
                tracing::warn!(file = name, %error, "attachment file not removed");
                false
            }
        }
    }

    /// Removes temporary files and those not in `referenced`; returns how many.
    /// Files the store did not create stay.
    pub fn sweep(&self, referenced: &HashSet<String>) -> io::Result<usize> {
        let mut removed = 0;
        for entry in fs::read_dir(&self.dir)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else { continue };
            let unused =
                name.starts_with(TEMP_PREFIX) || (is_sha256(name) && !referenced.contains(name));
            if unused && self.remove(name) {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

fn is_sha256(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}
