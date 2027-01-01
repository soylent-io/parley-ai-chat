//! App updates: the signed manifest of a release, its download and verification, and
//! the install steps of each OS.

use std::collections::BTreeMap;

pub use parley_core::version::Version;
use serde::{Deserialize, Serialize};

pub mod fetch;
pub mod install;

/// File name of the manifest in a release.
pub const MANIFEST: &str = "latest.json";
/// Appended to the manifest's name (and URL) for its signature.
pub const SIGNATURE_SUFFIX: &str = ".minisig";

/// `latest.json` of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: Version,
    /// The release page.
    pub notes_url: String,
    /// By installer: `darwin-aarch64`, `windows-x86_64`, `linux-x86_64-deb`, …
    pub platforms: BTreeMap<String, Artifact>,
}

/// An installer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub url: String,
    pub size: u64,
    /// The minisign signature file's text.
    pub signature: String,
}

/// A newer version for this installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub version: Version,
    pub notes_url: String,
    pub artifact: Artifact,
}

impl Manifest {
    /// The version in it, with the installer `platform`, if it is newer than
    /// `current`. Pre-releases only with `prereleases`.
    pub fn offer(
        &self,
        current: Version,
        platform: &str,
        prereleases: bool,
    ) -> Result<Option<Offer>, String> {
        let version = self.version;
        if version <= current || (version.is_prerelease() && !prereleases) {
            return Ok(None);
        }
        let artifact = self
            .platforms
            .get(platform)
            .ok_or_else(|| format!("version {version} has no installer for {platform}"))?;
        Ok(Some(Offer {
            version,
            notes_url: self.notes_url.clone(),
            artifact: artifact.clone(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    fn manifest(version: &str) -> Manifest {
        let artifact = |name: &str| Artifact {
            url: format!("https://example.com/{name}"),
            size: 1,
            signature: String::new(),
        };
        Manifest {
            version: v(version),
            notes_url: "https://example.com/notes".into(),
            platforms: [
                "darwin-aarch64",
                "darwin-x86_64",
                "windows-x86_64",
                "linux-x86_64-deb",
                "linux-x86_64-rpm",
            ]
            .map(|k| (k.to_owned(), artifact(k)))
            .into(),
        }
    }

    #[test]
    fn only_newer_final_versions_are_offered() {
        let offer = |latest, current, pre| {
            manifest(latest)
                .offer(v(current), "windows-x86_64", pre)
                .unwrap()
                .map(|o| o.version.to_string())
        };
        assert_eq!(offer("0.3.1", "0.3.0", false).as_deref(), Some("0.3.1"));
        assert_eq!(
            offer("0.3.0", "0.3.0-rc13", false).as_deref(),
            Some("0.3.0")
        );
        assert_eq!(offer("0.3.0", "0.3.0", false), None);
        assert_eq!(offer("0.2.9", "0.3.0", false), None);
        assert_eq!(offer("0.3.1-rc1", "0.3.0", false), None);
        assert_eq!(
            offer("0.3.1-rc1", "0.3.0", true).as_deref(),
            Some("0.3.1-rc1")
        );
        assert_eq!(offer("0.3.0-rc9", "0.3.0-rc10", true), None);
    }

    #[test]
    fn the_installer_matches_the_installation() {
        let offer = |version: &str, platform| manifest(version).offer(v("1.0.0"), platform, false);
        let deb = offer("2.0.0", "linux-x86_64-deb").unwrap().unwrap();
        assert_eq!(deb.artifact.url, "https://example.com/linux-x86_64-deb");
        assert_eq!(
            offer("2.0.0", "windows-aarch64").unwrap_err(),
            "version 2.0.0 has no installer for windows-aarch64"
        );
    }
}
