use serde_json::json;

use super::*;

#[test]
fn kinds_serialize_with_their_dotted_name() {
    let kind = EventKind::CardMoved {
        card: CardRef {
            id: "c".into(),
            key: "SW-1".into(),
            board: "b".into(),
        },
        from: ColumnRef {
            id: "1".into(),
            name: "Backlog".into(),
            role: Some("backlog".into()),
            shadowed: None,
        },
        to: ColumnRef {
            id: "2".into(),
            name: "Review".into(),
            role: Some("review".into()),
            shadowed: None,
        },
    };
    let encoded = serde_json::to_value(&kind).expect("encodes");
    assert_eq!(encoded["kind"], json!(kind.name()));
    assert_eq!(
        serde_json::from_value::<EventKind>(encoded).expect("decodes"),
        kind
    );
    assert_eq!(kind.outbox(), Outbox::Board);
}

#[test]
fn columns_match_role_or_name() {
    let column = ColumnRef {
        id: "1".into(),
        name: "In progress".into(),
        role: Some("in_progress".into()),
        shadowed: None,
    };
    assert!(column.matches("in_progress"));
    assert!(column.matches("in progress"));
    assert!(!column.matches("review"));
}

#[test]
fn a_column_named_like_a_role_another_holds_matches_by_its_name_only() {
    let column = ColumnRef {
        id: "1".into(),
        name: "Done".into(),
        role: None,
        shadowed: Some("done".into()),
    };
    assert!(!column.matches("done"));
    assert!(column.matches("Done"));
}

#[test]
fn run_labels_parse_back_to_their_cause() {
    let actor = Actor::Run {
        flow: "deliver".into(),
        run: "r1".into(),
    };
    let cause = Actor::run_label(&actor.label()).expect("a run label");
    assert_eq!((cause.flow.as_str(), cause.run.as_str()), ("deliver", "r1"));
    assert_eq!(Actor::run_label("slop-1"), None);
    assert_eq!(Actor::run_label("flow:#r"), None);
}
