//! The cached list of an endpoint's models.

use crate::clock::UnixMillis;
use crate::llm::ModelInfo;

const MAX_AGE: UnixMillis = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq)]
pub struct ModelList {
    pub fetched_at: UnixMillis,
    pub models: Vec<ModelInfo>,
}

/// Whether the list is missing or older than 24 h.
pub fn needs_refresh(list: Option<&ModelList>, now: UnixMillis) -> bool {
    // One from the future: the clock was wrong.
    list.is_none_or(|list| !(0..=MAX_AGE).contains(&(now - list.fetched_at)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refreshed_when_missing_or_old() {
        let now = 10 * MAX_AGE;
        for (fetched_at, expected) in [
            (None, true),
            (Some(now), false),
            (Some(now - MAX_AGE), false),
            (Some(now - MAX_AGE - 1), true),
            (Some(now + 1), true),
        ] {
            let list = fetched_at.map(|fetched_at| ModelList {
                fetched_at,
                models: vec![],
            });
            assert_eq!(
                needs_refresh(list.as_ref(), now),
                expected,
                "{fetched_at:?}"
            );
        }
    }
}
