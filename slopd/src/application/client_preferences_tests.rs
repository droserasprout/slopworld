use super::*;

#[test]
fn commit_preserves_other_devices_and_rejects_stale_writes() {
    let temp = crate::test_support::fixture("client-preferences");
    let path = temp.join("preferences.json");
    let events = EventPublisher::new(4);
    let mut subscriber = events.subscribe();
    let store = Store::new(path.clone(), events.clone());
    let update = wire::ClientPreferencesUpdate {
        expected_revision: Some(0),
        shared_json: Some(r#"{"theme":"light"}"#.into()),
        device_json: Some(r#"{"zoom":2}"#.into()),
    };

    assert_eq!(store.get("phone").unwrap().device_json, "{}");
    assert_eq!(store.save("phone", &update).unwrap().revision, 1);
    assert!(matches!(
        subscriber.try_recv().unwrap().event(),
        Event::ClientPreferencesChanged { revision: 1 }
    ));
    assert!(matches!(
        store.save("desktop", &update),
        Err(SaveError::Conflict)
    ));

    let reopened = Store::new(path, events);
    assert_eq!(
        reopened.get("desktop").unwrap().shared_json,
        r#"{"theme":"light"}"#
    );
    assert_eq!(reopened.get("desktop").unwrap().device_json, "{}");
    assert_eq!(reopened.get("phone").unwrap().device_json, r#"{"zoom":2}"#);
}

#[test]
fn a_failed_write_preserves_the_accepted_revision_and_emits_nothing() {
    let temp = crate::test_support::fixture("client-preferences-failure");
    let path = temp.join("preferences.json");
    let events = EventPublisher::new(4);
    let mut subscriber = events.subscribe();
    let store = Store::new(path.clone(), events);
    assert_eq!(store.get("phone").unwrap().revision, 0);
    std::fs::create_dir(&path).unwrap();

    assert!(matches!(
        store.save(
            "phone",
            &wire::ClientPreferencesUpdate {
                expected_revision: Some(0),
                device_json: Some(r#"{"zoom":2}"#.into()),
                ..Default::default()
            }
        ),
        Err(SaveError::Storage(_))
    ));
    assert_eq!(store.get("phone").unwrap().revision, 0);
    assert!(subscriber.try_recv().is_err());
}
