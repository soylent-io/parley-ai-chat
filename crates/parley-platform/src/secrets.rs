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

fn entry(account: &str) -> Result<keyring::Entry, SecretError> {
    Ok(keyring::Entry::new(SERVICE, account)?)
}

impl SecretStore for KeyringStore {
    fn get(&self, account: &str) -> Result<Option<Redacted<String>>, SecretError> {
        let mut cache = self.cache();
        if let Some(secret) = cache.get(account) {
            return Ok(Some(secret.clone()));
        }
        let secret = match entry(account)?.get_password() {
            Ok(secret) => Redacted::new(secret),
            Err(keyring::Error::NoEntry) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        cache.insert(account.to_owned(), secret.clone());
        Ok(Some(secret))
    }

    fn set(&self, account: &str, secret: &Redacted<String>) -> Result<(), SecretError> {
        let mut cache = self.cache();
        entry(account)?.set_password(secret.expose())?;
        cache.insert(account.to_owned(), secret.clone());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), SecretError> {
        let mut cache = self.cache();
        cache.remove(account);
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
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
