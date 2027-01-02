//! What the user should know about a URL before it is opened.

use url::{Host, Url};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub url: String,
    /// As the browser asks for it, with Punycode.
    pub host: String,
    /// The same in other letters, which may look like those of another name.
    pub unicode_host: Option<String>,
    pub is_encrypted: bool,
}

impl From<&Url> for Address {
    fn from(url: &Url) -> Self {
        let host = url.host_str().unwrap_or_default();
        let unicode = match url.host() {
            Some(Host::Domain(domain)) => idna::domain_to_unicode(domain).0,
            _ => host.to_owned(),
        };
        // Also of labels that cannot be decoded.
        let is_international =
            unicode != host || host.split('.').any(|label| label.starts_with("xn--"));
        Self {
            url: url.to_string(),
            host: host.to_owned(),
            unicode_host: is_international.then_some(unicode),
            is_encrypted: url.scheme() == "https",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_shown_as_they_are() {
        for (url, host, unicode, is_encrypted) in [
            ("https://Example.com/a?b", "example.com", None, true),
            ("http://127.0.0.1:80/", "127.0.0.1", None, false),
            ("https://[::1]/", "[::1]", None, true),
            ("https://good.com@evil.com/", "evil.com", None, true),
            // A Cyrillic "а".
            (
                "https://p\u{430}ypal.com/",
                "xn--pypal-4ve.com",
                Some("p\u{430}ypal.com"),
                true,
            ),
            (
                "https://xn--pypal-4ve.com/",
                "xn--pypal-4ve.com",
                Some("p\u{430}ypal.com"),
                true,
            ),
        ] {
            let address = Address::from(&Url::parse(url).unwrap());
            assert_eq!(address.host, host, "{url}");
            assert_eq!(address.unicode_host.as_deref(), unicode, "{url}");
            assert_eq!(address.is_encrypted, is_encrypted, "{url}");
        }
    }
}
