//! Board output: aligned text for people, the wire shapes with `--json`. `board`
//! resolves references and edits; this module only renders what it resolved.
use super::super::format::{age, print_json};
use crate::shared::wire::{BoardCard, BoardCatalog, BoardColumn, BoardLink, ProjectBoard};
use serde_json::{Value, json};

pub(super) fn list(catalog: &BoardCatalog, json_output: bool) {
    if json_output {
        print_json(&Value::Array(
            catalog
                .boards
                .iter()
                .map(|b| json!({"id":b.id,"name":b.name,"prefix":b.prefix,"archived":b.archived}))
                .collect(),
        ));
        return;
    }
    for board in &catalog.boards {
        let cards: usize = board.columns.iter().map(|c| c.cards.len()).sum();
        let archived = if board.archived { "  archived" } else { "" };
        outln!(
            "{}  {}  {}  {cards} cards{archived}",
            board.id,
            board.prefix,
            board.name
        );
    }
}

/// A filtered board leaves out the columns the filter emptied.
pub(super) fn board(board: &ProjectBoard, filtered: bool, json_output: bool) {
    if json_output {
        print_json(&serde_json::to_value(board).unwrap_or_default());
    } else {
        out!("{}", board_lines(board, filtered));
    }
}

pub(super) fn board_lines(board: &ProjectBoard, filtered: bool) -> String {
    let mut out = String::new();
    let archived = if board.archived { "  (archived)" } else { "" };
    out.push_str(&format!("{}  {}{archived}\n", board.name, board.prefix));
    let width = board
        .columns
        .iter()
        .flat_map(|c| &c.cards)
        .map(|c| c.key.len())
        .max()
        .unwrap_or(0);
    for column in &board.columns {
        if filtered && column.cards.is_empty() {
            continue;
        }
        let role = if column.role.is_empty() {
            String::new()
        } else {
            format!("  [{}]", column.role)
        };
        out.push_str(&format!(
            "\n{} ({}){role}\n",
            column.name,
            column.cards.len()
        ));
        for card in &column.cards {
            out.push_str(&format!("  {:width$}  {}\n", card.key, card_traits(card)));
        }
    }
    out
}

/// Title, then whatever the card carries: labels, assignee, priority, progress, discussion.
fn card_traits(card: &BoardCard) -> String {
    let mut line = card.title.clone();
    for label in &card.labels {
        line.push_str(&format!("  #{label}"));
    }
    if !card.assignee.is_empty() {
        line.push_str(&format!("  @{}", card.assignee));
    }
    if !card.priority.is_empty() {
        line.push_str(&format!("  !{}", card.priority));
    }
    if !card.checklist.is_empty() {
        let done = card.checklist.iter().filter(|item| item.done).count();
        line.push_str(&format!("  {done}/{} done", card.checklist.len()));
    }
    // Summary reads carry the count without the comments.
    if card.comment_count > 0 {
        let count = card.comment_count;
        let noun = if count == 1 { "comment" } else { "comments" };
        line.push_str(&format!("  {count} {noun}"));
    }
    line
}

/// Archived cards as `board show --archived` lists them: key, the column each left, when.
pub(super) fn archived(
    board: &ProjectBoard,
    cards: &[(&BoardColumn, &BoardCard)],
    json_output: bool,
) {
    if json_output {
        print_json(&Value::Array(
            cards
                .iter()
                .map(|(column, card)| card_json(board, column, card))
                .collect(),
        ));
    } else {
        out!("{}", archived_lines(board, cards));
    }
}

pub(super) fn archived_lines(board: &ProjectBoard, cards: &[(&BoardColumn, &BoardCard)]) -> String {
    let mut out = format!(
        "{}  {}  archived ({})\n",
        board.name,
        board.prefix,
        cards.len()
    );
    let key = cards.iter().map(|(_, c)| c.key.len()).max().unwrap_or(0);
    let column = cards.iter().map(|(c, _)| c.name.len()).max().unwrap_or(0);
    for (from, card) in cards {
        out.push_str(&format!(
            "  {:key$}  {:column$}  {}  {}\n",
            card.key,
            from.name,
            local_date(card.archived_ms),
            card_traits(card)
        ));
    }
    out
}

/// A local date for archive listings, where ages blur together.
fn local_date(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|at| {
            at.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}

fn card_json(board: &ProjectBoard, column: &BoardColumn, card: &BoardCard) -> Value {
    let mut value = serde_json::to_value(card).unwrap_or_default();
    if let Some(fields) = value.as_object_mut() {
        fields.insert("board".into(), json!(board.id));
        fields.insert("column".into(), json!(column.name));
        fields.insert("column_role".into(), json!(column.role));
    }
    value
}

/// One line after an edit.
pub(super) fn card_summary(
    board: &ProjectBoard,
    column: &BoardColumn,
    card: &BoardCard,
    json_output: bool,
) {
    if json_output {
        print_json(&card_json(board, column, card));
    } else {
        outln!("{}  {}  {}", card.key, column.name, card_traits(card));
    }
}

/// A new card's key alone on the first line, so a caller can take it without parsing.
pub(super) fn new_card(
    board: &ProjectBoard,
    column: &BoardColumn,
    card: &BoardCard,
    json_output: bool,
) {
    if json_output {
        print_json(&card_json(board, column, card));
    } else {
        outln!("{}", card.key);
        outln!("{}  {}", column.name, card_traits(card));
    }
}

pub(super) fn card(
    catalog: &BoardCatalog,
    board: &ProjectBoard,
    column: &BoardColumn,
    card: &BoardCard,
    activity: bool,
    json_output: bool,
) {
    if json_output {
        let mut value = card_json(board, column, card);
        if !activity && let Some(fields) = value.as_object_mut() {
            fields.remove("activity");
        }
        print_json(&value);
    } else {
        out!("{}", card_lines(catalog, board, column, card, activity));
    }
}

/// Card links name their destination by key and title; JSON keeps the stored ID.
pub(super) fn card_lines(
    catalog: &BoardCatalog,
    board: &ProjectBoard,
    column: &BoardColumn,
    card: &BoardCard,
    activity: bool,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("{}  {}\n", card.key, card.title));
    let field = |out: &mut String, name: &str, value: &str| {
        if !value.is_empty() {
            out.push_str(&format!("{name:<10}{value}\n"));
        }
    };
    field(
        &mut out,
        "board",
        &format!("{} / {}", board.name, column.name),
    );
    field(&mut out, "assignee", &card.assignee);
    field(&mut out, "priority", &card.priority);
    field(&mut out, "labels", &card.labels.join(", "));
    // Zero is unknown: a card older than its times, with no recorded history.
    let dated = |ms: i64| match u64::try_from(ms) {
        Ok(at) if at > 0 => format!("{} ({})", local_date(ms), age(at)),
        _ => String::new(),
    };
    field(&mut out, "created", &dated(card.created_ms));
    field(&mut out, "updated", &dated(card.updated_ms));
    field(&mut out, "archived", &dated(card.archived_ms));
    field(&mut out, "id", &card.id);
    field(&mut out, "was", &card.previous_keys.join(", "));
    if !card.description.is_empty() {
        out.push_str(&format!("\n{}\n", card.description.trim_end()));
    }
    section(&mut out, "Checklist", &card.checklist, |item| {
        let mark = if item.done { "x" } else { " " };
        format!("[{mark}] {}  {}", item.id, item.text)
    });
    section(&mut out, "Links", &card.links, |link| {
        format!("{}  {}", link.kind, link_target(catalog, link))
    });
    section(&mut out, "Pictures", &card.attachments, |picture| {
        format!(
            "{}  {}  {} bytes  {}",
            picture.id, picture.name, picture.size, picture.author
        )
    });
    section(&mut out, "Comments", &card.comments, |comment| {
        entry(
            comment.id,
            &comment.author,
            comment.timestamp_ms,
            &comment.text,
        )
    });
    if activity {
        section(&mut out, "Activity", &card.activity, |event| {
            entry(event.id, &event.author, event.timestamp_ms, &event.text)
        });
    }
    out
}

/// A card link reads as the linked card's key and title, archived ones marked; the
/// stored text stands when the catalog does not carry the card.
fn link_target(catalog: &BoardCatalog, link: &BoardLink) -> String {
    let linked = (link.kind == "card")
        .then(|| super::board_resolve::locate(catalog, |card| card.id == link.target))
        .and_then(|found| found.into_iter().next());
    match linked {
        Some((_, _, card)) if card.archived_ms != 0 => {
            format!("{}  {}  (archived)", card.key, card.title)
        }
        Some((_, _, card)) => format!("{}  {}", card.key, card.title),
        None => link.target.clone(),
    }
}

fn section<T>(out: &mut String, title: &str, items: &[T], line: impl Fn(&T) -> String) {
    if items.is_empty() {
        return;
    }
    out.push_str(&format!("\n{title}\n"));
    for item in items {
        out.push_str(&format!("  {}\n", line(item)));
    }
}

/// Comment and activity entries: ID, author and age, then the text indented below.
fn entry(id: i64, author: &str, timestamp_ms: i64, text: &str) -> String {
    let when = age(u64::try_from(timestamp_ms).unwrap_or_default());
    let mut line = format!("{id}  {author}  {when}");
    for text_line in text.trim_end().lines() {
        line.push_str(&format!("\n    {text_line}"));
    }
    line
}
