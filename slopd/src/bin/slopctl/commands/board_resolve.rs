//! Board lookup for slopctl: boards and columns by name or ID, cards by key, earlier key
//! or ID, against one catalog read. Also the card a created task or worker links to.
//! The daemon still validates membership under its own transaction.
use super::super::http::{Endpoint, request};
use super::board::fetch;
use crate::shared::protocol::routes;
use crate::shared::wire::{BoardCard, BoardCatalog, BoardColumn, ProjectBoard};
use serde_json::{Value, json};

pub(super) fn names<'a>(items: impl Iterator<Item = &'a str>) -> String {
    items.collect::<Vec<_>>().join(", ")
}

/// An exact ID, then a case-insensitive name or key prefix. Without a reference, the only
/// active board.
pub(super) fn find_board<'a>(
    catalog: &'a BoardCatalog,
    reference: Option<&str>,
    archived: bool,
) -> Result<&'a ProjectBoard, String> {
    let candidates = || {
        catalog
            .boards
            .iter()
            .filter(move |board| archived || !board.archived)
    };
    let Some(reference) = reference else {
        let active: Vec<_> = catalog.boards.iter().filter(|b| !b.archived).collect();
        return match active.as_slice() {
            [board] => Ok(board),
            [] => Err("no active board is visible".into()),
            _ => Err(format!(
                "several boards are active; pass --board with one of: {}",
                names(active.iter().map(|b| b.name.as_str()))
            )),
        };
    };
    if let Some(board) = candidates().find(|board| board.id == reference) {
        return Ok(board);
    }
    let matches: Vec<_> = candidates()
        .filter(|board| {
            board.name.eq_ignore_ascii_case(reference)
                || board.prefix.eq_ignore_ascii_case(reference)
        })
        .collect();
    match matches.as_slice() {
        [board] => Ok(board),
        [] => Err(format!(
            "board {reference} not found; boards: {}",
            names(candidates().map(|b| b.name.as_str()))
        )),
        _ => Err(format!(
            "{reference} names several boards; use the board ID"
        )),
    }
}

pub(super) fn find_column<'a>(
    board: &'a ProjectBoard,
    reference: &str,
) -> Result<&'a BoardColumn, String> {
    board
        .columns
        .iter()
        .find(|column| column.id == reference)
        .or_else(|| {
            board
                .columns
                .iter()
                .find(|column| column.name.eq_ignore_ascii_case(reference))
        })
        .ok_or_else(|| {
            format!(
                "column {reference} not found on {}; columns: {}",
                board.name,
                names(board.columns.iter().map(|c| c.name.as_str()))
            )
        })
}

/// The column of a board that holds a role.
pub(super) fn find_role_column<'a>(
    board: &'a ProjectBoard,
    role: &str,
) -> Result<&'a BoardColumn, String> {
    board
        .columns
        .iter()
        .find(|column| column.role == role)
        .ok_or_else(|| {
            format!(
                "{} has no {role} column; set one with `slopctl board column-role COLUMN {role}`",
                board.name
            )
        })
}

fn names_card(card: &BoardCard, reference: &str) -> bool {
    card.id == reference
        || card.key.eq_ignore_ascii_case(reference)
        || card
            .previous_keys
            .iter()
            .any(|key| key.eq_ignore_ascii_case(reference))
}

/// Cards on the boards and, when the catalog holds them, archived cards.
pub(super) fn locate(
    catalog: &BoardCatalog,
    matches: impl Fn(&BoardCard) -> bool,
) -> Vec<(&ProjectBoard, &BoardColumn, &BoardCard)> {
    let mut found = Vec::new();
    for board in &catalog.boards {
        for column in &board.columns {
            let held = column.cards.iter().chain(&column.archived_cards);
            for card in held.filter(|card| matches(card)) {
                found.push((board, column, card));
            }
        }
    }
    found
}

/// Current keys and IDs win over earlier keys, and active boards over archives.
pub(super) fn find_card<'a>(
    catalog: &'a BoardCatalog,
    reference: &str,
) -> Result<(&'a ProjectBoard, &'a BoardColumn, &'a BoardCard), String> {
    let rank = |board: &ProjectBoard, card: &BoardCard| {
        let current = card.id == reference || card.key.eq_ignore_ascii_case(reference);
        (!current, board.archived)
    };
    let found = locate(catalog, |card| names_card(card, reference));
    let best = found.iter().map(|(b, _, c)| rank(b, c)).min();
    let mut best_found = found
        .into_iter()
        .filter(|(b, _, c)| Some(rank(b, c)) == best);
    match (best_found.next(), best_found.next()) {
        (None, _) => Err(format!("card {reference} not found")),
        (Some(only), None) => Ok(only),
        (Some(_), Some(_)) => Err(format!("{reference} names several cards; use the card ID")),
    }
}

pub(super) fn card_on<'a>(
    board: &'a ProjectBoard,
    reference: &str,
) -> Result<&'a BoardCard, String> {
    board
        .columns
        .iter()
        .flat_map(|column| &column.cards)
        .find(|card| names_card(card, reference))
        .ok_or_else(|| format!("card {reference} is not on {}", board.name))
}

pub(super) fn writable_card<'a>(
    catalog: &'a BoardCatalog,
    reference: &str,
) -> Result<(&'a ProjectBoard, &'a BoardCard), String> {
    card_for(catalog, reference, false)
}

/// A card on an active board; an archived card only when the edit acts on archived cards.
pub(super) fn card_for<'a>(
    catalog: &'a BoardCatalog,
    reference: &str,
    archived_ok: bool,
) -> Result<(&'a ProjectBoard, &'a BoardCard), String> {
    let (board, _, card) = find_card(catalog, reference)?;
    if board.archived {
        return Err(format!("{} is on an archived board", card.key));
    }
    if card.archived_ms != 0 && !archived_ok {
        return Err(format!(
            "{key} is archived; restore it first with `slopctl board restore {key}`",
            key = card.key
        ));
    }
    Ok((board, card))
}

pub(super) struct LinkTarget<'a> {
    board: String,
    /// Resolved ID: the daemon matches exactly, the CLI case-insensitively.
    card: String,
    reference: &'a str,
}

fn writable_card_target<'a>(
    endpoint: &Endpoint,
    session: &str,
    reference: &'a str,
) -> Result<LinkTarget<'a>, String> {
    let catalog = fetch(
        endpoint,
        session,
        &super::board::Fetch::cards([&reference.to_owned()]),
    )?;
    if !catalog.can_write {
        return Err("board write access required".into());
    }
    let (board, card) = writable_card(&catalog, reference)?;
    Ok(LinkTarget {
        board: board.id.clone(),
        card: card.id.clone(),
        reference,
    })
}

pub(super) fn attachment_target<'a>(
    endpoint: &Endpoint,
    session: &str,
    card: Option<&'a str>,
) -> Result<Option<LinkTarget<'a>>, String> {
    card.map(|key| writable_card_target(endpoint, session, key))
        .transpose()
}

pub(super) fn attach_created(
    endpoint: &Endpoint,
    session: &str,
    target: Option<LinkTarget<'_>>,
    result: &Value,
) -> Result<(), String> {
    let Some(LinkTarget {
        board,
        card,
        reference,
    }) = target
    else {
        return Ok(());
    };
    let id = result
        .pointer("/task/id")
        .and_then(Value::as_str)
        .ok_or("missing created task ID")?;
    request(endpoint, session, "POST", routes::BOARDS, Some(json!({"action":"link","board":board,"card":card,"kind":"task","text":id})))
        .map(|_| ())
        .map_err(|e| format!("Created task {id}. Attachment failed: {e}. Retry with slopctl board link {reference} task {id}"))
}
