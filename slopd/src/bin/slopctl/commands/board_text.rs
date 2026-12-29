//! Board output: aligned text for people, the wire shapes with `--json`. `board`
//! resolves references and edits; this module only renders what it resolved.
use super::super::format::{age, one_line, print_json};
use crate::shared::wire::{
    BoardCard, BoardCatalog, BoardColumn, BoardComment, BoardLink, ProjectBoard,
};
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
            one_line(&board.name)
        );
    }
}

/// A column with more cards ends with a count, so a long backlog does not fill the reader's
/// context.
const COLUMN_LIMIT: usize = 30;

/// How much of a board `board show` prints.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct BoardView<'a> {
    /// The cards passed a filter: every match prints, and emptied columns are left out.
    pub(super) filtered: bool,
    /// Every card of every column.
    pub(super) whole: bool,
    /// JSON keeps descriptions and checklists.
    pub(super) full: bool,
    /// The lowercase text searched for; matches the card's line does not show are quoted.
    pub(super) search: Option<&'a str>,
}

pub(super) fn board(board: &ProjectBoard, view: &BoardView<'_>, json_output: bool) {
    if json_output {
        print_json(&board_json(board, view.full));
    } else {
        out!("{}", board_lines(board, view));
    }
}

/// The board on the wire, its cards [shortened](shorten).
pub(super) fn board_json(board: &ProjectBoard, full: bool) -> Value {
    let mut value = serde_json::to_value(board).unwrap_or_default();
    let columns = value.get_mut("columns").and_then(Value::as_array_mut);
    let cards = columns
        .into_iter()
        .flatten()
        .filter_map(|column| column.get_mut("cards")?.as_array_mut());
    cards.flatten().for_each(|card| shorten(card, full));
    value
}

/// One shape for every list: the discussion and pictures are left to `board card`, and the
/// description and checklist to `full`.
fn shorten(card: &mut Value, full: bool) {
    let Some(card) = card.as_object_mut() else {
        return;
    };
    for field in ["activity", "attachments", "comments"] {
        card.remove(field);
    }
    if !full {
        card.remove("checklist");
        card.remove("description");
    }
}

pub(super) fn board_lines(board: &ProjectBoard, view: &BoardView<'_>) -> String {
    let mut out = String::new();
    let archived = if board.archived { "  (archived)" } else { "" };
    out.push_str(&format!(
        "{}  {}{archived}\n",
        one_line(&board.name),
        board.prefix
    ));
    let width = board
        .columns
        .iter()
        .flat_map(|c| &c.cards)
        .map(|c| c.key.len())
        .max()
        .unwrap_or(0);
    if view.filtered && board.columns.iter().all(|column| column.cards.is_empty()) {
        out.push_str("No cards match.\n");
        return out;
    }
    for column in &board.columns {
        if view.filtered && column.cards.is_empty() {
            continue;
        }
        let role = if column.role.is_empty() {
            String::new()
        } else {
            format!("  [{}]", column.role)
        };
        out.push_str(&format!(
            "\n{} ({}){role}\n",
            one_line(&column.name),
            column.cards.len()
        ));
        let shown = if view.filtered || view.whole {
            column.cards.len()
        } else {
            column.cards.len().min(COLUMN_LIMIT)
        };
        for card in column.cards.iter().take(shown) {
            out.push_str(&format!("  {:width$}  {}\n", card.key, card_traits(card)));
            push_match(&mut out, card, view.search, width);
        }
        if shown < column.cards.len() {
            out.push_str(&format!(
                "  {} more; `board show --column '{}'` lists all\n",
                column.cards.len() - shown,
                one_line(&column.name)
            ));
        }
    }
    out
}

/// Characters of context before and after a quoted match.
const MATCH_CONTEXT: usize = 40;

/// Under a found card, the text that matched where the card's own line does not show it.
fn push_match(out: &mut String, card: &BoardCard, search: Option<&str>, indent: usize) {
    if let Some(quote) = search.and_then(|needle| hidden_match(card, needle)) {
        out.push_str(&format!("  {:indent$}    {quote}\n", ""));
    }
}

fn hidden_match(card: &BoardCard, needle: &str) -> Option<String> {
    let mut visible = [&card.key, &card.title].into_iter().chain(&card.labels);
    if visible.any(|text| text.to_lowercase().contains(needle)) {
        return None;
    }
    if let Some(key) = card
        .previous_keys
        .iter()
        .find(|key| key.to_lowercase().contains(needle))
    {
        return Some(format!("was {key}"));
    }
    if let Some(quote) = quoted(&card.description, needle) {
        return Some(format!("description: {quote}"));
    }
    card.comments.iter().find_map(|comment| {
        quoted(&comment.text, needle).map(|quote| format!("comment {}: {quote}", comment.id))
    })
}

/// The first match with some text around it, on one line.
fn quoted(text: &str, needle: &str) -> Option<String> {
    let before = text.to_lowercase().split_once(needle)?.0.len();
    // Lowercasing can lengthen a character, so count the ones whose lowercase precedes it.
    let mut lowered = 0;
    let at = text
        .chars()
        .take_while(|c| {
            lowered += c.to_lowercase().map(char::len_utf8).sum::<usize>();
            lowered <= before
        })
        .count();
    let from = at.saturating_sub(MATCH_CONTEXT);
    let length = at - from + needle.chars().count() + MATCH_CONTEXT;
    let part: String = text.chars().skip(from).take(length).collect();
    let words = part.split_whitespace().collect::<Vec<_>>().join(" ");
    let before = if from > 0 { "…" } else { "" };
    let after = if text.chars().count() > from + length {
        "…"
    } else {
        ""
    };
    Some(format!("{before}{words}{after}"))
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
    one_line(&line)
}

/// Archived cards as `board show --archived` lists them: key, the column each left, when.
pub(super) fn archived(
    board: &ProjectBoard,
    cards: &[(&BoardColumn, &BoardCard)],
    view: &BoardView<'_>,
    json_output: bool,
) {
    if json_output {
        print_json(&archived_json(board, cards, view.full));
    } else {
        out!("{}", archived_lines(board, cards, view.search));
    }
}

pub(super) fn archived_json(
    board: &ProjectBoard,
    cards: &[(&BoardColumn, &BoardCard)],
    full: bool,
) -> Value {
    let cards = cards.iter().map(|(column, card)| {
        let mut card = card_json(board, column, card);
        shorten(&mut card, full);
        card
    });
    Value::Array(cards.collect())
}

pub(super) fn archived_lines(
    board: &ProjectBoard,
    cards: &[(&BoardColumn, &BoardCard)],
    search: Option<&str>,
) -> String {
    let mut out = format!(
        "{}  {}  archived ({})\n",
        one_line(&board.name),
        board.prefix,
        cards.len()
    );
    let key = cards.iter().map(|(_, c)| c.key.len()).max().unwrap_or(0);
    let column = cards.iter().map(|(c, _)| c.name.len()).max().unwrap_or(0);
    for (from, card) in cards {
        out.push_str(&format!(
            "  {:key$}  {:column$}  {}  {}\n",
            card.key,
            one_line(&from.name),
            local_date(card.archived_ms),
            card_traits(card)
        ));
        push_match(&mut out, card, search, key);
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
        outln!(
            "{}  {}  {}",
            card.key,
            one_line(&column.name),
            card_traits(card)
        );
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
        outln!("{}  {}", one_line(&column.name), card_traits(card));
    }
}

/// How much of a card's discussion `board card` prints.
#[derive(Clone, Copy, Debug)]
pub(super) struct CardView {
    pub(super) activity: bool,
    /// How many of the newest comments print whole.
    pub(super) comments: usize,
}

/// `--comments`: a count, or `all`.
pub(super) fn whole_comments(value: &str) -> Result<usize, String> {
    match value {
        "all" => Ok(usize::MAX),
        count => count
            .parse()
            .map_err(|_error| "use a number or all".to_owned()),
    }
}

/// A located card, as `board_resolve::find_card` returns it.
type Located<'a> = (&'a ProjectBoard, &'a BoardColumn, &'a BoardCard);

/// JSON carries every comment whole.
pub(super) fn card(
    catalog: &BoardCatalog,
    located: Located<'_>,
    view: CardView,
    json_output: bool,
) {
    if json_output {
        let (board, column, card) = located;
        let mut value = card_json(board, column, card);
        if !view.activity
            && let Some(fields) = value.as_object_mut()
        {
            fields.remove("activity");
        }
        print_json(&value);
    } else {
        out!("{}", card_lines(catalog, located, view));
    }
}

/// Card links name their destination by key and title; JSON keeps the stored ID.
pub(super) fn card_lines(
    catalog: &BoardCatalog,
    (board, column, card): Located<'_>,
    view: CardView,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("{}  {}\n", card.key, one_line(&card.title)));
    let field = |out: &mut String, name: &str, value: &str| {
        if !value.is_empty() {
            out.push_str(&format!("{name:<10}{}\n", one_line(value)));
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
        format!("[{mark}] {}  {}", item.id, one_line(&item.text))
    });
    section(&mut out, "Links", &card.links, |link| {
        one_line(&format!("{}  {}", link.kind, link_target(catalog, link)))
    });
    section(&mut out, "Pictures", &card.attachments, |picture| {
        one_line(&format!(
            "{}  {}  {} bytes  {}",
            picture.id, picture.name, picture.size, picture.author
        ))
    });
    comments(&mut out, &card.comments, view.comments);
    if view.activity {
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

/// An older comment keeps this much of its first line.
const OLD_COMMENT_LIMIT: usize = 120;

/// The comments in order, all but the newest `whole` cut to a line.
fn comments(out: &mut String, comments: &[BoardComment], whole: usize) {
    let older = comments.len().saturating_sub(whole);
    let mut cut = 0;
    let texts: Vec<String> = comments
        .iter()
        .enumerate()
        .map(|(n, comment)| {
            let text = comment.text.trim_end();
            let first = text.lines().next().unwrap_or("");
            let start: String = first.chars().take(OLD_COMMENT_LIMIT).collect();
            if n < older && start.len() < text.len() {
                cut += 1;
                format!("{start}…")
            } else {
                text.to_owned()
            }
        })
        .collect();
    let title = match cut {
        0 => "Comments".to_owned(),
        _ => format!("Comments ({cut} cut to a line; `--comments all` prints them whole)"),
    };
    let entries: Vec<_> = comments.iter().zip(&texts).collect();
    section(out, &title, &entries, |(comment, text)| {
        entry(comment.id, &comment.author, comment.timestamp_ms, text)
    });
}

/// Comment and activity entries: ID, author and age, then the text indented below.
fn entry(id: i64, author: &str, timestamp_ms: i64, text: &str) -> String {
    let when = age(u64::try_from(timestamp_ms).unwrap_or_default());
    let mut line = one_line(&format!("{id}  {author}  {when}"));
    for text_line in text.trim_end().lines() {
        line.push_str(&format!("\n    {text_line}"));
    }
    line
}
