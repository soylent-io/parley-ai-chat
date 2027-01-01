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

/// Begins an item whose text is in this many others.
const SPLIT: &str = "\u{1}parts:";

fn part_account(account: &str, part: usize) -> String {
    format!("{account}#{part}")
}

/// In how many parts an item with this text is.
fn part_count(text: Option<&str>) -> usize {
    let count = text.and_then(|text| text.strip_prefix(SPLIT)?.parse().ok());
    count.unwrap_or(0)
}

fn stored_parts(items: &impl Items, account: &str, max: usize) -> Result<usize, SecretError> {
    if max == usize::MAX {
        // No need to read it.
        return Ok(0);
    }
    Ok(part_count(items.read(account)?.as_deref()))
}

fn read_whole(items: &impl Items, account: &str) -> Result<Option<String>, SecretError> {
    let text = items.read(account)?;
    let count = part_count(text.as_deref());
    if count == 0 {
        return Ok(text);
    }
    (1..=count)
        .map(|part| items.read(&part_account(account, part)))
        .collect()
}

fn write_whole(
    items: &impl Items,
    account: &str,
    text: &str,
    max: usize,
) -> Result<(), SecretError> {
    let old = stored_parts(items, account, max)?;
    let parts = split(text, max);
    let new = if let [_] = parts[..] {
        items.write(account, text)?;
        0
    } else {
        for (index, part) in parts.iter().enumerate() {
            items.write(&part_account(account, index + 1), part)?;
        }
        items.write(account, &format!("{SPLIT}{}", parts.len()))?;
        parts.len()
    };
    remove_parts(items, account, new, old, max)
}

/// Those after `kept`, also if they are more than the `known` ones: a write may have
/// failed half way.
fn remove_parts(
    items: &impl Items,
    account: &str,
    kept: usize,
    known: usize,
    max: usize,
) -> Result<(), SecretError> {
    let mut last = kept.max(known);
    while max != usize::MAX && items.read(&part_account(account, last + 1))?.is_some() {
        last += 1;
    }
    // From the end, so that none is left behind a gap.
    for part in (kept + 1..=last).rev() {
        items.remove(&part_account(account, part))?;
    }
    Ok(())
}

fn remove_whole(items: &impl Items, account: &str, max: usize) -> Result<(), SecretError> {
    let known = stored_parts(items, account, max)?;
    remove_parts(items, account, 0, known, max)?;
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
    struct FakeItems(Mutex<HashMap<String, String>>);

    impl Items for FakeItems {
        fn read(&self, account: &str) -> Result<Option<String>, SecretError> {
            Ok(self.0.lock().unwrap().get(account).cloned())
        }

        fn write(&self, account: &str, text: &str) -> Result<(), SecretError> {
            assert!(text.encode_utf16().count() <= 10, "{text}");
            self.0.lock().unwrap().insert(account.into(), text.into());
            Ok(())
        }

        fn remove(&self, account: &str) -> Result<(), SecretError> {
            self.0.lock().unwrap().remove(account);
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
            assert_eq!(items.0.lock().unwrap().len(), count, "{text}");
        }
        write_whole(&items, "a", "0123456789abc", 10).unwrap();
        // A part is missing: as if nothing was stored.
        items.remove("a#2").unwrap();
        assert_eq!(read_whole(&items, "a"), Ok(None));
        // Of a write that failed half way.
        for part in ["a#1", "a#2", "a#3"] {
            items.write(part, "x").unwrap();
        }
        remove_whole(&items, "a", 10).unwrap();
        assert!(items.0.lock().unwrap().is_empty());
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
