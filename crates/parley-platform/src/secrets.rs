//! API keys in the OS keychain.
//!
//! Calls block (and may show an OS prompt): run them off the UI thread.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use parley_core::Redacted;

/// Keychain service name; the account is the endpoint id.
const SERVICE: &str = "io.soylent.parley";

pub trait SecretStore: Send + Sync {
    /// `None` if there is no such item.
    fn get(&self, account: &str) -> Result<Option<Redacted<String>>, SecretError>;
    fn set(&self, account: &str, secret: &Redacted<String>) -> Result<(), SecretError>;
    /// Succeeds if there is no such item.
    fn delete(&self, account: &str) -> Result<(), SecretError>;
}

/// Shown to the user; never contains the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    /// No keychain, or access was denied.
    Unavailable(String),
    Other(String),
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(detail) if cfg!(target_os = "linux") => write!(
                f,
                "The keyring (Secret Service) is not accessible: {detail}. Unlock it, or install \
                 one such as GNOME Keyring or KWallet and restart Parley.",
            ),
            Self::Unavailable(detail) => write!(f, "The keychain is not accessible: {detail}"),
            Self::Other(detail) => write!(f, "The keychain reported an error: {detail}"),
        }
    }
}

impl std::error::Error for SecretError {}

impl From<keyring::Error> for SecretError {
    fn from(error: keyring::Error) -> Self {
        use keyring::Error;
        match error {
            // Their text may contain (parts of) the stored bytes.
            Error::BadEncoding(_) | Error::BadDataFormat(..) => {
                Self::Other("the stored key is damaged".to_owned())
            }
            Error::NoStorageAccess(_) | Error::PlatformFailure(_) | Error::NoDefaultStore => {
                Self::Unavailable(error.to_string())
            }
            error => Self::Other(error.to_string()),
        }
    }
}

/// The OS keychain: Keychain, Credential Manager or Secret Service. Each key is
/// read once and then kept in memory, so the OS asks at most once per run.
#[derive(Default)]
pub struct KeyringStore {
    /// Locked during keychain calls: a slow read must not bring back a key that
    /// was replaced meanwhile.
    cache: Mutex<HashMap<String, Redacted<String>>>,
}

impl KeyringStore {
    fn cache(&self) -> MutexGuard<'_, HashMap<String, Redacted<String>>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Single items of the keychain.
trait Items {
    fn read(&self, account: &str) -> Result<Option<String>, SecretError>;
    fn write(&self, account: &str, text: &str) -> Result<(), SecretError>;
    /// Succeeds if there is no such item.
    fn remove(&self, account: &str) -> Result<(), SecretError>;
}

struct Keyring;

impl Keyring {
    fn entry(account: &str) -> Result<keyring::Entry, SecretError> {
        Ok(keyring::Entry::new(SERVICE, account)?)
    }
}

impl Items for Keyring {
    fn read(&self, account: &str) -> Result<Option<String>, SecretError> {
        match Self::entry(account)?.get_password() {
            Ok(text) => Ok(Some(text)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn write(&self, account: &str, text: &str) -> Result<(), SecretError> {
        Ok(Self::entry(account)?.set_password(text)?)
    }

    fn remove(&self, account: &str) -> Result<(), SecretError> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

/// Of an item in UTF-16 units: Windows keeps at most 2560 bytes, and the tokens of a
/// sign-in are often longer.
const MAX_ITEM: usize = if cfg!(windows) { 1280 } else { usize::MAX };

/// Begins an item whose text is in others: followed by their [`SETS`] and number.
const SPLIT: &str = "\u{1}parts:";

/// A new text goes to the other set, so that the old one stays until all is written.
const SETS: [char; 2] = ['a', 'b'];

fn part_account(account: &str, set: char, part: usize) -> String {
    format!("{account}#{set}{part}")
}

/// The set and number of its parts, if an item with this text has some.
fn parts_of(text: &str) -> Option<(char, usize)> {
    let text = text.strip_prefix(SPLIT)?;
    let set = SETS.into_iter().find(|set| text.starts_with(*set))?;
    Some((set, text[1..].parse().ok()?))
}

fn read_whole(items: &impl Items, account: &str) -> Result<Option<String>, SecretError> {
    let Some(text) = items.read(account)? else {
        return Ok(None);
    };
    let Some((set, count)) = parts_of(&text) else {
        return Ok(Some(text));
    };
    (1..=count)
        .map(|part| items.read(&part_account(account, set, part)))
        .collect()
}

/// On errors, the old text stays.
fn write_whole(
    items: &impl Items,
    account: &str,
    text: &str,
    max: usize,
) -> Result<(), SecretError> {
    if max == usize::MAX {
        return items.write(account, text);
    }
    let old = items.read(account)?.and_then(|old| parts_of(&old));
    let set = if old.is_some_and(|(set, _)| set == SETS[0]) {
        SETS[1]
    } else {
        SETS[0]
    };
    let parts = split(text, max);
    let count = if let [_] = parts[..] {
        items.write(account, text)?;
        0
    } else {
        for (index, part) in parts.iter().enumerate() {
            items.write(&part_account(account, set, index + 1), part)?;
        }
        items.write(account, &format!("{SPLIT}{set}{}", parts.len()))?;
        parts.len()
    };
    for other in SETS {
        let kept = if other == set { count } else { 0 };
        if let Err(error) = remove_parts(items, account, other, kept) {
            // The next write or removal tries again.
            tracing::warn!(%error, "cannot remove old parts of a secret");
        }
    }
    Ok(())
}

/// Those after `kept`.
fn remove_parts(
    items: &impl Items,
    account: &str,
    set: char,
    kept: usize,
) -> Result<(), SecretError> {
    let mut last = kept;
    while items.read(&part_account(account, set, last + 1))?.is_some() {
        last += 1;
    }
    // From the end, so that none is left behind a gap.
    for part in (kept + 1..=last).rev() {
        items.remove(&part_account(account, set, part))?;
    }
    Ok(())
}

fn remove_whole(items: &impl Items, account: &str, max: usize) -> Result<(), SecretError> {
    if max != usize::MAX {
        for set in SETS {
            remove_parts(items, account, set, 0)?;
        }
    }
    items.remove(account)
}

/// Into pieces of at most `max` UTF-16 units; at least one.
fn split(text: &str, max: usize) -> Vec<&str> {
    let (mut parts, mut start, mut units) = (vec![], 0, 0);
    for (index, c) in text.char_indices() {
        if units + c.len_utf16() > max {
            parts.push(&text[start..index]);
            (start, units) = (index, 0);
        }
        units += c.len_utf16();
    }
    parts.push(&text[start..]);
    parts
}

impl SecretStore for KeyringStore {
    fn get(&self, account: &str) -> Result<Option<Redacted<String>>, SecretError> {
        let mut cache = self.cache();
        if let Some(secret) = cache.get(account) {
            return Ok(Some(secret.clone()));
        }
        let Some(secret) = read_whole(&Keyring, account)?.map(Redacted::new) else {
            return Ok(None);
        };
        cache.insert(account.to_owned(), secret.clone());
        Ok(Some(secret))
    }

    fn set(&self, account: &str, secret: &Redacted<String>) -> Result<(), SecretError> {
        let mut cache = self.cache();
        write_whole(&Keyring, account, secret.expose(), MAX_ITEM)?;
        cache.insert(account.to_owned(), secret.clone());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), SecretError> {
        let mut cache = self.cache();
        cache.remove(account);
        remove_whole(&Keyring, account, MAX_ITEM)
    }
}

/// Keeps secrets in memory only; for tests.
#[derive(Default)]
pub struct MemorySecretStore {
    secrets: Mutex<HashMap<String, Redacted<String>>>,
    failure: Option<SecretError>,
}

impl MemorySecretStore {
    /// Fails every call with `error`.
    pub fn failing(error: SecretError) -> Self {
        Self {
            failure: Some(error),
            ..Self::default()
        }
    }

    fn secrets(&self) -> Result<MutexGuard<'_, HashMap<String, Redacted<String>>>, SecretError> {
        match &self.failure {
            Some(error) => Err(error.clone()),
            None => Ok(self.secrets.lock().unwrap_or_else(PoisonError::into_inner)),
        }
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, account: &str) -> Result<Option<Redacted<String>>, SecretError> {
        Ok(self.secrets()?.get(account).cloned())
    }

    fn set(&self, account: &str, secret: &Redacted<String>) -> Result<(), SecretError> {
        self.secrets()?.insert(account.to_owned(), secret.clone());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.secrets()?.remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_sets_gets_and_deletes() {
        let store = MemorySecretStore::default();
        let key = Redacted::new("sk-1".to_owned());
        assert_eq!(store.get("a"), Ok(None));
        store.set("a", &key).unwrap();
        assert_eq!(store.get("a"), Ok(Some(key)));
        assert_eq!(store.get("b"), Ok(None));
        store.delete("a").unwrap();
        store.delete("a").unwrap();
        assert_eq!(store.get("a"), Ok(None));
    }

    #[derive(Default)]
    struct FakeItems {
        items: Mutex<HashMap<String, String>>,
        /// Changes that still work.
        left: Mutex<Option<usize>>,
    }

    impl FakeItems {
        fn change(&self) -> Result<MutexGuard<'_, HashMap<String, String>>, SecretError> {
            if let Some(left) = &mut *self.left.lock().unwrap() {
                let less = left.checked_sub(1);
                *left = less.ok_or(SecretError::Unavailable("locked".into()))?;
            }
            Ok(self.items.lock().unwrap())
        }
    }

    impl Items for FakeItems {
        fn read(&self, account: &str) -> Result<Option<String>, SecretError> {
            Ok(self.items.lock().unwrap().get(account).cloned())
        }

        fn write(&self, account: &str, text: &str) -> Result<(), SecretError> {
            assert!(text.encode_utf16().count() <= 10, "{text}");
            self.change()?.insert(account.into(), text.into());
            Ok(())
        }

        fn remove(&self, account: &str) -> Result<(), SecretError> {
            self.change()?.remove(account);
            Ok(())
        }
    }

    #[test]
    fn long_items_are_split() {
        let items = FakeItems::default();
        assert_eq!(read_whole(&items, "a"), Ok(None));
        for (text, count) in [
            ("0123456789", 1),
            ("0123456789abcdefghijklmno", 4),
            // Each of these is two units.
            ("012345678😀😀", 3),
            ("", 1),
        ] {
            write_whole(&items, "a", text, 10).unwrap();
            assert_eq!(read_whole(&items, "a"), Ok(Some(text.to_owned())));
            assert_eq!(items.items.lock().unwrap().len(), count, "{text}");
        }
        write_whole(&items, "a", "0123456789abc", 10).unwrap();
        // A part is missing: as if nothing was stored.
        items.remove("a#a2").unwrap();
        assert_eq!(read_whole(&items, "a"), Ok(None));
    }

    #[test]
    fn a_write_that_fails_half_way_keeps_the_old_text() {
        let (old, new) = ("0123456789abcdefghijklmno", "9876543210zyxwvutsrqponml");
        // Three parts and the item itself; then the three old parts.
        for works in 0..=7 {
            let items = FakeItems::default();
            write_whole(&items, "a", old, 10).unwrap();
            *items.left.lock().unwrap() = Some(works);
            let is_written = write_whole(&items, "a", new, 10).is_ok();
            assert_eq!(is_written, works >= 4, "{works}");
            let text = if is_written { new } else { old };
            assert_eq!(read_whole(&items, "a"), Ok(Some(text.to_owned())));
            *items.left.lock().unwrap() = None;
            // Nothing is left behind.
            remove_whole(&items, "a", 10).unwrap();
            assert!(items.items.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn missing_keychain_is_named() {
        let boxed = |text: &str| Box::<dyn std::error::Error + Send + Sync>::from(text.to_owned());
        for error in [
            keyring::Error::NoStorageAccess(boxed("locked")),
            keyring::Error::PlatformFailure(boxed("no bus")),
            keyring::Error::NoDefaultStore,
        ] {
            let store = MemorySecretStore::failing(error.into());
            let error = store
                .set("a", &Redacted::new("sk-1".to_owned()))
                .unwrap_err();
            assert!(matches!(error, SecretError::Unavailable(_)), "{error:?}");
            let text = error.to_string();
            if cfg!(target_os = "linux") {
                assert!(text.contains("Secret Service"), "{text}");
            } else {
                assert!(text.starts_with("The keychain is not accessible"), "{text}");
            }
        }
    }

    #[test]
    fn errors_do_not_contain_the_stored_bytes() {
        let error = SecretError::from(keyring::Error::BadEncoding(b"sk-1\xff".to_vec()));
        assert_eq!(
            error.to_string(),
            "The keychain reported an error: the stored key is damaged"
        );
    }

    /// Manual: `cargo test -p parley-platform keychain -- --ignored`. Uses the
    /// real keychain and may show a prompt.
    #[test]
    #[ignore = "uses the OS keychain"]
    fn keychain_round_trip() {
        let account = "parley-manual-test";
        let key = Redacted::new("not-a-real-key".to_owned());
        KeyringStore::default().set(account, &key).unwrap();
        assert_eq!(KeyringStore::default().get(account), Ok(Some(key)));
        KeyringStore::default().delete(account).unwrap();
        assert_eq!(KeyringStore::default().get(account), Ok(None));
    }
}
