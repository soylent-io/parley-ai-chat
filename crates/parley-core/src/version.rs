//! Versions of the app.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// `X.Y.Z` or, for a release candidate, `X.Y.Z-rcN`. Ordered with `N` as a
/// number, unlike `SemVer`, and candidates before their final release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version {
    numbers: [u32; 3],
    stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Candidate(u32),
    Final,
}

impl Version {
    /// This app's (all crates share the workspace's version).
    pub fn current() -> Self {
        env!("CARGO_PKG_VERSION")
            .parse()
            .expect("X.Y.Z or X.Y.Z-rcN")
    }

    pub fn is_prerelease(self) -> bool {
        self.stage != Stage::Final
    }
}

impl FromStr for Version {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let parse = || {
            // `u32` also parses "+1".
            let number = |s: &str| {
                s.bytes()
                    .all(|b| b.is_ascii_digit())
                    .then(|| s.parse().ok())?
            };
            let (numbers, stage) = match s.split_once('-') {
                Some((numbers, rc)) => (numbers, Stage::Candidate(number(rc.strip_prefix("rc")?)?)),
                None => (s, Stage::Final),
            };
            let numbers: Vec<u32> = numbers.split('.').map(number).collect::<Option<_>>()?;
            Some(Self {
                numbers: numbers.try_into().ok()?,
                stage,
            })
        };
        parse().ok_or_else(|| format!("unreadable version {s:?}"))
    }
}

impl TryFrom<String> for Version {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        s.parse()
    }
}

impl From<Version> for String {
    fn from(version: Version) -> Self {
        version.to_string()
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        match self.stage {
            Stage::Candidate(n) => write!(f, "-rc{n}"),
            Stage::Final => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    #[test]
    fn versions_are_ordered_with_candidates_as_numbers() {
        let ordered = [
            "0.2.9",
            "0.3.0-rc0",
            "0.3.0-rc9",
            "0.3.0-rc10",
            "0.3.0",
            "0.3.1-rc1",
            "0.3.1",
            "1.1.0",
        ];
        assert!(ordered.map(v).is_sorted_by(|a, b| a < b));
        for s in ordered {
            assert_eq!(v(s).to_string(), s);
            assert_eq!(v(s).is_prerelease(), s.contains('-'), "{s}");
        }
        for s in [
            "",
            "0.3",
            "0.3.0.1",
            "0.3.x",
            "0.3.0-beta1",
            "0.3.0-rc",
            "0.3.0-rc-1",
            "v0.3.0",
            "+0.3.0",
            "0..3",
        ] {
            assert!(s.parse::<Version>().is_err(), "{s}");
        }
        Version::current();
        assert!(serde_json::from_str::<Version>("\"two\"").is_err());
    }
}
