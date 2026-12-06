//! Publication contracts without a session runtime or persistence adapter.
use super::*;
use crate::config::transactions::ConfigChange;

fn config(token: &str) -> Config {
    let mut config = Config::default();
    config.daemon.token = token.into();
    config
}

#[tokio::test]
async fn settings_lock_excludes_rotation_until_credentials_and_epoch_can_publish_together() {
    let config_authority = ConfigAuthority::new(
        config("old"),
        crate::credentials::CredentialStore::default(),
    );
    let settings = config_authority.daemon_settings();
    let mut changes = config_authority.auth_changes();
    let read = config_authority.read_config().await;
    let publication = config_authority.publish_config(ConfigChange {
        new: config("new"),
        root_token_changed: true,
    });
    tokio::pin!(publication);
    // Poll the writer while the reader is held; no sleep or scheduler race is needed.
    assert!(futures::poll!(&mut publication).is_pending());
    assert_eq!(config_authority.root_generation(), 0);
    assert!(matches!(
        changes.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    assert_eq!(read.daemon.token, "old");
    drop(read);
    assert_eq!(publication.await, "new");
    assert_eq!(settings.snapshot().await.token, "new");
    assert_eq!(config_authority.root_generation(), 1);
    assert_eq!(config_authority.auth_generation(), 1);
    assert!(matches!(
        changes.try_recv().unwrap(),
        AuthChange::RootTokenChanged
    ));
    assert!(config_authority.resolve_cap(Some("old")).await.is_none());
    assert!(matches!(
        config_authority.resolve_cap(Some("new")).await,
        Some(crate::credentials::Cap::Root)
    ));
}

/// Pairing reads the root generation and token together. Read one after the other, a
/// rotation landing between them pairs the old generation with the new token, and a
/// browser session stored that way survives a restart under the rotated token.
#[tokio::test]
async fn root_identity_never_pairs_an_old_generation_with_a_new_token() {
    let config_authority = ConfigAuthority::new(
        config("old"),
        crate::credentials::CredentialStore::default(),
    );
    assert_eq!(config_authority.root_identity().await, (0, "old".into()));
    let read = config_authority.read_config().await;
    let publication = config_authority.publish_config(ConfigChange {
        new: config("new"),
        root_token_changed: true,
    });
    tokio::pin!(publication);
    assert!(futures::poll!(&mut publication).is_pending());
    // Queued behind the rotation: it must see both halves of it or neither.
    let identity = config_authority.root_identity();
    tokio::pin!(identity);
    assert!(futures::poll!(&mut identity).is_pending());
    drop(read);
    publication.await;
    assert_eq!(identity.await, (1, "new".into()));
}

#[tokio::test]
async fn unchanged_credentials_preserve_epochs_and_settings_reader_outlives_owner() {
    let config_authority = ConfigAuthority::new(
        config("root"),
        crate::credentials::CredentialStore::default(),
    );
    let settings = config_authority.daemon_settings();
    let mut changes = config_authority.auth_changes();
    let mut next = config("root");
    next.daemon.usage_poll_secs += 60;
    let expected = next.daemon.usage_poll_secs;
    config_authority
        .publish_config(ConfigChange {
            new: next,
            root_token_changed: false,
        })
        .await;
    assert_eq!(config_authority.root_generation(), 0);
    assert_eq!(config_authority.auth_generation(), 0);
    assert!(matches!(
        changes.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    drop(config_authority);
    assert_eq!(settings.snapshot().await.usage_poll_secs, expected);
}

#[tokio::test]
async fn credential_writes_do_not_stall_authentication_or_publish_before_persisting() {
    let root = crate::test_support::fixture("credential-write-admission");
    let authority = Arc::new(ConfigAuthority::new(
        config("root"),
        crate::credentials::CredentialStore::load_data(&root).unwrap(),
    ));
    let first = authority
        .mint_launch_credential("first", "first-id")
        .await
        .unwrap();
    // Hold the next write on its blocking thread, as a slow disk would.
    let (reached, release) = authority.pause_grants_persist();
    let minting = tokio::spawn({
        let authority = authority.clone();
        async move {
            authority
                .mint_launch_credential("second", "second-id")
                .await
        }
    });
    reached.notified().await;
    let resolved = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        authority.resolve_cap(Some("root")),
    )
    .await
    .expect("authentication waited for a credential write");
    assert!(matches!(resolved, Some(crate::credentials::Cap::Root)));
    assert!(authority.resolve_cap(Some(&first)).await.is_some());
    assert_eq!(
        authority.grant_count().await,
        1,
        "published before persisting"
    );
    release.send(()).unwrap();
    let second = minting.await.unwrap().unwrap();
    assert!(authority.resolve_cap(Some(&second)).await.is_some());
    let reloaded = crate::credentials::CredentialStore::load_data(&root).unwrap();
    assert!(reloaded.resolve(Some(&second), "root").is_some());

    // A failed write publishes the store's own rollback: no unpersisted token.
    let fault = crate::paths::fail_writes(&root.join("credentials.toml"));
    authority
        .mint_launch_credential("third", "third-id")
        .await
        .unwrap_err();
    drop(fault);
    assert_eq!(authority.grant_count().await, 2);
}
