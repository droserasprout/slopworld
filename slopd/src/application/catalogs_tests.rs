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
fn the_poller_skips_a_failed_stamp_until_the_files_change() {
    let at = |secs| Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs));
    let mut stamps = Stamps::default();
    let attempts = std::cell::Cell::new(0);
    let fail = || {
        attempts.set(attempts.get() + 1);
        Err(())
    };
    stamps.reload_if_new(at(1), false, fail).unwrap_err();
    assert_eq!(stamps.reload_if_new(at(1), false, fail), Ok(false));
    assert_eq!(attempts.get(), 1);
    // A mutation retries the same stamp to report its error.
    stamps.reload_if_new(at(1), true, fail).unwrap_err();
    assert_eq!(attempts.get(), 2);
    stamps.reload_if_new(at(2), false, fail).unwrap_err();
    assert_eq!(attempts.get(), 3);
    assert_eq!(
        stamps.reload_if_new(at(3), false, || Ok::<_, ()>(())),
        Ok(true)
    );
    assert_eq!(stamps.failed, None);
    assert_eq!(
        stamps.reload_if_new(at(3), true, || -> Result<(), ()> {
            panic!("reloaded an unchanged stamp")
        }),
        Ok(false)
    );
}
