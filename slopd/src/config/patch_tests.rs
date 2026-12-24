use super::*;

#[test]
fn config_patches_reject_null_at_any_depth() {
    for patch in [
        serde_json::json!({"daemon": {"bind": null}}),
        serde_json::json!({"project": [{"name": "repo"}, null]}),
    ] {
        assert_eq!(
            json_to_toml(patch).unwrap_err().to_string(),
            "The config patch cannot contain null values."
        );
    }
}

#[test]
fn config_patch_conversion_preserves_signed_integers_and_floats() {
    let converted = json_to_toml(serde_json::json!({
        "min": i64::MIN,
        "max": i64::MAX,
        "fraction": 1.25,
    }))
    .unwrap();
    assert_eq!(converted["min"].as_integer(), Some(i64::MIN));
    assert_eq!(converted["max"].as_integer(), Some(i64::MAX));
    assert_eq!(converted["fraction"].as_float(), Some(1.25));
}

#[test]
fn config_patches_reject_integers_above_toml_range() {
    for value in [i64::MAX as u64 + 1, u64::MAX] {
        json_to_toml(serde_json::json!(value)).unwrap_err();
    }
    assert_eq!(
        json_to_toml(serde_json::json!(2_f64.powi(63)))
            .unwrap()
            .as_float(),
        Some(2_f64.powi(63))
    );
}

#[test]
fn json_patch_conversion_rejects_null_and_preserves_nested_values() {
    let value = json_to_toml(serde_json::json!({
        "enabled": true,
        "count": 3,
        "nested": ["one", false],
    }))
    .unwrap();
    assert_eq!(value["enabled"].as_bool(), Some(true));
    assert_eq!(value["count"].as_integer(), Some(3));
    assert_eq!(value["nested"][0].as_str(), Some("one"));
    assert_eq!(value["nested"][1].as_bool(), Some(false));
    json_to_toml(serde_json::Value::Null).unwrap_err();
}
