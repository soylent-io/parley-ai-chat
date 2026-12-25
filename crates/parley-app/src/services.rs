//! What the app needs from the outside world: keys, providers, links, files and
//! the clipboard.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use futures::StreamExt;
use futures::stream::BoxStream;
use parley_core::endpoint::{Endpoint, EndpointId};
use parley_core::llm::{ApiKey, ChatProtocol};
use parley_platform::clipboard::{Clip, Clipboard, SystemClipboard};
use parley_platform::dialogs::{FileDialog, SystemFileDialog};
use parley_platform::opener::{Opener, SystemOpener};
use parley_platform::secrets::{KeyringStore, MemorySecretStore, SecretError, SecretStore};
use parley_providers::openrouter_auth::SignIn;
use parley_providers::{Shared, protocol_for};
use tokio::sync::RwLock;

/// Cheap to clone.
#[derive(Clone)]
pub struct Services {
    pub secrets: Arc<dyn SecretStore>,
    pub backend: Arc<dyn Backend>,
    pub opener: Arc<dyn Opener>,
    pub dialogs: Arc<dyn FileDialog>,
    pub clipboard: Arc<dyn Clipboard>,
    protocols: Arc<Mutex<HashMap<EndpointId, Connected>>>,
    /// Read-locked by each running change of a key.
    changes: Arc<RwLock<()>>,
}

/// A protocol remembers what the models of its endpoint accept, so it is kept while
/// endpoint and key stay the same.
struct Connected {
    endpoint: Endpoint,
    key: Option<ApiKey>,
    protocol: Arc<dyn ChatProtocol>,
}

/// Network access; faked in tests.
pub trait Backend: Send + Sync {
    fn protocol(&self, endpoint: &Endpoint, key: Option<ApiKey>) -> Arc<dyn ChatProtocol>;
    /// Signs in with `OpenRouter` in the browser. Ends after
    /// [`SignInEvent::Finished`]; dropping the stream cancels.
    fn sign_in(&self) -> BoxStream<'static, SignInEvent>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInEvent {
    /// The browser is asked to open this address. Whether it did is not known on
    /// every OS.
    Waiting(String),
    /// The key, or a text for the user.
    Finished(Result<ApiKey, String>),
}

impl Services {
    pub fn new(
        secrets: Arc<dyn SecretStore>,
        backend: Arc<dyn Backend>,
        opener: Arc<dyn Opener>,
    ) -> Self {
        Self {
            secrets,
            backend,
            opener,
            dialogs: Arc::new(SystemFileDialog),
            clipboard: Arc::new(SystemClipboard),
            protocols: Arc::default(),
            changes: Arc::default(),
        }
    }

    /// The OS keychain and the network.
    pub fn system() -> Self {
        Self::new(
            Arc::new(KeyringStore::default()),
            Arc::new(Online::default()),
            Arc::new(SystemOpener),
        )
    }

    /// Keys are kept in memory only.
    pub fn in_memory() -> Self {
        Self::new(
            Arc::new(MemorySecretStore::default()),
            Arc::new(Online::default()),
            Arc::new(SystemOpener),
        )
    }

    /// The protocol for `endpoint` with its stored key. Without the key,
    /// requests fail with an authentication error.
    pub async fn protocol(
        &self,
        endpoint: &Endpoint,
    ) -> Result<Arc<dyn ChatProtocol>, SecretError> {
        let key = if endpoint.needs_key {
            let id = endpoint.id.clone();
            self.with_secrets(move |s| s.get(id.as_str())).await?
        } else {
            None
        };
        let mut protocols = self
            .protocols
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(connected) = protocols.get(&endpoint.id)
            && connected.endpoint == *endpoint
            && connected.key == key
        {
            return Ok(connected.protocol.clone());
        }
        let protocol = self.backend.protocol(endpoint, key.clone());
        let connected = Connected {
            endpoint: endpoint.clone(),
            key,
            protocol: protocol.clone(),
        };
        protocols.insert(endpoint.id.clone(), connected);
        Ok(protocol)
    }

    /// The files or the image to paste, if there are any.
    pub async fn read_clipboard(&self) -> Option<Clip> {
        let clipboard = self.clipboard.clone();
        let read = tokio::task::spawn_blocking(move || clipboard.read());
        read.await.ok().flatten()
    }

    /// Opens a link in the default app. False if it reported an error.
    pub async fn open_url(&self, url: &str) -> bool {
        let (opener, url) = (self.opener.clone(), url.to_owned());
        let result = tokio::task::spawn_blocking(move || opener.open_url(&url));
        matches!(result.await, Ok(Ok(())))
    }

    /// Runs `f` where it may block.
    pub async fn with_secrets<T: Send + 'static>(
        &self,
        f: impl FnOnce(&dyn SecretStore) -> Result<T, SecretError> + Send + 'static,
    ) -> Result<T, SecretError> {
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || f(&*secrets))
            .await
            .unwrap_or_else(|e| Err(SecretError::Other(e.to_string())))
    }

    /// [`Self::with_secrets`] for storing and deleting keys: Quit waits for it.
    pub async fn change_secrets(
        &self,
        f: impl FnOnce(&dyn SecretStore) -> Result<(), SecretError> + Send + 'static,
    ) -> Result<(), SecretError> {
        let running = self.changes.clone().read_owned().await;
        self.with_secrets(move |secrets| {
            let _running = running;
            f(secrets)
        })
        .await
    }

    /// Waits for the running changes of keys.
    pub async fn changes_finished(self) {
        drop(self.changes.write().await);
    }
}

/// The real network and browser.
#[derive(Default)]
struct Online {
    shared: Shared,
}

impl Backend for Online {
    fn protocol(&self, endpoint: &Endpoint, key: Option<ApiKey>) -> Arc<dyn ChatProtocol> {
        protocol_for(endpoint, key, &self.shared)
    }

    fn sign_in(&self) -> BoxStream<'static, SignInEvent> {
        let shared = self.shared.clone();
        async_stream::stream! {
            let result = match SignIn::start().await {
                Ok(sign_in) => {
                    let url = sign_in.url().to_owned();
                    yield SignInEvent::Waiting(url.clone());
                    // Not awaited: it may block until the browser exits.
                    tokio::task::spawn_blocking(move || {
                        if let Err(error) = SystemOpener.open_url(&url) {
                            tracing::warn!(%error, "cannot open the browser");
                        }
                    });
                    sign_in.finish(&shared).await
                }
                Err(error) => Err(error),
            };
            yield SignInEvent::Finished(result.map_err(|e| e.to_string()));
        }
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn quit_waits_for_key_changes() {
        let services = Services::in_memory();
        let (started, has_started) = tokio::sync::oneshot::channel();
        let (finish, wait) = mpsc::channel::<()>();
        let changing = services.clone();
        let change = tokio::spawn(async move {
            let blocked = move |_: &dyn SecretStore| {
                let _ = started.send(());
                let _ = wait.recv();
                Ok(())
            };
            changing.change_secrets(blocked).await
        });
        has_started.await.unwrap();
        let early = services.clone().changes_finished();
        let early = tokio::time::timeout(Duration::from_millis(50), early).await;
        assert!(early.is_err());
        finish.send(()).unwrap();
        services.changes_finished().await;
        change.await.unwrap().unwrap();
    }
}
