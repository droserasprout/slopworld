use super::*;

#[test]
fn overlapping_pollers_claim_each_catalog_once_without_delaying_other_catalogs() {
    let state = CatalogState::new(None, None);
    std::thread::scope(|scope| {
        let claims: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| state.claim(Catalog::Config, 2_000)))
            .collect();
        assert_eq!(
            claims
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .filter(|claimed| *claimed)
                .count(),
            1
        );
    });
    assert_eq!(state.deadline(2_000), 0);
    assert!(state.claim(Catalog::Presets, 2_000));
    assert!(state.claim(Catalog::Jukebox, 2_000));
    assert_eq!(state.deadline(2_000), 4_000);
    assert!(!state.claim(Catalog::Config, 3_999));
    assert!(state.claim(Catalog::Config, 4_000));
}

#[test]
fn a_failed_preset_stamp_is_not_retried_until_the_files_change() {
    let first = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    let second = first + std::time::Duration::from_secs(1);
    let mut stamps = PresetStamps::default();
    let attempts = std::cell::Cell::new(0);
    let fail = || {
        attempts.set(attempts.get() + 1);
        false
    };
    assert!(!stamps.reload_if_new(Some(first), fail));
    assert!(!stamps.reload_if_new(Some(first), fail));
    assert_eq!(attempts.get(), 1);
    assert!(!stamps.reload_if_new(Some(second), fail));
    assert_eq!(attempts.get(), 2);
    assert!(stamps.reload_if_new(Some(second + std::time::Duration::from_secs(1)), || true));
    assert_eq!(stamps.failed, None);
    assert!(
        !stamps.reload_if_new(Some(second + std::time::Duration::from_secs(1)), || panic!(
            "reloaded an unchanged stamp"
        ))
    );
}
