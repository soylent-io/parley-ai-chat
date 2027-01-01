//! Addresses.

use std::net::Ipv4Addr;

use url::{Host, Url};

/// Something a browser or an HTTP client can open.
pub fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https") && url.has_host()
}

/// This computer or the local network.
pub fn is_local(url: &str) -> bool {
    match Url::parse(url).ok().as_ref().and_then(Url::host) {
        Some(Host::Domain(name)) => match name.rsplit_once('.') {
            // `arpa`: `home.arpa`.
            Some((_, last)) => ["localhost", "local", "lan", "internal", "arpa"].contains(&last),
            None => true,
        },
        Some(Host::Ipv4(address)) => is_local_v4(address),
        Some(Host::Ipv6(address)) => match address.to_ipv4_mapped() {
            Some(address) => is_local_v4(address),
            None => {
                address.is_loopback()
                    || address.is_unspecified()
                    || address.is_unique_local()
                    || address.is_unicast_link_local()
            }
        },
        None => false,
    }
}

fn is_local_v4(address: Ipv4Addr) -> bool {
    address.is_loopback()
        || address.is_unspecified()
        || address.is_private()
        || address.is_link_local()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_servers() {
        for url in [
            "http://localhost:11434/",
            "http://LOCALHOST/v1",
            "http://127.0.0.2:1234/v1/",
            "http://[::1]:8080/",
            "http://ollama.localhost/",
            "http://192.168.1.2:11434/",
            "http://nas.local/",
            "http://nas:11434/",
            "http://ollama.home.arpa/",
            "http://0.0.0.0:11434/",
            "http://[::ffff:127.0.0.1]/",
            "http://[fe80::1]/",
        ] {
            assert!(is_local(url), "{url}");
        }
        for url in [
            "https://api.groq.com/",
            "http://8.8.8.8/",
            "http://localhost.example/",
            "nonsense",
        ] {
            assert!(!is_local(url), "{url}");
        }
    }
}
