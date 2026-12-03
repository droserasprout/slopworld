use super::*;

#[tokio::test]
async fn exchanging_a_code_once_and_revoking_the_session_invalidates_live_leases() {
    let store = BrowserSessions::default();
    let code = store.mint(1).unwrap();
    let token = store.exchange(1, &code, "phone").unwrap();
    assert!(store.exchange(1, &code, "phone").is_none());
    let lease = store.resolve(1, &token).unwrap();
    let list = store.list(1).unwrap();
    assert_eq!(list.len(), 1);
    assert_ne!(list[0].id, token);
    assert!(store.revoke(1, &list[0].id));
    assert!(!lease.is_valid());
    lease.invalidated().await;
    assert!(store.resolve(1, &token).is_none());
}

#[test]
fn a_stale_epoch_cannot_consume_codes_or_revoke_new_sessions() {
    let store = BrowserSessions::default();
    let code = store.mint(1).unwrap();
    let next_code = store.mint(2).unwrap();
    assert!(store.exchange(2, &code, "old").is_none());
    assert!(store.exchange(1, &next_code, "old").is_none());
    let token = store.exchange(2, &next_code, "new").unwrap();
    let lease = store.resolve(2, &token).unwrap();
    assert!(store.resolve(3, &token).is_none());
    assert!(!lease.is_valid());
}
