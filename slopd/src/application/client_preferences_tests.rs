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

#[test]
fn a_new_device_past_the_limit_evicts_the_least_recently_written_overlay() {
    let temp = crate::test_support::fixture("client-preferences-eviction");
    let path = temp.join("preferences.json");
    let store = Store::new(path.clone(), EventPublisher::new(256));
    let mut revision = 0;
    let mut write = |device: &str, zoom: usize| {
        let reply = store
            .save(
                device,
                &wire::ClientPreferencesUpdate {
                    expected_revision: Some(revision),
                    device_json: Some(format!(r#"{{"zoom":{zoom}}}"#)),
                    ..Default::default()
                },
            )
            .unwrap();
        revision = reply.revision;
    };
    for index in 0..DEVICE_LIMIT {
        write(&format!("device-{index}"), index);
    }
    write("device-0", 100);
    write("newcomer", 1);
    write("another", 2);

    let reopened = Store::new(path.clone(), EventPublisher::new(4));
    assert_eq!(
        reopened.get("newcomer").unwrap().device_json,
        r#"{"zoom":1}"#
    );
    assert_eq!(
        reopened.get("another").unwrap().device_json,
        r#"{"zoom":2}"#
    );
    assert_eq!(
        reopened.get("device-0").unwrap().device_json,
        r#"{"zoom":100}"#
    );
    assert_eq!(reopened.get("device-1").unwrap().device_json, "{}");
    assert_eq!(reopened.get("device-2").unwrap().device_json, "{}");
    assert_eq!(
        reopened.get("device-3").unwrap().device_json,
        r#"{"zoom":3}"#
    );
    let saved: Preferences = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.devices.len(), DEVICE_LIMIT);
    assert_eq!(saved.device_written.len(), DEVICE_LIMIT);
}

#[test]
fn overlays_from_files_without_write_stamps_are_evicted_first() {
    let mut preferences = Preferences::default();
    for index in 0..DEVICE_LIMIT {
        preferences
            .devices
            .insert(format!("legacy-{index}"), serde_json::Map::new());
    }
    preferences
        .devices
        .insert("current".into(), serde_json::Map::new());
    preferences.device_written.insert("legacy-0".into(), 5);
    preferences.device_written.insert("current".into(), 6);
    preferences.evict_stale_devices("current");
    assert_eq!(preferences.devices.len(), DEVICE_LIMIT);
    assert!(preferences.devices.contains_key("legacy-0"));
    assert!(preferences.devices.contains_key("current"));
    assert!(!preferences.devices.contains_key("legacy-1"));
}

#[test]
fn a_deeply_nested_raw_value_document_is_rejected_without_overflowing_the_stack() {
    // Isolated so the abort serde_json < 1.0.157 causes fails this test, not the whole run.
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let temp = crate::test_support::fixture("client-preferences-nesting");
    let store = Store::new(temp.join("preferences.json"), EventPublisher::new(4));
    let hostile = crate::test_support::nested_raw_value_json(120);
    assert!(hostile.len() <= DOCUMENT_LIMIT);
    let update = wire::ClientPreferencesUpdate {
        expected_revision: Some(0),
        shared_json: Some(format!(r#"{{"theme":{hostile}}}"#)),
        device_json: None,
    };
    let saved = crate::test_support::on_worker_stack(|| store.save("phone", &update));
    assert!(matches!(saved, Err(SaveError::Invalid)));
    assert_eq!(store.get("phone").unwrap().revision, 0);
}
