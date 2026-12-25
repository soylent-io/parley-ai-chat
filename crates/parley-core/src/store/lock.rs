//! Keeps a second process out of the store.

use std::fs::{File, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

use super::{Result, StoreError, open_private};

/// Longer than an instance that is quitting may still run.
pub(super) const WAIT: Duration = Duration::from_secs(10);
const RETRY_INTERVAL: Duration = Duration::from_millis(100);

/// Locks the file until the result is dropped or the process ends. Waits up to
/// `wait` for another holder.
pub(super) fn acquire(path: &Path, wait: Duration) -> Result<File> {
    // Private: whoever can open the file can lock it.
    let file = open_private(path)?;
    let deadline = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() >= deadline => {
                return Err(StoreError::InUse);
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(RETRY_INTERVAL),
            // Some network file systems have no locks.
            Err(TryLockError::Error(error)) => {
                tracing::warn!(%error, "chat store not locked");
                return Ok(file);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_holder_waits_then_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lock");
        let first = acquire(&path, Duration::ZERO).unwrap();
        assert!(matches!(
            acquire(&path, Duration::ZERO),
            Err(StoreError::InUse)
        ));

        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(first);
        });
        acquire(&path, WAIT).unwrap();
        release.join().unwrap();
    }
}
