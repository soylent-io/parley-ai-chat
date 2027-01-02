//! Secret variables and headers of a server: one item in the keychain.

use std::collections::BTreeMap;

use parley_core::Redacted;
use parley_core::mcp::ServerId;

/// Lines of a value that are hidden on their own have at least this many bytes.
const MIN_LINE: usize = 8;

/// Values by name; `Debug` hides them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Secrets(Redacted<BTreeMap<String, String>>);

impl Secrets {
    pub fn new(values: BTreeMap<String, String>) -> Self {
        Self(Redacted::new(values))
    }

    /// What [`Self::to_json`] wrote; without values if it is something else.
    pub fn from_json(json: &str) -> Self {
        Self::new(serde_json::from_str(json).unwrap_or_default())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self.0.expose()).unwrap_or_default()
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.expose().get(name).map(String::as_str)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        let values = self.0.expose().iter();
        values.map(|(name, value)| (name.as_str(), value.as_str()))
    }

    pub fn is_empty(&self) -> bool {
        self.0.expose().is_empty()
    }

    /// `text` with each value replaced by `***`.
    pub fn redact(&self, text: &str) -> String {
        redacted(text, self.0.expose().values().map(String::as_str))
    }
}

/// `text` with each value replaced by `***`.
pub(crate) fn redacted<'a>(text: &str, values: impl IntoIterator<Item = &'a str>) -> String {
    let parts = values.into_iter().map(str::trim).flat_map(|value| {
        // `Bearer abc`: the server may print only the last part.
        let last = value.split_whitespace().nth(1);
        // Output is read by lines. Short ones, such as `}`, are in any text.
        let lines = value.lines().map(str::trim).filter(|l| l.len() >= MIN_LINE);
        [Some(value), last].into_iter().flatten().chain(lines)
    });
    let mut values: Vec<&str> = parts.filter(|value| !value.is_empty()).collect();
    // A longer one may contain a shorter one.
    values.sort_by_key(|value| std::cmp::Reverse(value.len()));
    values.into_iter().fold(text.to_owned(), |text, value| {
        if text.contains(value) {
            text.replace(value, "***")
        } else {
            text
        }
    })
}

/// Where they are kept.
#[async_trait::async_trait]
pub trait SecretSource: Send + Sync {
    /// Without values if there is no item. The error is for the user.
    async fn load(&self, server: &ServerId) -> Result<Secrets, String>;
    /// The item with the tokens of the sign-in.
    async fn load_sign_in(&self, server: &ServerId) -> Result<Option<Redacted<String>>, String>;
    /// `None` deletes it.
    async fn save_sign_in(
        &self,
        server: &ServerId,
        item: Option<Redacted<String>>,
    ) -> Result<(), String>;
}

#[cfg(test)]
pub(crate) mod testing {
    use std::sync::Mutex;

    use super::*;

    /// For one server.
    #[derive(Default)]
    pub struct Keychain {
        pub sign_in: Mutex<Option<String>>,
        pub is_locked: Mutex<bool>,
    }

    impl Keychain {
        fn check(&self) -> Result<(), String> {
            let is_locked = *self.is_locked.lock().unwrap();
            if is_locked {
                Err("locked".into())
            } else {
                Ok(())
            }
        }
    }

    #[async_trait::async_trait]
    impl SecretSource for Keychain {
        async fn load(&self, _server: &ServerId) -> Result<Secrets, String> {
            Ok(Secrets::default())
        }

        async fn load_sign_in(
            &self,
            _server: &ServerId,
        ) -> Result<Option<Redacted<String>>, String> {
            self.check()?;
            Ok(self.sign_in.lock().unwrap().clone().map(Redacted::new))
        }

        async fn save_sign_in(
            &self,
            _server: &ServerId,
            item: Option<Redacted<String>>,
        ) -> Result<(), String> {
            self.check()?;
            *self.sign_in.lock().unwrap() = item.map(|item| item.expose().clone());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets(values: &[(&str, &str)]) -> Secrets {
        let own = |(name, value): &(&str, &str)| ((*name).into(), (*value).into());
        Secrets::new(values.iter().map(own).collect())
    }

    #[test]
    fn round_trip_as_one_item() {
        let all = secrets(&[("A", "1"), ("B", "2")]);
        assert_eq!(Secrets::from_json(&all.to_json()), all);
        assert!(Secrets::from_json("old format").is_empty());
        assert!(!format!("{all:?}").contains('2'));
    }

    #[test]
    fn values_are_hidden_in_text() {
        let all = secrets(&[
            ("A", "abc"),
            ("B", "abcdef"),
            ("C", "Bearer xyz"),
            ("D", " "),
            ("E", "-----BEGIN KEY-----\nMIIEvQIBADAN\n}\n"),
        ]);
        for (text, expected) in [
            ("token=abcdef abc", "token=*** ***"),
            ("Bearer xyz", "***"),
            ("got xyz", "got ***"),
            ("nothing here }", "nothing here }"),
            ("key: MIIEvQIBADAN", "key: ***"),
        ] {
            assert_eq!(all.redact(text), expected);
        }
    }
}
