//! The tokens of the sign-ins: one item in the keychain for each server.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use parley_core::Redacted;
use parley_core::mcp::{McpServer, ServerId};
use rmcp::transport::auth::{
    AuthError, CredentialRefreshGuard, CredentialStore, StoredCredentials,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::task::TaskTracker;

use crate::secrets::{SecretSource, redacted};

/// Of values to hide. Tokens change about once per hour.
const MAX_HIDDEN: usize = 64;
const IS_OVER: &str = "The sign-in was replaced or ended";

/// For new tokens that are on their way.
const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

/// What a sign-in gave.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Item {
    /// Of the server. Nobody else gets the tokens.
    pub url: String,
    /// Of the client that signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// The header that led to the metadata of the server, which need not be at a
    /// well-known place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation: Option<Revocation>,
    pub credentials: StoredCredentials,
}

/// How tokens are given back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Revocation {
    pub url: String,
    /// The client secret belongs in the body, not in a header.
    #[serde(default)]
    pub secret_in_body: bool,
}

impl Item {
    /// Whether the server is still the one the user signed in to, as the same client.
    fn is_for(&self, server: &McpServer) -> bool {
        server.sign_in_client().is_some_and(|(url, client)| {
            let is_client = |id: &String| *id == self.credentials.client_id;
            url == self.url && client.id.as_ref().is_none_or(is_client)
        })
    }

    /// The refresh token, else the access token, with its name.
    pub fn longest_lived(&self) -> Option<(&'static str, String)> {
        let tokens = tokens(&self.credentials);
        let names = ["refresh_token", "access_token"];
        names
            .into_iter()
            .find_map(|name| Some((name, tokens.get(name)?.as_str()?.to_owned())))
    }

    /// What nobody may see.
    fn values(&self) -> Vec<String> {
        let tokens = tokens(&self.credentials);
        // Also such as `id_token`.
        let fields = tokens.as_object().into_iter().flatten();
        let fields = fields.filter(|(name, _)| name.ends_with("token"));
        let values = fields.filter_map(|(_, value)| value.as_str());
        let values = values.chain(self.client_secret.as_deref());
        values.map(str::to_owned).collect()
    }
}

/// As the authorization server sent them.
fn tokens(credentials: &StoredCredentials) -> Value {
    serde_json::to_value(&credentials.token_response).unwrap_or_default()
}

/// Those of all servers.
pub(crate) struct SignIns {
    source: Arc<dyn SecretSource>,
    slots: Mutex<HashMap<ServerId, Arc<Slot>>>,
    renewals: TaskTracker,
}

impl SignIns {
    pub fn new(source: Arc<dyn SecretSource>) -> Self {
        Self {
            source,
            slots: Mutex::default(),
            renewals: TaskTracker::new(),
        }
    }

    /// Waits for [`Slot::renewals`], so that Quit does not lose new tokens.
    pub async fn renewed(&self) {
        self.renewals.close();
        let _ = tokio::time::timeout(QUIT_TIMEOUT, self.renewals.wait()).await;
    }

    pub fn source(&self) -> &dyn SecretSource {
        &*self.source
    }

    /// Whether there are tokens for the server, as far as that was read. Cheap.
    pub fn is_signed_in(&self, id: &ServerId) -> bool {
        lock(&self.slots)
            .get(id)
            .is_some_and(|slot| slot.is_signed_in())
    }

    pub fn can_sign_out(&self, id: &ServerId) -> bool {
        lock(&self.slots)
            .get(id)
            .is_some_and(|slot| slot.can_sign_out())
    }

    pub fn slot(&self, id: &ServerId) -> Arc<Slot> {
        let mut slots = lock(&self.slots);
        let slot = slots.entry(id.clone()).or_insert_with(|| {
            Arc::new(Slot {
                id: id.clone(),
                source: self.source.clone(),
                renewals: self.renewals.clone(),
                stored: tokio::sync::Mutex::default(),
                refresh: Arc::default(),
                known: Mutex::default(),
            })
        });
        slot.clone()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// That of one server.
pub(crate) struct Slot {
    id: ServerId,
    source: Arc<dyn SecretSource>,
    /// What gets new tokens.
    pub renewals: TaskTracker,
    /// Locked while the keychain is used, so that changes get there in their order.
    stored: tokio::sync::Mutex<Stored>,
    /// Held during a refresh.
    refresh: Arc<tokio::sync::Mutex<()>>,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Stored {
    is_loaded: bool,
    item: Option<Item>,
    /// Counts sign-ins and sign-outs; a [`Handle`] is for one of them.
    version: u64,
}

impl Stored {
    fn change(&mut self, item: Option<Item>) {
        *self = Self {
            is_loaded: true,
            item,
            version: self.version + 1,
        };
    }
}

/// To be read while drawing.
#[derive(Default)]
struct Known {
    is_signed_in: bool,
    /// Nobody uses it, but the keychain may still have it.
    is_left: bool,
    /// Of this run: a server may repeat an older token.
    hidden: VecDeque<String>,
}

impl Slot {
    pub fn is_signed_in(&self) -> bool {
        lock(&self.known).is_signed_in
    }

    pub fn can_sign_out(&self) -> bool {
        let known = lock(&self.known);
        known.is_signed_in || known.is_left
    }

    /// `text` without the tokens.
    pub fn redact(&self, text: &str) -> String {
        let known = lock(&self.known);
        redacted(text, known.hidden.iter().map(String::as_str))
    }

    fn note(&self, item: Option<&Item>) {
        let values = item.map_or_default(Item::values);
        let mut known = lock(&self.known);
        known.is_signed_in = item.is_some();
        for value in values {
            if !known.hidden.contains(&value) {
                known.hidden.push_back(value);
            }
        }
        while known.hidden.len() > MAX_HIDDEN {
            known.hidden.pop_front();
        }
    }

    async fn load(&self, stored: &mut Stored) -> Result<(), String> {
        if !stored.is_loaded {
            let text = self.source.load_sign_in(&self.id).await?;
            // One that cannot be read is of no use.
            stored.item = text.and_then(|text| serde_json::from_str(text.expose()).ok());
            stored.is_loaded = true;
            self.note(stored.item.as_ref());
        }
        Ok(())
    }

    /// The sign-in to `server`, and the store for what uses it. The error is for the
    /// user.
    pub async fn open(
        self: &Arc<Self>,
        server: &McpServer,
    ) -> Result<(Option<Item>, Handle), String> {
        let mut stored = self.stored.lock().await;
        self.load(&mut stored).await?;
        if stored
            .item
            .as_ref()
            .is_some_and(|item| !item.is_for(server))
        {
            if let Some(item) = stored.item.take() {
                tokio::spawn(super::revoke(item));
            }
            stored.change(None);
            self.note(None);
            if let Err(error) = self.save(None).await {
                tracing::warn!(target: "mcp", server = %self.id, %error, "cannot delete old tokens");
            }
        }
        let handle = Handle {
            slot: self.clone(),
            version: stored.version,
        };
        Ok((stored.item.clone(), handle))
    }

    /// The user signed out. Returns what there was, and whether it was deleted: if not,
    /// they can try again. Goes on if the future is dropped.
    pub async fn clear(self: &Arc<Self>) -> Result<(Option<Item>, Result<(), String>), String> {
        let slot = self.clone();
        finished(async move {
            let mut stored = slot.stored.lock().await;
            // To be revoked; it is deleted in any case.
            let _ = slot.load(&mut stored).await;
            let item = stored.item.take();
            stored.change(None);
            slot.note(None);
            let deleted = slot.save(None).await;
            Ok((item, deleted))
        })
        .await
    }

    /// If that sign-in is not over.
    async fn current(&self, version: u64) -> Result<tokio::sync::MutexGuard<'_, Stored>, String> {
        let stored = self.stored.lock().await;
        if stored.version == version {
            Ok(stored)
        } else {
            Err(IS_OVER.into())
        }
    }

    async fn save(&self, item: Option<&Item>) -> Result<(), String> {
        let text = item.map(serde_json::to_string).transpose();
        let text = text.map_err(|error| error.to_string())?;
        let text = text.map(Redacted::new);
        let is_deletion = text.is_none();
        let saved = self.source.save_sign_in(&self.id, text).await;
        if is_deletion || saved.is_ok() {
            lock(&self.known).is_left = is_deletion && saved.is_err();
        }
        saved
    }
}

/// Runs to the end even if nobody waits any more.
async fn finished<T: Send + 'static>(
    change: impl Future<Output = Result<T, String>> + Send + 'static,
) -> Result<T, String> {
    let changed = tokio::spawn(change).await;
    changed.unwrap_or_else(|error| Err(error.to_string()))
}

/// Of one sign-in: void once the user signed in again or out.
#[derive(Clone)]
pub(crate) struct Handle {
    slot: Arc<Slot>,
    version: u64,
}

impl Handle {
    /// The user signed in again. On errors, which are for the user, all stays as it was.
    pub async fn replace(&self, item: Item) -> Result<(), String> {
        let Self { slot, version } = self.clone();
        finished(async move {
            let mut stored = slot.current(version).await?;
            slot.save(Some(&item)).await?;
            stored.change(Some(item));
            slot.note(stored.item.as_ref());
            Ok(())
        })
        .await
    }

    /// Changes the item, here and then in the keychain, unless `change` refuses.
    async fn update(
        &self,
        change: impl FnOnce(&mut Option<Item>) -> bool + Send + 'static,
    ) -> Result<(), String> {
        let Self { slot, version } = self.clone();
        finished(async move {
            let mut stored = slot.current(version).await?;
            if !change(&mut stored.item) {
                return Ok(());
            }
            slot.note(stored.item.as_ref());
            slot.save(stored.item.as_ref()).await
        })
        .await
    }
}

#[async_trait::async_trait]
impl CredentialStore for Handle {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let stored = self.slot.current(self.version).await.ok();
        let item = stored.as_ref().and_then(|stored| stored.item.as_ref());
        Ok(item.map(|item| item.credentials.clone()))
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let saved = self.update(|item| {
            let item = item.as_mut();
            item.map(|item| item.credentials = credentials).is_some()
        });
        if let Err(error) = saved.await {
            // They can still be used until Parley quits.
            tracing::warn!(target: "mcp", server = %self.slot.id, %error, "new tokens not stored");
        }
        Ok(())
    }

    async fn clear(&self) -> Result<(), AuthError> {
        let cleared = self.update(|item| item.take().is_some()).await;
        cleared.map_err(AuthError::CredentialStoreError)
    }

    async fn on_refresh_token_rejected(
        &self,
        credentials: &StoredCredentials,
    ) -> Result<(), AuthError> {
        let rejected = tokens(credentials);
        let is_rejected = move |item: &mut Item| {
            tokens(&item.credentials).get("refresh_token") == rejected.get("refresh_token")
        };
        let cleared = self.update(|item| item.take_if(is_rejected).is_some());
        cleared.await.map_err(AuthError::CredentialStoreError)
    }

    async fn acquire_refresh_guard(&self) -> Result<Option<CredentialRefreshGuard>, AuthError> {
        let guard = self.slot.refresh.clone().lock_owned().await;
        Ok(Some(CredentialRefreshGuard::new(guard)))
    }
}

#[cfg(test)]
mod tests;
