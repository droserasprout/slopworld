use super::*;

const ROOT: &str = "root-token";

impl BrowserSessions {
    /// One token, never renewing: how most tests look a session up.
    fn resolve(&self, generation: u64, token: &str, proof: Option<&str>) -> Option<BrowserLease> {
        let proof = proof.map_or(ProofCheck::Exempt, ProofCheck::Presented);
        self.admit(generation, [token], proof, false)
            .ok()
            .map(|admission| admission.lease)
    }
}

fn expiry_ms(lease: &BrowserLease) -> u64 {
    lease.expiry.borrow().unwrap().at_ms
}

#[tokio::test]
async fn exchanging_a_code_once_and_revoking_the_session_invalidates_live_leases() {
    let store = BrowserSessions::default();
    let code = store.mint(1).unwrap();
    let token = store.exchange(1, ROOT, &code, "phone").unwrap();
    store.exchange(1, ROOT, &code, "phone").unwrap_err();
    let lease = store.resolve(1, &token.cookie, Some(&token.proof)).unwrap();
    let list = store.list(1).unwrap();
    assert_eq!(list.len(), 1);
    assert_ne!(list[0].id, token.cookie);
    assert_eq!(store.revoke(1, &list[0].id), Revocation::Revoked);
    assert!(!lease.is_valid());
    lease.invalidated().await;
    assert!(
        store
            .resolve(1, &token.cookie, Some(&token.proof))
            .is_none()
    );
}

#[test]
fn a_stale_epoch_cannot_consume_codes_or_revoke_new_sessions() {
    let store = BrowserSessions::default();
    let code = store.mint(1).unwrap();
    let next_code = store.mint(2).unwrap();
    store.exchange(2, ROOT, &code, "old").unwrap_err();
    store.exchange(1, ROOT, &next_code, "old").unwrap_err();
    let token = store.exchange(2, ROOT, &next_code, "new").unwrap();
    let lease = store.resolve(2, &token.cookie, Some(&token.proof)).unwrap();
    assert!(
        store
            .resolve(3, &token.cookie, Some(&token.proof))
            .is_none()
    );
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
        store.exchange(1, ROOT, wrong, "guess").unwrap_err();
    }
    // A right code before the limit still pairs, and clears the count.
    let kept = store.mint(1).unwrap();
    store.exchange(1, ROOT, &kept, "owner").unwrap();
    for _ in 0..MAX_FAILURES {
        store.exchange(1, ROOT, wrong, "guess").unwrap_err();
    }
    store.exchange(1, ROOT, &code, "owner").unwrap_err();
    // A fresh code works again.
    let fresh = store.mint(1).unwrap();
    store.exchange(1, ROOT, &fresh, "owner").unwrap();
}

#[test]
fn sessions_survive_a_restart_and_the_file_holds_no_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser-sessions.json");
    let first = BrowserSessions::new(path.clone());
    let code = first.mint(0).unwrap();
    let token = first.exchange(0, ROOT, &code, "phone").unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains(&token.cookie));
    assert!(!text.contains(&token.proof));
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
    assert!(
        second
            .resolve(0, &token.cookie, Some(&token.proof))
            .unwrap()
            .is_valid()
    );
    assert_eq!(second.list(0).unwrap()[0].label, "phone");
    // Codes never outlive the process.
    second.exchange(0, ROOT, &code, "again").unwrap_err();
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
    assert!(
        second
            .resolve(0, &token.cookie, Some(&token.proof))
            .is_none()
    );
    // The file was rewritten, so restoring with the old root finds nothing either.
    let third = BrowserSessions::new(path);
    third.restore(ROOT);
    assert!(
        third
            .resolve(0, &token.cookie, Some(&token.proof))
            .is_none()
    );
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
    assert_eq!(store.revoke(0, &id), Revocation::Revoked);
    let reloaded = BrowserSessions::new(path.clone());
    reloaded.restore(ROOT);
    assert!(
        reloaded
            .resolve(0, &revoked.cookie, Some(&revoked.proof))
            .is_none()
    );
    assert!(
        reloaded
            .resolve(0, &rotated.cookie, Some(&rotated.proof))
            .is_some()
    );

    // A root epoch bump clears the sessions, on disk too.
    assert!(store.list(1).unwrap().is_empty());
    let reloaded = BrowserSessions::new(path);
    reloaded.restore(ROOT);
    assert!(
        reloaded
            .resolve(0, &rotated.cookie, Some(&rotated.proof))
            .is_none()
    );
}

#[test]
fn a_full_session_table_refuses_pairing_distinctly_and_keeps_the_code() {
    let store = BrowserSessions::default();
    for _ in 0..MAX_SESSIONS {
        let code = store.mint(1).unwrap();
        store.exchange(1, ROOT, &code, "browser").unwrap();
    }
    let code = store.mint(1).unwrap();
    assert_eq!(
        store.exchange(1, ROOT, &code, "late").unwrap_err(),
        PairingRefused::Full
    );
    let id = store.list(1).unwrap()[0].id.clone();
    assert_eq!(store.revoke(1, &id), Revocation::Revoked);
    store.exchange(1, ROOT, &code, "late").unwrap();
}

#[test]
fn leases_expire_by_wall_clock_even_when_monotonic_time_lags() {
    let store = BrowserSessions::default();
    let code = store.mint(1).unwrap();
    let token = store.exchange(1, ROOT, &code, "laptop").unwrap();
    let lease = store.resolve(1, &token.cookie, Some(&token.proof)).unwrap();
    let past = crate::clock::unix_ms() - 1;
    for session in store.state.lock().unwrap().sessions.values_mut() {
        session.expiry.at_ms = past;
    }
    assert!(
        store
            .resolve(1, &token.cookie, Some(&token.proof))
            .is_none()
    );
    assert!(!lease.is_valid());
}

#[test]
fn a_revocation_the_file_cannot_record_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser-sessions.json");
    let store = BrowserSessions::new(path.clone());
    let code = store.mint(0).unwrap();
    store.exchange(0, ROOT, &code, "leaked").unwrap();
    // A non-empty directory in the file's place makes every later write fail.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("keep"), "").unwrap();
    let id = store.list(0).unwrap()[0].id.clone();
    assert_eq!(store.revoke(0, &id), Revocation::Unsaved);
    assert_eq!(store.revoke(0, &id), Revocation::Missing);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resolving_a_cookie_never_waits_for_the_sessions_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser-sessions.json");
    let store = std::sync::Arc::new(BrowserSessions::new(path.clone()));
    let code = store.mint(0).unwrap();
    let token = store.exchange(0, ROOT, &code, "phone").unwrap();
    let writer = store.writer.clone().unwrap();
    // Holding the writer's lock stalls the next write.
    let slow_write = writer.written.lock().unwrap();

    let (done, resolved) = std::sync::mpsc::channel();
    let runtime = tokio::runtime::Handle::current();
    let resolver = store.clone();
    std::thread::spawn(move || {
        let _runtime = runtime.enter();
        done.send(
            resolver
                .resolve(1, &token.cookie, Some(&token.proof))
                .is_none(),
        )
        .unwrap();
    });
    assert!(
        resolved
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("resolve waited for the sessions file"),
        "a rotated root token resolves no session"
    );
    drop(slow_write);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let reloaded = BrowserSessions::new(path.clone());
        reloaded.restore(ROOT);
        if reloaded.list(0).unwrap().is_empty() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the pruned file was never written"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

#[test]
fn a_cookie_without_its_proof_resolves_only_where_no_proof_is_required() {
    let store = BrowserSessions::default();
    let code = store.mint(1).unwrap();
    let paired = store.exchange(1, ROOT, &code, "phone").unwrap();
    let other = store
        .exchange(1, ROOT, &store.mint(1).unwrap(), "laptop")
        .unwrap();
    assert_ne!(paired.cookie, paired.proof);
    assert!(store.resolve(1, &paired.cookie, None).is_some());
    assert!(store.resolve(1, &paired.cookie, Some("")).is_none());
    assert!(
        store
            .resolve(1, &paired.cookie, Some(&paired.cookie))
            .is_none()
    );
    // Another browser's proof does not vouch for this cookie.
    assert!(
        store
            .resolve(1, &paired.cookie, Some(&other.proof))
            .is_none()
    );
    assert!(store.resolve(1, &paired.proof, None).is_none());
}

#[test]
fn a_lease_past_half_its_ttl_renews_only_where_the_cookie_can_be_reissued() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser-sessions.json");
    let store = BrowserSessions::new(path.clone());
    let code = store.mint(0).unwrap();
    let paired = store.exchange(0, ROOT, &code, "phone").unwrap();
    let ttl_ms = u64::try_from(SESSION_TTL.as_millis()).unwrap();

    // A fresh session is not renewed, so most requests never touch the file.
    let fresh = store
        .admit(
            0,
            [paired.cookie.as_str()],
            ProofCheck::Presented(&paired.proof),
            true,
        )
        .unwrap();
    assert!(fresh.renewed.is_none());

    store.age(SESSION_TTL / 2 + Duration::from_secs(60));
    let open = store
        .resolve(0, &paired.cookie, Some(&paired.proof))
        .unwrap();
    let aged_ms = expiry_ms(&open);
    assert!(aged_ms < crate::clock::unix_ms() + ttl_ms / 2);
    // A request that cannot carry a cookie back must not outlive the browser's copy.
    let unrenewed = store
        .admit(
            0,
            [paired.cookie.as_str()],
            ProofCheck::Presented(&paired.proof),
            false,
        )
        .unwrap();
    assert!(unrenewed.renewed.is_none());
    assert_eq!(expiry_ms(&unrenewed.lease), aged_ms);

    let renewed = store
        .admit(
            0,
            [paired.cookie.as_str()],
            ProofCheck::Presented(&paired.proof),
            true,
        )
        .unwrap();
    assert_eq!(renewed.renewed.as_deref(), Some(paired.cookie.as_str()));
    let renewed_ms = expiry_ms(&renewed.lease);
    assert!(renewed_ms + 60_000 >= crate::clock::unix_ms() + ttl_ms);
    // Leases taken before the renewal follow it.
    assert_eq!(expiry_ms(&open), renewed_ms);

    // The renewal reaches the file, so a restart keeps it.
    let stored: StoredSessions =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(stored.sessions[0].expires_ms, renewed_ms);
}

#[tokio::test]
async fn an_open_socket_lease_outlives_its_first_expiry_once_renewed() {
    let store = BrowserSessions::default();
    let code = store.mint(1).unwrap();
    let paired = store.exchange(1, ROOT, &code, "laptop").unwrap();
    // A short deadline left: the monotonic one a socket waits on.
    store.age(SESSION_TTL.saturating_sub(Duration::from_millis(300)));
    let lease = store
        .resolve(1, &paired.cookie, Some(&paired.proof))
        .unwrap();
    let watcher = lease.clone();
    let ended = tokio::spawn(async move { watcher.invalidated().await });

    tokio::task::yield_now().await;
    store
        .admit(
            1,
            [paired.cookie.as_str()],
            ProofCheck::Presented(&paired.proof),
            true,
        )
        .unwrap()
        .renewed
        .unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(!ended.is_finished(), "the socket ended at the old expiry");
    assert!(lease.is_valid());

    let id = store.list(1).unwrap()[0].id.clone();
    assert_eq!(store.revoke(1, &id), Revocation::Revoked);
    tokio::time::timeout(Duration::from_secs(1), ended)
        .await
        .expect("revocation did not end the socket")
        .unwrap();
    assert!(!lease.is_valid());
}

#[test]
fn every_presented_token_is_tried_against_its_own_proof() {
    let store = BrowserSessions::default();
    let paired = store
        .exchange(1, ROOT, &store.mint(1).unwrap(), "phone")
        .unwrap();
    let other = store
        .exchange(1, ROOT, &store.mint(1).unwrap(), "laptop")
        .unwrap();
    // Planted values listed first do not hide the real cookie.
    let presented = ["planted", other.cookie.as_str(), paired.cookie.as_str()];
    store
        .admit(1, presented, ProofCheck::Presented(&paired.proof), false)
        .unwrap();
    store
        .admit(1, presented, ProofCheck::Presented("guess"), false)
        .unwrap_err();
    store
        .admit(
            1,
            ["planted", other.cookie.as_str()],
            ProofCheck::Presented(&paired.proof),
            false,
        )
        .unwrap_err();
}

#[test]
fn a_refusal_names_a_missing_proof_only_for_a_live_session() {
    let store = BrowserSessions::default();
    let paired = store
        .exchange(1, ROOT, &store.mint(1).unwrap(), "phone")
        .unwrap();
    let refused = |tokens: &[&str], proof| {
        store
            .admit(1, tokens.iter().copied(), proof, false)
            .unwrap_err()
    };
    assert_eq!(
        refused(&[paired.cookie.as_str()], ProofCheck::Missing),
        AdmitRefused::ProofMissing
    );
    assert_eq!(
        refused(&[paired.cookie.as_str()], ProofCheck::Presented("stale")),
        AdmitRefused::ProofMissing
    );
    assert_eq!(
        refused(&["unknown"], ProofCheck::Missing),
        AdmitRefused::NoSession
    );
    let id = store.list(1).unwrap()[0].id.clone();
    assert_eq!(store.revoke(1, &id), Revocation::Revoked);
    assert_eq!(
        refused(&[paired.cookie.as_str()], ProofCheck::Missing),
        AdmitRefused::NoSession,
        "a revoked session's cookie no longer reaches the proof check"
    );
    // A rotated root token drops every session.
    assert_eq!(
        store
            .admit(
                2,
                [paired.cookie.as_str()],
                ProofCheck::Presented(&paired.proof),
                false
            )
            .unwrap_err(),
        AdmitRefused::NoSession
    );
}
