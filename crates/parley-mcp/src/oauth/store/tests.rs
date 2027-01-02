use serde_json::json;

use parley_core::mcp::Transport;

use super::*;
use crate::secrets::testing::Keychain;

const URL: &str = "https://a/mcp";

fn server(url: &str, id: Option<&str>) -> McpServer {
    let client = parley_core::mcp::OAuthClient {
        id: id.map(str::to_owned),
        ..Default::default()
    };
    let transport = Transport::Http {
        url: url.into(),
        headers: vec![],
        client,
    };
    McpServer::new("A", transport)
}

fn credentials(token: &str) -> StoredCredentials {
    let tokens = json!({
        "access_token": format!("access-{token}"),
        "refresh_token": format!("refresh-{token}"),
        "id_token": format!("id-{token}"),
        "token_type": "bearer",
    });
    let tokens = serde_json::from_value(tokens).unwrap();
    StoredCredentials::new("client".into(), Some(tokens), vec![], Some(1))
}

fn item(token: &str) -> Item {
    Item {
        url: URL.into(),
        client_secret: Some("secret-value".into()),
        challenge: None,
        revocation: None,
        credentials: credentials(token),
    }
}

fn slot(keychain: &Arc<Keychain>) -> Arc<Slot> {
    SignIns::new(keychain.clone()).slot(&"a".into())
}

/// As after a start.
async fn stored(keychain: &Arc<Keychain>) -> Option<String> {
    let (item, _) = slot(keychain).open(&server(URL, None)).await.unwrap();
    item.and_then(|item| item.longest_lived())
        .map(|(_, token)| token)
}

async fn signed_in(keychain: &Arc<Keychain>) -> (Arc<Slot>, Handle) {
    let (slot, server) = (slot(keychain), server(URL, None));
    let (none, handle) = slot.open(&server).await.unwrap();
    assert!(none.is_none());
    assert!(!slot.is_signed_in());
    handle.replace(item("1")).await.unwrap();
    assert!(slot.is_signed_in());
    let (_, handle) = slot.open(&server).await.unwrap();
    (slot, handle)
}

#[tokio::test]
async fn refreshed_tokens_are_kept() {
    let keychain = Arc::new(Keychain::default());
    let (slot, handle) = signed_in(&keychain).await;
    assert_eq!(stored(&keychain).await.as_deref(), Some("refresh-1"));
    handle.save(credentials("2")).await.unwrap();
    assert_eq!(stored(&keychain).await.as_deref(), Some("refresh-2"));
    let text = "access-1 refresh-2 id-2 secret-value";
    assert_eq!(slot.redact(text), "*** *** *** ***");

    // They can be used even if they cannot be stored.
    *keychain.is_locked.lock().unwrap() = true;
    handle.save(credentials("3")).await.unwrap();
    let loaded = handle.load().await.unwrap().unwrap();
    assert_eq!(tokens(&loaded)["access_token"], "access-3");

    // An older one that was refused says nothing about the new one.
    *keychain.is_locked.lock().unwrap() = false;
    handle
        .on_refresh_token_rejected(&credentials("2"))
        .await
        .unwrap();
    assert!(handle.load().await.unwrap().is_some());
    handle
        .on_refresh_token_rejected(&credentials("3"))
        .await
        .unwrap();
    assert!(handle.load().await.unwrap().is_none());
    assert_eq!(stored(&keychain).await, None);
}

#[tokio::test]
async fn a_late_refresh_does_not_undo_a_sign_out() {
    let keychain = Arc::new(Keychain::default());
    let (slot, handle) = signed_in(&keychain).await;
    *keychain.is_locked.lock().unwrap() = true;
    let (item, deleted) = slot.clear().await.unwrap();
    assert!(item.is_some() && deleted.is_err());
    // To be tried again, but not to be used.
    assert!(slot.can_sign_out() && !slot.is_signed_in());
    assert!(handle.load().await.unwrap().is_none());
    assert!(slot.open(&server(URL, None)).await.unwrap().0.is_none());
    *keychain.is_locked.lock().unwrap() = false;
    let (again, deleted) = slot.clear().await.unwrap();
    assert!(again.is_none() && deleted.is_ok());
    assert!(!slot.can_sign_out());
    assert!(item.is_some());
    assert!(!slot.is_signed_in());
    handle.save(credentials("2")).await.unwrap();
    assert!(handle.load().await.unwrap().is_none());
    assert_eq!(*keychain.sign_in.lock().unwrap(), None);

    // Nor does a sign-in that was under way, or the refresh of an earlier one.
    assert!(handle.replace(self::item("3")).await.is_err());
    let (_, handle) = slot.open(&server(URL, None)).await.unwrap();
    let old = handle.clone();
    handle.replace(self::item("4")).await.unwrap();
    old.save(credentials("5")).await.unwrap();
    assert_eq!(stored(&keychain).await.as_deref(), Some("refresh-4"));
}

#[tokio::test]
async fn a_sign_in_that_cannot_be_stored_changes_nothing() {
    let keychain = Arc::new(Keychain::default());
    let (slot, handle) = signed_in(&keychain).await;
    *keychain.is_locked.lock().unwrap() = true;
    assert_eq!(handle.replace(item("2")).await, Err("locked".into()));
    let (item, _) = slot.open(&server(URL, None)).await.unwrap();
    assert_eq!(item.unwrap().longest_lived().unwrap().1, "refresh-1");
    assert!(
        self::slot(&keychain)
            .open(&server(URL, None))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn another_server_or_client_does_not_get_the_tokens() {
    for (other, is_same) in [
        (server(URL, None), true),
        (server(URL, Some("client")), true),
        (server(URL, Some("another")), false),
        (server("https://b/mcp", None), false),
    ] {
        let keychain = Arc::new(Keychain::default());
        signed_in(&keychain).await;
        let (item, _) = slot(&keychain).open(&other).await.unwrap();
        assert_eq!(item.is_some(), is_same);
        assert_eq!(stored(&keychain).await.is_some(), is_same);
    }
}
