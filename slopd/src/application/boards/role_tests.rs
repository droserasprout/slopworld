//! Column roles: the default template, one column per role, clearing and cascades.
use super::*;
use wire::BoardEdit;

fn board(tx: &Transaction<'_>) -> wire::ProjectBoard {
    snapshot::read(tx).unwrap().boards.remove(0)
}

fn set_role(tx: &Transaction<'_>, column: &str, role: &str) -> Result<Option<String>> {
    edits::apply(
        tx,
        &BoardEdit {
            action: "set-column-role".into(),
            board: "root".into(),
            column: column.into(),
            text: role.into(),
            ..Default::default()
        },
        "host",
    )
}

fn roles(board: &wire::ProjectBoard) -> Vec<(&str, &str)> {
    board
        .columns
        .iter()
        .map(|column| (column.name.as_str(), column.role.as_str()))
        .collect()
}

#[test]
fn a_new_board_types_every_default_column() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    assert_eq!(
        roles(&board(&tx)),
        [
            ("Backlog", "backlog"),
            ("Ready", "ready"),
            ("In progress", "in_progress"),
            ("Review", "review"),
            ("Blocked", "blocked"),
            ("Done", "done"),
        ]
    );
}

#[test]
fn a_held_role_is_refused_never_moved_and_clearing_frees_it() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    let columns = board(&tx).columns;
    let (backlog, done) = (&columns[0].id, &columns[5].id);
    let refused = set_role(&tx, backlog, "done").unwrap_err().to_string();
    assert!(refused.contains("Done already has role done"), "{refused}");
    assert_eq!(board(&tx).columns[5].role, "done");
    assert!(
        set_role(&tx, backlog, "finished")
            .unwrap_err()
            .to_string()
            .contains("role must be one of")
    );
    // Setting a column's own role again changes nothing.
    set_role(&tx, done, "done").unwrap();
    set_role(&tx, done, "").unwrap();
    set_role(&tx, backlog, "done").unwrap();
    let after = board(&tx);
    assert_eq!(after.columns[0].role, "done");
    assert_eq!(after.columns[5].role, "");
}

#[test]
fn removing_a_column_frees_its_role() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    let columns = board(&tx).columns;
    edits::apply(
        &tx,
        &BoardEdit {
            action: "remove-column".into(),
            board: "root".into(),
            column: columns[4].id.clone(),
            ..Default::default()
        },
        "host",
    )
    .unwrap();
    let held: i64 = tx
        .query_row(
            "SELECT count(*) FROM column_roles WHERE role='blocked'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(held, 0);
    set_role(&tx, &columns[0].id, "blocked").unwrap();
}

#[test]
fn roles_need_board_admin_access() {
    let action = Action::parse("set-column-role").unwrap();
    assert_eq!(action.access(), crate::config::BoardAccess::Admin);
    assert!(!action.targets_card());
}
