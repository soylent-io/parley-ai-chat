//! Signing in to servers and out.

use futures::future::join_all;
use parley_core::mcp::{McpServer, OAuthClient, ServerId};
use parley_platform::loopback::SIGNED_IN_PAGE;

use super::{Mcp, REMOVED};
use crate::oauth::{Flow, Handle, Item, revoke};

const FAILED_PAGE: &str = "<!DOCTYPE html><meta charset=\"utf-8\"><title>Parley</title>\
    <p>The sign-in failed. Parley says why.</p>";

/// A sign-in that waits for the browser. Dropping it, or the future of
/// [`Self::finish`], cancels it.
pub struct SignIn {
    mcp: Mcp,
    server: McpServer,
    flow: Flow,
    handle: Handle,
}

impl SignIn {
    /// The page to open in the browser.
    pub fn url(&self) -> &str {
        &self.flow.url
    }

    /// Waits for the user and starts the server again. The error is for the user.
    pub async fn finish(self) -> Result<(), String> {
        let (granted, browser) = self.flow.finish().await?;
        let result = match granted {
            Ok(granted) => {
                let (mcp, server, handle) = (self.mcp, self.server, self.handle);
                // Too late to cancel: the tokens and the server belong together.
                let signed_in = async move { mcp.signed_in(&server, &handle, granted).await };
                let signed_in = tokio::spawn(signed_in).await;
                signed_in.unwrap_or_else(|error| Err(error.to_string()))
            }
            Err(error) => Err(error),
        };
        let page = if result.is_ok() {
            SIGNED_IN_PAGE
        } else {
            FAILED_PAGE
        };
        browser.answer(page).await;
        result
    }
}

impl Mcp {
    /// The user wants to sign in to the server. The error is for the user.
    pub async fn sign_in(&self, id: &ServerId) -> Result<SignIn, String> {
        let (server, challenge, pointer) = {
            let mut state = self.0.state();
            let entry = state.entry(id).ok_or(REMOVED)?;
            let challenge = entry.challenge.clone().unwrap_or_default();
            (entry.server.clone(), challenge, entry.pointer.clone())
        };
        let secret = if server.secret_names().contains(&OAuthClient::SECRET) {
            let secrets = self.0.sign_ins.source().load(id).await?;
            let secret = secrets.get(OAuthClient::SECRET).map(str::to_owned);
            Some(secret.ok_or("No value is stored for the client secret")?)
        } else {
            None
        };
        // Also tells now if the keychain cannot be used.
        let (item, handle) = self.0.sign_ins.slot(id).open(&server).await?;
        let (known, granted) = match item {
            Some(item) => (item.challenge, item.credentials.granted_scopes),
            None => (None, vec![]),
        };
        let known = known.or(pointer);
        let flow = Flow::start(&server, secret, &challenge, known, granted).await?;
        Ok(SignIn {
            mcp: self.clone(),
            server,
            flow,
            handle,
        })
    }

    fn is_still(&self, server: &McpServer) -> Result<(), String> {
        let mut state = self.0.state();
        let entry = state.entry(&server.id).ok_or(REMOVED)?;
        if entry.server.transport == server.transport {
            Ok(())
        } else {
            Err("The server was changed".into())
        }
    }

    async fn signed_in(
        &self,
        server: &McpServer,
        handle: &Handle,
        item: Item,
    ) -> Result<(), String> {
        let stored = match self.is_still(server) {
            Ok(()) => handle.replace(item.clone()).await,
            Err(error) => Err(error),
        };
        if let Err(error) = stored {
            tokio::spawn(revoke(item));
            return Err(error);
        }
        let mut state = self.0.state();
        if let Some(entry) = state.entry(&server.id) {
            entry.challenge = None;
            entry.is_signed_out = false;
            entry.stop();
            if entry.server.enabled {
                self.0.start(&mut state, &server.id, None);
            }
        }
        drop(state);
        self.0.changed();
        Ok(())
    }

    /// Stops the server, and deletes and revokes its tokens. The error is for the user.
    pub async fn sign_out(&self, id: &ServerId) -> Result<(), String> {
        let mut transport = None;
        if let Some(entry) = self.0.state().entry(id) {
            entry.stop();
            transport = Some(entry.server.transport.clone());
            let challenge = entry.challenge.take();
            let pointer = challenge.and_then(|challenge| challenge.pointer());
            entry.pointer = pointer.or(entry.pointer.take());
            entry.is_signed_out = true;
        }
        self.0.changed();
        let (pointer, deleted) = self.forget(id).await?;
        if let Some(entry) = self.0.state().entry(id)
            && entry.pointer.is_none()
            && Some(&entry.server.transport) == transport.as_ref()
        {
            entry.pointer = pointer;
        }
        deleted
    }

    /// Deletes and revokes the tokens of a server that is removed or gets another URL
    /// or client. The error is for the user.
    pub async fn forget_sign_in(&self, id: &ServerId) -> Result<(), String> {
        let (_, deleted) = self.forget(id).await?;
        deleted
    }

    /// Returns [`Item::challenge`], and whether the tokens were deleted.
    async fn forget(&self, id: &ServerId) -> Result<(Option<String>, Result<(), String>), String> {
        let cleared = self.0.sign_ins.slot(id).clear().await;
        self.0.changed();
        let (item, deleted) = cleared?;
        let pointer = item.as_ref().and_then(|item| item.challenge.clone());
        if let Some(item) = item {
            tokio::spawn(revoke(item));
        }
        Ok((pointer, deleted))
    }

    /// Finds out for [`Self::is_signed_in`].
    pub async fn load_sign_ins(&self) {
        let servers: Vec<McpServer> = {
            let state = self.0.state();
            let servers = state.entries.iter().map(|entry| &entry.server);
            let servers = servers.filter(|server| server.sign_in_url().is_some());
            servers.cloned().collect()
        };
        let loaded = servers.iter().map(async |server| {
            let slot = self.0.sign_ins.slot(&server.id);
            if let Err(error) = slot.open(server).await {
                tracing::warn!(target: "mcp", server = %server.id, %error, "cannot read the sign-in");
            }
        });
        join_all(loaded).await;
        self.0.changed();
    }

    /// The server asked for a sign-in, perhaps only for more rights.
    pub fn wants_sign_in(&self, id: &ServerId) -> bool {
        let mut state = self.0.state();
        state.entry(id).is_some_and(|e| e.challenge.is_some())
    }

    /// Whether there are tokens for the server; the server may not accept them. Cheap.
    pub fn is_signed_in(&self, id: &ServerId) -> bool {
        self.0.sign_ins.is_signed_in(id)
    }

    /// There are tokens, or some that could not be deleted. Cheap.
    pub fn can_sign_out(&self, id: &ServerId) -> bool {
        self.0.sign_ins.can_sign_out(id)
    }
}
