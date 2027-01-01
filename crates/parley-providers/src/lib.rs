//! [`ChatProtocol`] on top of `genai`, plus the thin calls genai lacks.
//!
//! Everything genai-specific stays in this crate; see `docs/providers.md`.

#[cfg(test)]
macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/",
            $name
        ))
    };
}

mod anthropic;
mod errors;
mod events;
mod http;
mod models;
pub mod openrouter_auth;
mod options;
pub mod preset;
mod protocol;
mod tools;
#[cfg(test)]
mod wire_tests;

use std::net::Ipv4Addr;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures::future::BoxFuture;
use parley_core::endpoint::Endpoint;
use parley_core::llm::{ApiKey, ChatProtocol, ModelInfo};
use url::{Host, Url};

pub use models::{capabilities, default_model, find_model};

/// Turn this log target off: genai logs response bodies.
pub const UNSAFE_LOG_TARGET: &str = "genai";

type Sleep = Arc<dyn Fn(Duration) -> BoxFuture<'static, ()> + Send + Sync>;

/// HTTP clients shared by all endpoints, created on first use. Cheap to clone.
#[derive(Clone)]
pub struct Shared {
    clients: Arc<LazyLock<Clients>>,
    /// For local servers: a system proxy often cannot reach them, and reqwest
    /// ignores the exceptions set on macOS.
    local_clients: Arc<LazyLock<Clients>>,
    /// Waits before a retry; replaced in tests.
    sleep: Sleep,
}

struct Clients {
    http: reqwest::Client,
    genai: genai::Client,
}

impl Clients {
    /// Panics if the TLS backend cannot be initialized, like
    /// [`reqwest::Client::new`].
    fn new(builder: fn() -> reqwest::ClientBuilder) -> Self {
        let http = Self::http(builder()).or_else(|error| {
            // No CA certificates: servers without TLS still work, the others
            // fail with a TLS error.
            tracing::warn!(%error, "cannot load the system's certificates");
            Self::http(builder().tls_certs_only([]))
        });
        let http = http.expect("TLS backend");
        let genai = genai::Client::builder()
            .with_reqwest(http.clone())
            .build()
            .expect("genai client");
        Self { http, genai }
    }

    fn http(builder: reqwest::ClientBuilder) -> reqwest::Result<reqwest::Client> {
        builder
            .user_agent(concat!("parley/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            // Provider APIs do not redirect, and a redirect to another host
            // would receive the key in `x-goog-api-key`.
            .redirect(reqwest::redirect::Policy::none())
            .build()
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            clients: Arc::new(LazyLock::new(|| Clients::new(reqwest::Client::builder))),
            local_clients: Arc::new(LazyLock::new(|| {
                Clients::new(|| reqwest::Client::builder().no_proxy())
            })),
            sleep: Arc::new(|wait| Box::pin(tokio::time::sleep(wait))),
        }
    }
}

impl Shared {
    fn clients(&self, base_url: &str) -> &Clients {
        if is_local(base_url) {
            &self.local_clients
        } else {
            &self.clients
        }
    }
}

/// This computer or the local network.
fn is_local(url: &str) -> bool {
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

/// The protocol implementation for an endpoint. It takes the capabilities of its
/// models from `listed`, the last known list, and from lists it loads itself. A
/// model missing in `listed` is not looked for again; `None` if no list is known.
pub fn protocol_for(
    endpoint: &Endpoint,
    key: Option<ApiKey>,
    listed: Option<Vec<ModelInfo>>,
    shared: &Shared,
) -> Arc<dyn ChatProtocol> {
    Arc::new(protocol::GenaiProtocol::new(
        endpoint.clone(),
        key,
        listed,
        shared,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_without_certificates() {
        assert!(Clients::http(reqwest::Client::builder().tls_certs_only([])).is_ok());
    }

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
