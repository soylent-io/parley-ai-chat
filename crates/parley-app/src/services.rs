//! What the app needs from the outside world: keys, providers, links, files and
//! the clipboard.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use futures::StreamExt;
use futures::stream::BoxStream;
use parley_core::Redacted;
use parley_core::domain::Attachment;
use parley_core::endpoint::Endpoint;
use parley_core::export::PdfDocument;
use parley_core::llm::{ApiKey, ChatProtocol, ModelInfo};
use parley_core::mcp::ServerId;
use parley_core::tools::ToolRegistry;
use parley_mcp::{Event, Mcp, SearchPath, SecretSource, Secrets};
use parley_pdf::{Fonts, Pdf, PdfError, Progress};
use parley_platform::clipboard::{Clip, Clipboard, SystemClipboard};
use parley_platform::dialogs::{FileDialog, SystemFileDialog};
use parley_platform::opener::{Opener, SystemOpener};
use parley_platform::secrets::{KeyringStore, MemorySecretStore, SecretError, SecretStore};
use parley_providers::openrouter_auth::SignIn;
use parley_providers::{Shared, protocol_for};
use parley_typst::math;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::{RwLock, RwLockReadGuard};

use crate::chat::MakeRenderer;

/// Cheap to clone.
#[derive(Clone)]
pub struct Services {
    pub secrets: Arc<dyn SecretStore>,
    pub backend: Arc<dyn Backend>,
    pub opener: Arc<dyn Opener>,
    pub dialogs: Arc<dyn FileDialog>,
    pub clipboard: Arc<dyn Clipboard>,
    pub pdf: Arc<dyn PdfRenderer>,
    pub math: MakeRenderer,
    /// Those of [`Self::mcp`], except in tests.
    pub tools: Arc<dyn ToolRegistry>,
    pub mcp: Mcp,
    /// Until someone listens.
    mcp_events: Arc<Mutex<Option<UnboundedReceiver<Event>>>>,
    /// Read-locked by each running change of a key and each file being saved.
    changes: Arc<RwLock<()>>,
}

/// Network access; faked in tests.
pub trait Backend: Send + Sync {
    /// `listed`: see [`protocol_for`].
    fn protocol(
        &self,
        endpoint: &Endpoint,
        key: Option<ApiKey>,
        listed: Option<Vec<ModelInfo>>,
    ) -> Arc<dyn ChatProtocol>;
    /// Signs in with `OpenRouter` in the browser. Ends after
    /// [`SignInEvent::Finished`]; dropping the stream cancels.
    fn sign_in(&self) -> BoxStream<'static, SignInEvent>;
}

/// Makes PDFs; faked in tests.
pub trait PdfRenderer: Send + Sync {
    /// See [`parley_pdf::render`]. Blocking.
    fn render(
        &self,
        document: PdfDocument,
        read: &(dyn Fn(&Attachment) -> Option<Vec<u8>> + Sync),
        cancelled: &AtomicBool,
        progress: &(dyn Fn(Progress) + Sync),
    ) -> Result<Pdf, PdfError>;
}

/// The real one, with the fonts of the system.
struct Typesetter;

impl PdfRenderer for Typesetter {
    fn render(
        &self,
        document: PdfDocument,
        read: &(dyn Fn(&Attachment) -> Option<Vec<u8>> + Sync),
        cancelled: &AtomicBool,
        progress: &(dyn Fn(Progress) + Sync),
    ) -> Result<Pdf, PdfError> {
        parley_pdf::render(document, read, Fonts::with_system(), cancelled, progress)
    }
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
        path: SearchPath,
    ) -> Self {
        let changes = Arc::<RwLock<()>>::default();
        let server_secrets = ServerSecrets {
            secrets: secrets.clone(),
            changes: changes.clone(),
        };
        let (mcp, events) = Mcp::new(Arc::new(server_secrets), path);
        Self {
            secrets,
            backend,
            opener,
            dialogs: Arc::new(SystemFileDialog),
            clipboard: Arc::new(SystemClipboard),
            pdf: Arc::new(Typesetter),
            math: Arc::new(|| Box::new(math::Typesetter::new())),
            tools: Arc::new(mcp.clone()),
            mcp,
            mcp_events: Arc::new(Mutex::new(Some(events))),
            changes,
        }
    }

    /// The OS keychain and the network.
    pub fn system() -> Self {
        Self::new(
            Arc::new(KeyringStore::default()),
            Arc::new(Online::default()),
            Arc::new(SystemOpener),
            SearchPath::Shell,
        )
    }

    /// Keys are kept in memory only.
    pub fn in_memory() -> Self {
        Self::in_memory_with(Arc::new(MemorySecretStore::default()))
    }

    pub(crate) fn in_memory_with(secrets: Arc<MemorySecretStore>) -> Self {
        let backend = Arc::new(Online::default());
        Self::new(
            secrets,
            backend,
            Arc::new(SystemOpener),
            SearchPath::Process,
        )
    }

    /// Only once.
    pub fn take_mcp_events(&self) -> Option<UnboundedReceiver<Event>> {
        self.mcp_events.lock().ok()?.take()
    }

    /// The protocol for `endpoint` with its stored key. Without the key,
    /// requests fail with an authentication error. See [`Backend::protocol`].
    pub async fn protocol(
        &self,
        endpoint: &Endpoint,
        listed: Option<Vec<ModelInfo>>,
    ) -> Result<Arc<dyn ChatProtocol>, SecretError> {
        let key = if endpoint.needs_key {
            let id = endpoint.id.clone();
            self.with_secrets(move |s| s.get(id.as_str())).await?
        } else {
            None
        };
        Ok(self.backend.protocol(endpoint, key, listed))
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

    /// Shows a file in the file manager. False if it reported an error.
    pub async fn reveal(&self, path: PathBuf) -> bool {
        let opener = self.opener.clone();
        let result = tokio::task::spawn_blocking(move || opener.reveal(&path));
        matches!(result.await, Ok(Ok(())))
    }

    /// Runs `f` where it may block.
    pub async fn with_secrets<T: Send + 'static>(
        &self,
        f: impl FnOnce(&dyn SecretStore) -> Result<T, SecretError> + Send + 'static,
    ) -> Result<T, SecretError> {
        with_secrets(self.secrets.clone(), f).await
    }

    /// [`Self::with_secrets`] for storing and deleting keys: Quit waits for it.
    pub async fn change_secrets(
        &self,
        f: impl FnOnce(&dyn SecretStore) -> Result<(), SecretError> + Send + 'static,
    ) -> Result<(), SecretError> {
        change_secrets(self.secrets.clone(), &self.changes, f).await
    }

    /// To be held while a file is written. Blocking.
    pub fn writing(&self) -> RwLockReadGuard<'_, ()> {
        self.changes.blocking_read()
    }

    /// Waits for the running changes of keys and for files being saved.
    pub async fn changes_finished(self) {
        drop(self.changes.write().await);
    }
}

/// Nobody waits: it may block until the browser exits.
pub fn open_in_background(opener: Arc<dyn Opener>, url: String) {
    tokio::task::spawn_blocking(move || {
        if let Err(error) = opener.open_url(&url) {
            tracing::warn!(%error, "cannot open the browser");
        }
    });
}

async fn change_secrets(
    secrets: Arc<dyn SecretStore>,
    changes: &Arc<RwLock<()>>,
    f: impl FnOnce(&dyn SecretStore) -> Result<(), SecretError> + Send + 'static,
) -> Result<(), SecretError> {
    let running = changes.clone().read_owned().await;
    let change = move |secrets: &dyn SecretStore| {
        let _running = running;
        f(secrets)
    };
    with_secrets(secrets, change).await
}

async fn with_secrets<T: Send + 'static>(
    secrets: Arc<dyn SecretStore>,
    f: impl FnOnce(&dyn SecretStore) -> Result<T, SecretError> + Send + 'static,
) -> Result<T, SecretError> {
    tokio::task::spawn_blocking(move || f(&*secrets))
        .await
        .unwrap_or_else(|e| Err(SecretError::Other(e.to_string())))
}

/// The secrets of the MCP servers and the tokens of their sign-ins, one item for each.
struct ServerSecrets {
    secrets: Arc<dyn SecretStore>,
    /// Those of [`Services`].
    changes: Arc<RwLock<()>>,
}

impl ServerSecrets {
    async fn item(&self, account: String) -> Result<Option<Redacted<String>>, String> {
        let item = with_secrets(self.secrets.clone(), move |store| store.get(&account)).await;
        item.map_err(|error| error.to_string())
    }
}

#[async_trait::async_trait]
impl SecretSource for ServerSecrets {
    async fn load(&self, server: &ServerId) -> Result<Secrets, String> {
        let item = self.item(server.account()).await?;
        Ok(item.map_or_default(|item| Secrets::from_json(item.expose())))
    }

    async fn load_sign_in(&self, server: &ServerId) -> Result<Option<Redacted<String>>, String> {
        self.item(server.sign_in_account()).await
    }

    async fn save_sign_in(
        &self,
        server: &ServerId,
        item: Option<Redacted<String>>,
    ) -> Result<(), String> {
        let account = server.sign_in_account();
        let change = move |store: &dyn SecretStore| match &item {
            Some(item) => store.set(&account, item),
            None => store.delete(&account),
        };
        let changed = change_secrets(self.secrets.clone(), &self.changes, change).await;
        changed.map_err(|error| error.to_string())
    }
}

/// The real network and browser.
#[derive(Default)]
struct Online {
    shared: Shared,
}

impl Backend for Online {
    fn protocol(
        &self,
        endpoint: &Endpoint,
        key: Option<ApiKey>,
        listed: Option<Vec<ModelInfo>>,
    ) -> Arc<dyn ChatProtocol> {
        protocol_for(endpoint, key, listed, &self.shared)
    }

    fn sign_in(&self) -> BoxStream<'static, SignInEvent> {
        let shared = self.shared.clone();
        async_stream::stream! {
            let result = match SignIn::start().await {
                Ok(sign_in) => {
                    let url = sign_in.url().to_owned();
                    yield SignInEvent::Waiting(url.clone());
                    open_in_background(Arc::new(SystemOpener), url);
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
