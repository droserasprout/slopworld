use super::*;

const ROOT: &str = "root-token";

#[tokio::test]
async fn exchanging_a_code_once_and_revoking_the_session_invalidates_live_leases() {
    let store = BrowserSessions::default();
    let code = store.mint(1).unwrap();
    let token = store.exchange(1, ROOT, &code, "phone").unwrap();
    assert!(store.exchange(1, ROOT, &code, "phone").is_none());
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
    assert!(store.exchange(2, ROOT, &code, "old").is_none());
    assert!(store.exchange(1, ROOT, &next_code, "old").is_none());
    let token = store.exchange(2, ROOT, &next_code, "new").unwrap();
    let lease = store.resolve(2, &token).unwrap();
    assert!(store.resolve(3, &token).is_none());
    assert!(!lease.is_valid());
}

#[test]
fn pairing_codes_are_six_digits() {
    let store = BrowserSessions::default();
    for _ in 0..MAX_CODES {
        let code = store.mint(1).unwrap();
        assert_eq!(code.len(), 6);
        assert!(code.bytes().all(|byte| byte.is_ascii_digit()));
    }
    assert!(store.mint(1).is_none());
}

#[test]
fn repeated_wrong_codes_withdraw_every_outstanding_code() {
    let store = BrowserSessions::default();
    let code = store.mint(1).unwrap();
    let wrong = if code == "000000" { "000001" } else { "000000" };
    for _ in 0..MAX_FAILURES - 1 {
        assert!(store.exchange(1, ROOT, wrong, "guess").is_none());
    }
    // A right code before the limit still pairs, and clears the count.
    let kept = store.mint(1).unwrap();
    assert!(store.exchange(1, ROOT, &kept, "owner").is_some());
    for _ in 0..MAX_FAILURES {
        assert!(store.exchange(1, ROOT, wrong, "guess").is_none());
    }
    assert!(store.exchange(1, ROOT, &code, "owner").is_none());
    // A fresh code works again.
    let fresh = store.mint(1).unwrap();
    assert!(store.exchange(1, ROOT, &fresh, "owner").is_some());
}

#[test]
fn sessions_survive_a_restart_and_the_file_holds_no_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser-sessions.json");
    let first = BrowserSessions::new(path.clone());
    let code = first.mint(0).unwrap();
    let token = first.exchange(0, ROOT, &code, "phone").unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains(&token));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let second = BrowserSessions::new(path);
    second.restore(ROOT);
    assert!(second.resolve(0, &token).unwrap().is_valid());
    assert_eq!(second.list(0).unwrap()[0].label, "phone");
    // Codes never outlive the process.
    assert!(second.exchange(0, ROOT, &code, "again").is_none());
}

#[test]
fn a_root_token_changed_while_stopped_drops_saved_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser-sessions.json");
    let first = BrowserSessions::new(path.clone());
    let code = first.mint(0).unwrap();
    let token = first.exchange(0, ROOT, &code, "phone").unwrap();

    let second = BrowserSessions::new(path.clone());
    second.restore("rotated");
    assert!(second.resolve(0, &token).is_none());
    // The file was rewritten, so restoring with the old root finds nothing either.
    let third = BrowserSessions::new(path);
    third.restore(ROOT);
    assert!(third.resolve(0, &token).is_none());
}

#[test]
fn revocation_and_root_rotation_reach_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser-sessions.json");
    let store = BrowserSessions::new(path.clone());
    let code = store.mint(0).unwrap();
    let revoked = store.exchange(0, ROOT, &code, "revoked").unwrap();
    let code = store.mint(0).unwrap();
    let rotated = store.exchange(0, ROOT, &code, "rotated").unwrap();
    let id = store
        .list(0)
        .unwrap()
        .into_iter()
        .find(|session| session.label == "revoked")
        .unwrap()
        .id;
    assert!(store.revoke(0, &id));
    let reloaded = BrowserSessions::new(path.clone());
    reloaded.restore(ROOT);
    assert!(reloaded.resolve(0, &revoked).is_none());
    assert!(reloaded.resolve(0, &rotated).is_some());

    // A root epoch bump clears the sessions, on disk too.
    assert!(store.list(1).unwrap().is_empty());
    let reloaded = BrowserSessions::new(path);
    reloaded.restore(ROOT);
    assert!(reloaded.resolve(0, &rotated).is_none());
}
