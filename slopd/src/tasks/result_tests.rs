use super::*;

fn declared() -> Vec<ResultField> {
    vec![
        parse_declaration("verdict=approve|changes").unwrap(),
        parse_declaration("notes=text").unwrap(),
        parse_declaration("count=int").unwrap(),
        parse_declaration("ok=bool").unwrap(),
    ]
}

fn given(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn declarations_parse_kinds_and_choices() {
    let fields = declared();
    assert_eq!(fields[0].kind, FieldKind::Choice);
    assert_eq!(fields[0].choices, ["approve", "changes"]);
    assert_eq!(fields[1].kind, FieldKind::Text);
    assert_eq!(fields[2].kind, FieldKind::Int);
    assert_eq!(fields[3].kind, FieldKind::Bool);
    assert_eq!(describe(&fields[0]), "approve|changes");
}

#[test]
fn bad_declarations_are_refused() {
    for spec in [
        "verdict",
        "=text",
        "x=float",
        "x=a|a",
        "x=only|",
        "bad name=text",
    ] {
        assert!(parse_declaration(spec).is_err(), "{spec}");
    }
    let twice = vec![
        parse_declaration("a=text").unwrap(),
        parse_declaration("a=int").unwrap(),
    ];
    assert!(validate_declaration(&twice).is_err());
}

#[test]
fn flow_declarations_map_lists_to_choices() {
    let fields = declaration_from_json(
        &serde_json::json!({"verdict": ["approve", "changes"], "notes": "text"}),
    )
    .unwrap();
    assert_eq!(fields.len(), 2);
    let verdict = fields.iter().find(|f| f.name == "verdict").unwrap();
    assert_eq!(verdict.kind, FieldKind::Choice);
    declaration_from_json(&serde_json::json!({"x": 3})).unwrap_err();
    declaration_from_json(&serde_json::json!({"x": "float"})).unwrap_err();
    declaration_from_json(&serde_json::json!(["x"])).unwrap_err();
}

#[test]
fn choices_with_surrounding_whitespace_are_refused() {
    // A finish trims what it is given, so " yes " could never match a submitted value.
    let error = declaration_from_json(&serde_json::json!({"ok": [" yes ", " no "]})).unwrap_err();
    assert!(error.to_string().contains("invalid choice"), "{error}");
    declaration_from_json(&serde_json::json!({"ok": ["yes", "no "]})).unwrap_err();
    let fields = declaration_from_json(&serde_json::json!({"ok": ["yes", "no"]})).unwrap();
    let parsed = parse_fields(&fields, &given(&[("ok", " no ")])).unwrap();
    assert_eq!(parsed["ok"], FieldValue::Text("no".into()));
}

#[test]
fn a_complete_finish_parses_typed_values() {
    let fields = parse_fields(
        &declared(),
        &given(&[
            ("verdict", "changes"),
            ("notes", "fix the tests"),
            ("count", " 3 "),
            ("ok", "false"),
        ]),
    )
    .unwrap();
    assert_eq!(
        fields_json(&fields),
        serde_json::json!({"verdict": "changes", "notes": "fix the tests", "count": 3, "ok": false})
    );
}

#[test]
fn a_finish_is_refused_naming_the_field() {
    let all = [
        ("verdict", "approve"),
        ("notes", "n"),
        ("count", "1"),
        ("ok", "true"),
    ];
    let cases: [(&[(&str, &str)], &str); 5] = [
        (&all[1..], "verdict is missing"),
        (
            &[all[0], all[1], all[2], all[3], ("extra", "x")],
            "extra is not declared",
        ),
        (
            &[("verdict", "maybe"), all[1], all[2], all[3]],
            "verdict must be one of",
        ),
        (
            &[all[0], all[1], ("count", "three"), all[3]],
            "count must be an integer",
        ),
        (
            &[all[0], all[1], all[2], ("ok", "perhaps")],
            "ok must be true or false",
        ),
    ];
    for (pairs, message) in cases {
        let error = parse_fields(&declared(), &given(pairs)).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn a_task_without_a_declaration_takes_no_fields() {
    assert!(parse_fields(&[], &given(&[])).unwrap().is_empty());
    let error = parse_fields(&[], &given(&[("x", "1")])).unwrap_err();
    assert!(error.to_string().contains("declares no result fields"));
}

#[test]
fn values_round_trip_through_the_record_format() {
    let fields = parse_fields(
        &declared(),
        &given(&[
            ("verdict", "approve"),
            ("notes", "true"),
            ("count", "7"),
            ("ok", "true"),
        ]),
    )
    .unwrap();
    #[derive(Serialize, Deserialize)]
    struct Record {
        fields: Fields,
    }
    let text = toml::to_string(&Record {
        fields: fields.clone(),
    })
    .unwrap();
    let back: Record = toml::from_str(&text).unwrap();
    // A text value that reads like a bool stays text only if it was text; the record
    // keeps TOML's native types, so `"true"` the string stays a string.
    assert_eq!(back.fields, fields);
}
