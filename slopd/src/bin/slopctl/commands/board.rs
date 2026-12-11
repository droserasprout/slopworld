//! Board commands. Cards are named by key (SW-42), an earlier key or ID; boards and
//! columns by name or ID. One catalog read resolves them to stable IDs, and the daemon
//! still validates membership under its transaction. `board_text` owns the text output.
//! Archived cards are read only by commands that can name or list them.
use super::super::{
    format::print_json,
    http::{Endpoint, request},
};
use super::board_text;
use crate::shared::protocol::routes;
use crate::shared::wire::{BoardCard, BoardCatalog, BoardColumn, ProjectBoard};
use serde_json::{Value, json};

/// Selects a board by name, key prefix or ID; may be left out when only one board is active.
#[derive(Debug, Default, PartialEq, Eq, clap::Args)]
pub(crate) struct BoardOpt {
    #[arg(long)]
    board: Option<String>,
}

#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum BoardArgs {
    /// List active and archived boards
    List,
    /// Show a board's columns and cards; omit the board when only one is active
    Show {
        /// Board name, key prefix or ID
        board: Option<String>,
        /// Only cards assigned to this name; "me" is the calling session
        #[arg(long)]
        assignee: Option<String>,
        /// Only cards with this label
        #[arg(long)]
        label: Option<String>,
        /// Only cards whose key, title, description, labels or comments contain this text
        #[arg(long)]
        search: Option<String>,
        /// List archived cards instead, most recently archived first
        #[arg(long)]
        archived: bool,
        /// Only cards archived on or after a date (YYYY-MM-DD) or within a span (7d, 2w)
        #[arg(long, requires = "archived")]
        since: Option<String>,
        /// At most this many archived cards
        #[arg(long, requires = "archived")]
        limit: Option<usize>,
    },
    /// Show one card: description, checklist, links, pictures and comments
    Card {
        card: String,
        /// Include the activity log
        #[arg(long)]
        activity: bool,
    },
    #[command(flatten)]
    Layout(LayoutArgs),
    #[command(flatten)]
    Cards(CardArgs),
    #[command(flatten)]
    Discussion(DiscussionArgs),
    #[command(flatten)]
    Metadata(CardMetadataArgs),
    #[command(flatten)]
    Pictures(AttachmentArgs),
    #[command(flatten)]
    Archive(ArchiveArgs),
    /// Save an attachment's picture to a file
    Attachment {
        id: String,
        output: std::path::PathBuf,
    },
    /// Permanently delete an archived board and its remaining cards
    DeleteArchive {
        board: String,
        #[arg(long, required = true)]
        confirm: bool,
    },
}

/// Moving and editing cards.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum CardArgs {
    /// Move a card to a column of its board; omit --before to append
    MoveCard {
        card: String,
        column: String,
        /// Card to insert before
        #[arg(long)]
        before: Option<String>,
    },
    /// Delete a card and its discussion
    RemoveCard { card: String },
    /// Rename a card
    Title {
        card: String,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Replace a card's description; give no text to clear it
    Describe {
        card: String,
        #[arg(num_args = 0.., trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Set the sole assignee; omit the name to assign yourself
    Assign { card: String, name: Option<String> },
    /// Clear the assignee
    Unassign { card: String },
    /// Attach a resource: task, worktree, card or another kind
    Link {
        card: String,
        kind: String,
        target: String,
    },
    /// Detach a resource
    Unlink {
        card: String,
        kind: String,
        target: String,
    },
}

/// Archiving: archived cards leave their column, keep their discussion and take no
/// edits until restored. `board show --archived` lists them.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum ArchiveArgs {
    /// Archive cards, or every card of a column with --column
    Archive {
        #[arg(required_unless_present = "column")]
        cards: Vec<String>,
        /// Archive every card of this column
        #[arg(long, conflicts_with = "cards")]
        column: Option<String>,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Put an archived card back at the end of its column, or of --column
    Restore {
        card: String,
        #[arg(long)]
        column: Option<String>,
    },
}

/// Comments and the activity log; entry IDs are in `board card`.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum DiscussionArgs {
    /// Post a comment
    Comment {
        card: String,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Replace a comment's text, keeping its author and place
    EditComment {
        card: String,
        entry: i64,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Delete a comment
    RemoveComment { card: String, entry: i64 },
    /// Delete an activity entry
    RemoveActivity { card: String, entry: i64 },
}

/// Priority, label and checklist edits on one card; item IDs are in `board card`.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum CardMetadataArgs {
    /// Set the priority: low, medium, high or urgent; omit it to clear
    Priority {
        card: String,
        #[arg(value_parser = ["low", "medium", "high", "urgent"])]
        level: Option<String>,
    },
    /// Add labels
    Label {
        card: String,
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Remove labels
    Unlabel {
        card: String,
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Append a checklist item
    CheckAdd {
        card: String,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Mark a checklist item done
    Check { card: String, item: i64 },
    /// Mark a checklist item not done
    Uncheck { card: String, item: i64 },
    /// Replace a checklist item's text
    CheckEdit {
        card: String,
        item: i64,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Delete a checklist item
    CheckRemove { card: String, item: i64 },
}

/// Pictures attached to cards.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum AttachmentArgs {
    /// Attach a PNG, JPEG, GIF or WebP picture to a card
    Attach {
        card: String,
        file: std::path::PathBuf,
    },
    /// Remove a picture from a card; IDs are in `board card`
    Detach { card: String, attachment: String },
}

/// New cards, columns and the board's key prefix.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum LayoutArgs {
    /// Add a card at the end of a column, or before another card
    AddCard {
        column: String,
        /// Options may follow the title, which therefore cannot start with a dash
        #[arg(required = true, num_args = 1..)]
        title: Vec<String>,
        /// Card to insert before
        #[arg(long)]
        before: Option<String>,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Append a column, or insert it before another column
    AddColumn {
        name: String,
        #[arg(long)]
        before: Option<String>,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Rename a column
    RenameColumn {
        column: String,
        name: String,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Reorder a column; omit --before to append
    MoveColumn {
        column: String,
        #[arg(long)]
        before: Option<String>,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Remove an empty column
    RemoveColumn {
        column: String,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Change the key prefix of every card on the board, keeping their numbers
    SetPrefix {
        prefix: String,
        #[command(flatten)]
        board: BoardOpt,
    },
}

/// What a successful edit prints: the card it touched, or the whole board.
enum Shows {
    Card(String),
    NewCard { board: String, column: String },
    Removed(String),
    Archived(Vec<String>),
    Board(String),
    Nothing,
}

pub(super) fn run(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    args: BoardArgs,
) -> Result<(), String> {
    use BoardArgs::*;
    if let Attachment { id, output } = args {
        return save_attachment(endpoint, session, &id, &output, json_output);
    }
    // Listing and layout never meet archived cards; anything naming a card may.
    let archived = !matches!(
        args,
        List | Layout(_)
            | Show {
                archived: false,
                ..
            }
    );
    let catalog = fetch(endpoint, session, archived)?;
    let (body, shows) = match args {
        List => {
            board_text::list(&catalog, json_output);
            return Ok(());
        }
        Show {
            board,
            assignee,
            label,
            search,
            archived,
            since,
            limit,
        } => {
            let mut board = find_board(&catalog, board.as_deref(), true)?.clone();
            let filter = CardFilter {
                assignee: assignee.map(|name| if name == "me" { session.into() } else { name }),
                label,
                search: search.map(|text| text.to_lowercase()),
                since_ms: since.as_deref().map(since_ms).transpose()?,
            };
            if archived {
                let cards = archived_cards(&board, &filter, limit);
                board_text::archived(&board, &cards, json_output);
            } else {
                filter.apply(&mut board);
                board_text::board(&board, filter.is_set(), json_output);
            }
            return Ok(());
        }
        Card { card, activity } => {
            let (board, column, card) = find_card(&catalog, &card)?;
            board_text::card(board, column, card, activity, json_output);
            return Ok(());
        }
        Cards(args) => card_edit(&catalog, session, args)?,
        Discussion(args) => discussion_edit(&catalog, args)?,
        Metadata(args) => return metadata_edit(endpoint, session, json_output, &catalog, args),
        Pictures(args) => attachment_edit(&catalog, args)?,
        Archive(ArchiveArgs::Archive {
            cards,
            column,
            board,
        }) => {
            let target = ArchiveTarget {
                cards: &cards,
                column: column.as_deref(),
                board: board.board.as_deref(),
            };
            return archive(endpoint, session, json_output, &catalog, &target);
        }
        Archive(ArchiveArgs::Restore { card, column }) => {
            let (board, card) = card_for(&catalog, &card, true)?;
            if card.archived_ms == 0 {
                return Err(format!("{} is not archived", card.key));
            }
            let column = column
                .map(|name| find_column(board, &name).map(|column| column.id.clone()))
                .transpose()?;
            (
                json!({"action":"restore-card","board":board.id,"card":card.id,
                    "column":column.unwrap_or_default()}),
                Shows::Card(card.id.clone()),
            )
        }
        Layout(args) => layout_edit(&catalog, args)?,
        Attachment { .. } => return Err("attachment saves without a catalog read".into()),
        DeleteArchive { board, confirm } => {
            let board = find_board(&catalog, Some(&board), true)?;
            (
                json!({"action":"delete-archive","board":board.id,"confirm":confirm}),
                Shows::Nothing,
            )
        }
    };
    let after = post(endpoint, session, body)?;
    report(&catalog, &after, shows, json_output)
}

fn card_edit(
    catalog: &BoardCatalog,
    session: &str,
    args: CardArgs,
) -> Result<(Value, Shows), String> {
    use CardArgs::*;
    let (MoveCard { card, .. }
    | RemoveCard { card }
    | Title { card, .. }
    | Describe { card, .. }
    | Assign { card, .. }
    | Unassign { card }
    | Link { card, .. }
    | Unlink { card, .. }) = &args;
    let (board, card) = card_for(catalog, card, matches!(args, RemoveCard { .. }))?;
    let edit = |action: &str, text: String| json!({"action":action,"board":board.id,"card":card.id,"text":text});
    let shows = Shows::Card(card.id.clone());
    Ok(match args {
        MoveCard { column, before, .. } => {
            let column = find_column(board, &column)?;
            let before = before
                .map(|other| card_on(board, &other).map(|other| other.id.clone()))
                .transpose()?;
            (
                json!({"action":"move-card","board":board.id,"column":column.id,"card":card.id,
                    "before":before.unwrap_or_default()}),
                shows,
            )
        }
        RemoveCard { .. } => (
            json!({"action":"remove-card","board":board.id,"card":card.id}),
            Shows::Removed(card.key.clone()),
        ),
        Title { text, .. } => (edit("title", text.join(" ")), shows),
        Describe { text, .. } => (edit("describe", text.join(" ")), shows),
        Assign { name, .. } => (
            edit("assign", name.unwrap_or_else(|| session.into())),
            shows,
        ),
        Unassign { .. } => (edit("assign", String::new()), shows),
        Link { kind, target, .. } => (
            json!({"action":"link","board":board.id,"card":card.id,"kind":kind,"text":target}),
            shows,
        ),
        Unlink { kind, target, .. } => (
            json!({"action":"unlink","board":board.id,"card":card.id,"kind":kind,"text":target}),
            shows,
        ),
    })
}

fn discussion_edit(catalog: &BoardCatalog, args: DiscussionArgs) -> Result<(Value, Shows), String> {
    use DiscussionArgs::*;
    let (Comment { card, .. }
    | EditComment { card, .. }
    | RemoveComment { card, .. }
    | RemoveActivity { card, .. }) = &args;
    let (board, card) = writable_card(catalog, card)?;
    let body = match args {
        Comment { text, .. } => {
            json!({"action":"comment","board":board.id,"card":card.id,"text":text.join(" ")})
        }
        EditComment { entry, text, .. } => json!({"action":"edit-comment","board":board.id,
            "card":card.id,"entry_id":entry,"text":text.join(" ")}),
        RemoveComment { entry, .. } => json!({"action":"remove-comment","board":board.id,
            "card":card.id,"text":entry.to_string()}),
        RemoveActivity { entry, .. } => json!({"action":"remove-activity","board":board.id,
            "card":card.id,"text":entry.to_string()}),
    };
    Ok((body, Shows::Card(card.id.clone())))
}

/// Each label is its own edit, so several names post in turn and print the card once.
fn metadata_edit(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    catalog: &BoardCatalog,
    args: CardMetadataArgs,
) -> Result<(), String> {
    use CardMetadataArgs::*;
    let (Priority { card, .. }
    | Label { card, .. }
    | Unlabel { card, .. }
    | CheckAdd { card, .. }
    | Check { card, .. }
    | Uncheck { card, .. }
    | CheckEdit { card, .. }
    | CheckRemove { card, .. }) = &args;
    let (board, card) = writable_card(catalog, card)?;
    let edit = |action: &str, text: &str, entry: i64| json!({"action":action,"board":board.id,"card":card.id,"text":text,"entry_id":entry});
    let bodies = match args {
        Priority { level, .. } => vec![edit("priority", &level.unwrap_or_default(), 0)],
        Label { names, .. } => names.iter().map(|n| edit("label", n, 0)).collect(),
        Unlabel { names, .. } => names.iter().map(|n| edit("unlabel", n, 0)).collect(),
        CheckAdd { text, .. } => vec![edit("add-check", &text.join(" "), 0)],
        Check { item, .. } => vec![edit("check", "", item)],
        Uncheck { item, .. } => vec![edit("uncheck", "", item)],
        CheckEdit { item, text, .. } => vec![edit("edit-check", &text.join(" "), item)],
        CheckRemove { item, .. } => vec![edit("remove-check", "", item)],
    };
    let mut after = BoardCatalog::default();
    for body in bodies {
        after = post(endpoint, session, body)?;
    }
    report(catalog, &after, Shows::Card(card.id.clone()), json_output)
}

fn attachment_edit(catalog: &BoardCatalog, args: AttachmentArgs) -> Result<(Value, Shows), String> {
    match args {
        AttachmentArgs::Attach { card, file } => {
            let mime =
                picture_type(&file).ok_or("attach a .png, .jpg, .jpeg, .gif or .webp file")?;
            let (board, card) = writable_card(catalog, &card)?;
            let data = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let name = file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            Ok((
                json!({"action":"attach","board":board.id,"card":card.id,"kind":mime,"text":name,"data":data}),
                Shows::Card(card.id.clone()),
            ))
        }
        AttachmentArgs::Detach { card, attachment } => {
            let (board, card) = writable_card(catalog, &card)?;
            Ok((
                json!({"action":"detach","board":board.id,"card":card.id,"text":attachment}),
                Shows::Card(card.id.clone()),
            ))
        }
    }
}

fn layout_edit(catalog: &BoardCatalog, args: LayoutArgs) -> Result<(Value, Shows), String> {
    use LayoutArgs::*;
    let (AddCard { board, .. }
    | AddColumn { board, .. }
    | RenameColumn { board, .. }
    | MoveColumn { board, .. }
    | RemoveColumn { board, .. }
    | SetPrefix { board, .. }) = &args;
    let board = find_board(catalog, board.board.as_deref(), false)?;
    let column_id = |name: &str| find_column(board, name).map(|column| column.id.clone());
    let before = |name: Option<String>| name.as_deref().map(column_id).transpose();
    let shows = Shows::Board(board.id.clone());
    Ok(match args {
        AddCard {
            column,
            title,
            before: b,
            ..
        } => {
            let column = find_column(board, &column)?;
            let before = b
                .map(|card| card_on(board, &card).map(|card| card.id.clone()))
                .transpose()?;
            (
                json!({"action":"add-card","board":board.id,"column":column.id,
                    "text":title.join(" "),"before":before.unwrap_or_default()}),
                Shows::NewCard {
                    board: board.id.clone(),
                    column: column.id.clone(),
                },
            )
        }
        AddColumn {
            name, before: b, ..
        } => (
            json!({"action":"add-column","board":board.id,"text":name,
                "before":before(b)?.unwrap_or_default()}),
            shows,
        ),
        RenameColumn { column, name, .. } => (
            json!({"action":"rename-column","board":board.id,"column":column_id(&column)?,
                "text":name}),
            shows,
        ),
        MoveColumn {
            column, before: b, ..
        } => (
            json!({"action":"move-column","board":board.id,"column":column_id(&column)?,
                "before":before(b)?.unwrap_or_default()}),
            shows,
        ),
        RemoveColumn { column, .. } => (
            json!({"action":"remove-column","board":board.id,"column":column_id(&column)?}),
            shows,
        ),
        SetPrefix { prefix, .. } => (
            json!({"action":"set-prefix","board":board.id,"text":prefix}),
            shows,
        ),
    })
}

/// What `board archive` names: cards, or a column of the board.
struct ArchiveTarget<'a> {
    cards: &'a [String],
    column: Option<&'a str>,
    board: Option<&'a str>,
}

/// Each card is its own edit; a column is one edit that archives all its cards.
fn archive(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    catalog: &BoardCatalog,
    target: &ArchiveTarget<'_>,
) -> Result<(), String> {
    let mut archived = Vec::new();
    if let Some(column) = target.column {
        let board = find_board(catalog, target.board, false)?;
        let column = find_column(board, column)?;
        post(
            endpoint,
            session,
            json!({"action":"archive-column","board":board.id,"column":column.id}),
        )?;
        archived.extend(column.cards.iter().map(|card| card.key.clone()));
    } else {
        // Resolve every card first, so a typo archives none of them.
        let resolved = target
            .cards
            .iter()
            .map(|card| writable_card(catalog, card))
            .collect::<Result<Vec<_>, _>>()?;
        for (board, card) in resolved {
            post(
                endpoint,
                session,
                json!({"action":"archive-card","board":board.id,"card":card.id}),
            )?;
            archived.push(card.key.clone());
        }
    }
    report(
        catalog,
        &BoardCatalog::default(),
        Shows::Archived(archived),
        json_output,
    )
}

fn report(
    before: &BoardCatalog,
    after: &BoardCatalog,
    shows: Shows,
    json_output: bool,
) -> Result<(), String> {
    let located = |id: &str| -> Result<_, String> {
        locate(after, |card| card.id == id)
            .into_iter()
            .next()
            .ok_or_else(|| "the edited card is no longer visible".to_owned())
    };
    match shows {
        Shows::Card(id) => {
            let (board, column, card) = located(&id)?;
            board_text::card_summary(board, column, card, json_output);
        }
        Shows::NewCard { board, column } => {
            let known: std::collections::HashSet<&str> = locate(before, |_| true)
                .into_iter()
                .map(|(_, _, card)| card.id.as_str())
                .collect();
            let (board, column, card) = locate(after, |card| !known.contains(card.id.as_str()))
                .into_iter()
                .find(|(b, c, _)| b.id == board && c.id == column)
                .ok_or("the new card is not visible")?;
            board_text::card_summary(board, column, card, json_output);
        }
        Shows::Removed(key) => {
            if json_output {
                print_json(&json!({"removed":key}));
            } else {
                outln!("Removed {key}");
            }
        }
        Shows::Archived(keys) => {
            if json_output {
                print_json(&json!({"archived":keys}));
            } else if keys.is_empty() {
                outln!("Nothing to archive");
            } else {
                outln!("Archived {}", keys.join(", "));
            }
        }
        Shows::Board(id) => {
            let board = after
                .boards
                .iter()
                .find(|b| b.id == id)
                .ok_or("the edited board is no longer visible")?;
            board_text::board(board, false, json_output);
        }
        Shows::Nothing => {
            if json_output {
                print_json(&json!({"ok":true}));
            }
        }
    }
    Ok(())
}

pub(super) fn fetch(
    endpoint: &Endpoint,
    session: &str,
    archived: bool,
) -> Result<BoardCatalog, String> {
    let path = if archived {
        format!("{}?archived=true", routes::BOARDS)
    } else {
        routes::BOARDS.to_owned()
    };
    let value = request(endpoint, session, "GET", &path, None)?;
    serde_json::from_value(value).map_err(|e| e.to_string())
}

fn post(endpoint: &Endpoint, session: &str, body: Value) -> Result<BoardCatalog, String> {
    let value = request(endpoint, session, "POST", routes::BOARDS, Some(body))?;
    serde_json::from_value(value).map_err(|e| e.to_string())
}

fn save_attachment(
    endpoint: &Endpoint,
    session: &str,
    id: &str,
    output: &std::path::Path,
    json_output: bool,
) -> Result<(), String> {
    let path = routes::BOARD_ATTACHMENT.replace(":id", &super::common::encode_component(id));
    let reply = request(endpoint, session, "GET", &path, None)?;
    let picture: crate::shared::wire::BoardAttachmentData =
        serde_json::from_value(reply).map_err(|e| e.to_string())?;
    std::fs::write(output, &picture.data).map_err(|e| format!("{}: {e}", output.display()))?;
    if json_output {
        print_json(&json!({"path":output,"mime":picture.mime,"bytes":picture.data.len()}));
    } else {
        outln!(
            "Saved {} ({}, {} bytes)",
            output.display(),
            picture.mime,
            picture.data.len()
        );
    }
    Ok(())
}

/// The daemon accepts these image types only; pick one from the extension.
fn picture_type(file: &std::path::Path) -> Option<&'static str> {
    let extension = file.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    })
}

fn names<'a>(items: impl Iterator<Item = &'a str>) -> String {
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

fn names_card(card: &BoardCard, reference: &str) -> bool {
    card.id == reference
        || card.key.eq_ignore_ascii_case(reference)
        || card
            .previous_keys
            .iter()
            .any(|key| key.eq_ignore_ascii_case(reference))
}

/// Cards on the boards and, when the catalog holds them, archived cards.
fn locate(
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

fn card_on<'a>(board: &'a ProjectBoard, reference: &str) -> Result<&'a BoardCard, String> {
    board
        .columns
        .iter()
        .flat_map(|column| &column.cards)
        .find(|card| names_card(card, reference))
        .ok_or_else(|| format!("card {reference} is not on {}", board.name))
}

fn writable_card<'a>(
    catalog: &'a BoardCatalog,
    reference: &str,
) -> Result<(&'a ProjectBoard, &'a BoardCard), String> {
    card_for(catalog, reference, false)
}

/// A card on an active board; an archived card only when the edit acts on archived cards.
fn card_for<'a>(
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

/// The `board show` filters. `search` is lowercase.
#[derive(Default)]
struct CardFilter {
    assignee: Option<String>,
    label: Option<String>,
    search: Option<String>,
    since_ms: Option<i64>,
}

impl CardFilter {
    fn is_set(&self) -> bool {
        self.assignee.is_some() || self.label.is_some() || self.search.is_some()
    }

    fn matches(&self, card: &BoardCard) -> bool {
        let contains = |text: &str, needle: &str| text.to_lowercase().contains(needle);
        self.assignee
            .as_ref()
            .is_none_or(|name| &card.assignee == name)
            && self.label.as_ref().is_none_or(|name| {
                card.labels
                    .iter()
                    .any(|label| label.eq_ignore_ascii_case(name))
            })
            && self.search.as_ref().is_none_or(|needle| {
                [&card.key, &card.title, &card.description]
                    .into_iter()
                    .chain(&card.previous_keys)
                    .chain(&card.labels)
                    .chain(card.comments.iter().map(|comment| &comment.text))
                    .any(|text| contains(text, needle))
            })
            && self.since_ms.is_none_or(|since| card.archived_ms >= since)
    }

    fn apply(&self, board: &mut ProjectBoard) {
        for column in &mut board.columns {
            column.cards.retain(|card| self.matches(card));
        }
    }
}

/// A board's archived cards that pass the filter, most recently archived first.
fn archived_cards<'a>(
    board: &'a ProjectBoard,
    filter: &CardFilter,
    limit: Option<usize>,
) -> Vec<(&'a BoardColumn, &'a BoardCard)> {
    let mut cards: Vec<_> = board
        .columns
        .iter()
        .flat_map(|column| column.archived_cards.iter().map(move |card| (column, card)))
        .filter(|(_, card)| filter.matches(card))
        .collect();
    cards.sort_by_key(|(_, card)| std::cmp::Reverse(card.archived_ms));
    cards.truncate(limit.unwrap_or(usize::MAX));
    cards
}

/// `--since`: a local date (2026-11-30), or a span back from now in days or weeks (7d, 2w).
fn since_ms(text: &str) -> Result<i64, String> {
    let invalid = |reason: String| {
        format!("--since {text}: {reason}; use a date (2026-11-30) or a span (7d, 2w)")
    };
    let span = |unit: char, days: i64| {
        text.strip_suffix(unit)
            .and_then(|count| count.parse::<u32>().ok())
            .map(|count| i64::from(count) * days * 86_400_000)
    };
    if let Some(back) = span('d', 1).or_else(|| span('w', 7)) {
        return Ok(jiff::Timestamp::now().as_millisecond() - back);
    }
    let date: jiff::civil::Date = text
        .parse()
        .map_err(|e: jiff::Error| invalid(e.to_string()))?;
    let start = date
        .to_zoned(jiff::tz::TimeZone::system())
        .map_err(|e| invalid(e.to_string()))?;
    Ok(start.timestamp().as_millisecond())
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
    let catalog = fetch(endpoint, session, false)?;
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

#[cfg(test)]
#[path = "board_tests.rs"]
mod tests;
