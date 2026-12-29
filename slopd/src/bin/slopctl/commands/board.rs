//! Board commands. Cards are named by key (SW-42), an earlier key or ID; boards and
//! columns by name or ID. One catalog read resolves them to stable IDs, and the daemon
//! still validates membership under its transaction. `board_text` owns the text output.
//! The read holds only what the command needs (`Fetch`): the cards it names, or every
//! card as a summary. Archived cards are read only by commands that can name or list them.
use super::super::{
    format::print_json,
    http::{Endpoint, request},
};
use super::board_resolve::{
    card_for, card_on, find_board, find_card, find_column, find_role_column, locate, writable_card,
};
use super::board_text;
use crate::shared::protocol::routes;
use crate::shared::wire::{BoardCard, BoardCatalog, BoardColumn, ProjectBoard};
use serde_json::{Value, json};

/// Selects a board by name, key prefix or ID; without one, the board
/// of the caller's project, else the only active one.
#[derive(Debug, Default, PartialEq, Eq, clap::Args)]
pub(crate) struct BoardOpt {
    #[arg(long)]
    /// Board name, key prefix or ID (default: your project's board)
    board: Option<String>,
}

#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum BoardArgs {
    /// List active and archived boards
    List,
    /// Show a board's columns and cards; your project's board by default
    Show(ShowArgs),
    /// Show one card: description, checklist, links, pictures and comments
    Card {
        /// Card key, earlier key or ID
        card: String,
        /// Include the activity log
        #[arg(long)]
        activity: bool,
        /// How many of the newest comments to print whole, or "all"; older ones are cut to
        /// a line
        #[arg(long, value_name = "N|all", default_value = "3", value_parser = board_text::whole_comments)]
        comments: usize,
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
        /// Attachment ID, from `board card`
        id: String,
        /// File to write
        output: std::path::PathBuf,
    },
    /// Permanently delete an archived board and its remaining cards
    DeleteArchive {
        /// Board name, key prefix or ID
        board: String,
        #[arg(long, required = true)]
        /// Required: the deletion cannot be undone
        confirm: bool,
    },
}

/// What `board show` prints.
#[derive(Debug, PartialEq, Eq, clap::Args)]
pub(crate) struct ShowArgs {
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
    /// Only this column, with all its cards
    #[arg(long)]
    column: Option<String>,
    /// Every card of every column; without it, long columns end with a count
    #[arg(long)]
    all: bool,
    /// With --json, include descriptions and checklists
    #[arg(long)]
    full: bool,
    /// List archived cards instead, most recently archived first
    #[arg(long)]
    archived: bool,
    /// Only cards archived on or after a date (YYYY-MM-DD) or within a span (7d, 2w)
    #[arg(long, requires = "archived")]
    since: Option<String>,
    /// At most this many archived cards
    #[arg(long, requires = "archived")]
    limit: Option<usize>,
}

/// Moving and editing cards.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum CardArgs {
    /// Move a card to a column of its board, named or by role; omit --before to append
    MoveCard {
        /// Card key, earlier key or ID
        card: String,
        #[arg(required_unless_present = "role", conflicts_with = "role")]
        /// Column name or ID
        column: Option<String>,
        /// The column that holds this role instead of a named one
        #[arg(long, value_parser = ROLES)]
        role: Option<String>,
        /// Card to insert before
        #[arg(long)]
        before: Option<String>,
    },
    /// Delete a card and its discussion
    RemoveCard {
        /// Card key, earlier key or ID
        card: String,
    },
    /// Rename a card
    Title {
        /// Card key, earlier key or ID
        card: String,
        /// Refuse unless the card is titled exactly this, so a wrong key changes nothing
        #[arg(long, value_name = "TITLE")]
        if_title: Option<String>,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        /// Text; takes the rest of the line
        text: Vec<String>,
    },
    /// Replace a card's description; give no text to clear it
    Describe {
        /// Card key, earlier key or ID
        card: String,
        /// Refuse unless the card is titled exactly this, so a wrong key changes nothing
        #[arg(long, value_name = "TITLE")]
        if_title: Option<String>,
        #[arg(num_args = 0.., trailing_var_arg = true)]
        /// Text; takes the rest of the line
        text: Vec<String>,
    },
    /// Set the sole assignee; omit the name to assign yourself
    Assign {
        /// Card key, earlier key or ID
        card: String,
        /// Session or person; the calling session when omitted
        name: Option<String>,
    },
    /// Clear the assignee
    Unassign {
        /// Card key, earlier key or ID
        card: String,
    },
    /// Attach a resource: task, worktree, card or another kind
    Link {
        /// Card key, earlier key or ID
        card: String,
        /// task, worktree, card, or a kind of your own
        kind: String,
        /// ID, or for a card its key and for a worktree its name or path
        target: String,
    },
    /// Detach a resource
    Unlink {
        /// Card key, earlier key or ID
        card: String,
        /// task, worktree, card, or a kind of your own
        kind: String,
        /// ID, or for a card its key and for a worktree its name or path
        target: String,
    },
}

/// Archiving: archived cards leave their column, keep their discussion and take no
/// edits until restored. `board show --archived` lists them.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum ArchiveArgs {
    /// Archive cards, or every card of a column with --column
    Archive {
        #[arg(required_unless_present_any = ["column", "older_than"])]
        /// Card keys or IDs
        cards: Vec<String>,
        /// Archive every card of this column
        #[arg(long, conflicts_with = "cards")]
        column: Option<String>,
        /// Archive the cards last updated before a date (YYYY-MM-DD) or a span ago (7d, 2w),
        /// on the whole board or in --column. Cards with no known update time stay.
        #[arg(long, conflicts_with = "cards")]
        older_than: Option<String>,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Put an archived card back at the end of its column, or of --column
    Restore {
        /// Card key, earlier key or ID
        card: String,
        #[arg(long)]
        /// Column name or ID
        column: Option<String>,
    },
}

/// Comments and the activity log; entry IDs are in `board card`.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum DiscussionArgs {
    /// Post a comment
    Comment {
        /// Card key, earlier key or ID
        card: String,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        /// Text; takes the rest of the line
        text: Vec<String>,
    },
    /// Replace a comment's text, keeping its author and place
    EditComment {
        /// Card key, earlier key or ID
        card: String,
        /// Entry ID, from `board card`
        entry: i64,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        /// Text; takes the rest of the line
        text: Vec<String>,
    },
    /// Delete a comment
    RemoveComment {
        /// Card key, earlier key or ID
        card: String,
        /// Entry ID, from `board card`
        entry: i64,
    },
    /// Delete an activity entry
    RemoveActivity {
        /// Card key, earlier key or ID
        card: String,
        /// Entry ID, from `board card`
        entry: i64,
    },
}

/// Priority, label and checklist edits on one card; item IDs are in `board card`.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum CardMetadataArgs {
    /// Set the priority: low, medium, high or urgent; omit it to clear
    Priority {
        /// Card key, earlier key or ID
        card: String,
        #[arg(value_parser = ["low", "medium", "high", "urgent"])]
        /// Priority
        level: Option<String>,
    },
    /// Add labels
    Label {
        /// Card key, earlier key or ID
        card: String,
        #[arg(required = true)]
        /// Label names
        names: Vec<String>,
    },
    /// Remove labels
    Unlabel {
        /// Card key, earlier key or ID
        card: String,
        #[arg(required = true)]
        /// Label names
        names: Vec<String>,
    },
    /// Append a checklist item
    CheckAdd {
        /// Card key, earlier key or ID
        card: String,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        /// Text; takes the rest of the line
        text: Vec<String>,
    },
    /// Mark a checklist item done
    Check {
        /// Card key, earlier key or ID
        card: String,
        /// Checklist item ID, from `board card`
        item: i64,
    },
    /// Mark a checklist item not done
    Uncheck {
        /// Card key, earlier key or ID
        card: String,
        /// Checklist item ID, from `board card`
        item: i64,
    },
    /// Replace a checklist item's text
    CheckEdit {
        /// Card key, earlier key or ID
        card: String,
        /// Checklist item ID, from `board card`
        item: i64,
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        /// Text; takes the rest of the line
        text: Vec<String>,
    },
    /// Delete a checklist item
    CheckRemove {
        /// Card key, earlier key or ID
        card: String,
        /// Checklist item ID, from `board card`
        item: i64,
    },
}

/// Pictures attached to cards.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum AttachmentArgs {
    /// Attach a PNG, JPEG, GIF or WebP picture to a card
    Attach {
        /// Card key, earlier key or ID
        card: String,
        /// Picture file
        file: std::path::PathBuf,
    },
    /// Remove a picture from a card; IDs are in `board card`
    Detach {
        /// Card key, earlier key or ID
        card: String,
        /// Attachment ID, from `board card`
        attachment: String,
    },
}

/// New cards, columns and the board's key prefix.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum LayoutArgs {
    /// Add a card at the end of a column, or before another card
    AddCard {
        /// Column name or ID
        column: String,
        /// Options may follow the title, which therefore cannot start with a dash
        #[arg(required = true, num_args = 1..)]
        title: Vec<String>,
        /// Card to insert before
        #[arg(long)]
        before: Option<String>,
        #[command(flatten)]
        board: BoardOpt,
        #[command(flatten)]
        details: NewCardDetails,
    },
    /// Append a column, or insert it before another column
    AddColumn {
        /// Column name
        name: String,
        #[arg(long)]
        /// Column to insert before
        before: Option<String>,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Rename a column
    RenameColumn {
        /// Column name or ID
        column: String,
        /// Column name
        name: String,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Reorder a column; omit --before to append
    MoveColumn {
        /// Column name or ID
        column: String,
        #[arg(long)]
        /// Column to insert before
        before: Option<String>,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Remove an empty column
    RemoveColumn {
        /// Column name or ID
        column: String,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Give a column a role (what land and prime act on), or clear it with none
    ColumnRole {
        /// Column name or ID
        column: String,
        #[arg(value_parser = ROLE_CHOICES)]
        /// Role
        role: String,
        #[command(flatten)]
        board: BoardOpt,
    },
    /// Change the key prefix of every card on the board, keeping their numbers
    SetPrefix {
        /// New key prefix, such as SW
        prefix: String,
        #[command(flatten)]
        board: BoardOpt,
    },
}

/// Column roles; the daemon checks the same set.
pub(super) const ROLES: [&str; 6] = [
    "backlog",
    "ready",
    "in_progress",
    "review",
    "blocked",
    "done",
];
const ROLE_CHOICES: [&str; 7] = [
    "backlog",
    "ready",
    "in_progress",
    "review",
    "blocked",
    "done",
    "none",
];

/// What `add-card` sets on the new card in the same edit, so no follow-up call has to
/// name the card by key.
#[derive(Debug, Default, PartialEq, Eq, clap::Args)]
pub(crate) struct NewCardDetails {
    /// The description
    #[arg(long, conflicts_with = "description_file")]
    description: Option<String>,
    /// Read the description from a file, or from stdin with -
    #[arg(long, value_name = "PATH")]
    description_file: Option<std::path::PathBuf>,
    /// A label; repeat for more
    #[arg(long = "label", value_name = "NAME")]
    labels: Vec<String>,
    /// The priority
    #[arg(long, value_parser = ["low", "medium", "high", "urgent"])]
    priority: Option<String>,
    /// The assignee; "me" is the calling session
    #[arg(long, value_name = "NAME")]
    assign: Option<String>,
    /// A resource to attach, as KIND:TARGET (card:SW-42, task:ID); repeat for more
    #[arg(long = "link", value_name = "KIND:TARGET")]
    links: Vec<String>,
}

impl NewCardDetails {
    /// The edit's detail fields, with the description read and links split.
    fn fields(self, session: &str) -> Result<Value, String> {
        let description = match (self.description, self.description_file) {
            (Some(text), _) => text,
            (None, Some(path)) if path.as_os_str() == "-" => {
                std::io::read_to_string(std::io::stdin()).map_err(|e| format!("stdin: {e}"))?
            }
            (None, Some(path)) => {
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?
            }
            (None, None) => String::new(),
        };
        let links = self
            .links
            .iter()
            .map(|link| match link.split_once(':') {
                Some((kind, target)) if !kind.is_empty() && !target.is_empty() => {
                    Ok(json!({"kind":kind,"target":target}))
                }
                _ => Err(format!("--link {link}: use KIND:TARGET, e.g. card:SW-42")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let assignee = match self.assign.as_deref() {
            Some("me") => session.to_owned(),
            other => other.unwrap_or_default().to_owned(),
        };
        Ok(json!({"description":description,"labels":self.labels,
            "priority":self.priority.unwrap_or_default(),"assignee":assignee,"links":links}))
    }

    fn is_set(&self) -> bool {
        *self != Self::default()
    }
}

/// What a successful edit prints: the card it touched, or the whole board.
enum Shows {
    Card(String),
    /// The card the daemon reports as created. `details` says the edit carried details,
    /// which a daemon that does not report the card may have dropped.
    NewCard {
        board: String,
        column: String,
        details: bool,
    },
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
    let catalog = fetch(endpoint, session, &Fetch::for_command(&args))?;
    let (body, shows) = match args {
        List => {
            board_text::list(&catalog, json_output);
            return Ok(());
        }
        Show(args) => return show(&catalog, session, json_output, args),
        Card {
            card,
            activity,
            comments,
        } => {
            let found = find_card(&catalog, &card)?;
            let view = board_text::CardView { activity, comments };
            board_text::card(&catalog, found, view, json_output);
            return Ok(());
        }
        Cards(args) => card_edit(&catalog, session, args)?,
        Discussion(args) => discussion_edit(&catalog, args)?,
        Metadata(args) => return metadata_edit(endpoint, session, json_output, &catalog, args),
        Pictures(args) => attachment_edit(&catalog, args)?,
        Archive(ArchiveArgs::Archive {
            cards,
            column,
            older_than,
            board,
        }) => {
            let target = ArchiveTarget {
                cards: &cards,
                column: column.as_deref(),
                older_than: older_than
                    .as_deref()
                    .map(|text| cutoff_ms("--older-than", text))
                    .transpose()?,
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
        Layout(args) => layout_edit(&catalog, session, args)?,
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

fn show(
    catalog: &BoardCatalog,
    session: &str,
    json_output: bool,
    args: ShowArgs,
) -> Result<(), String> {
    let ShowArgs {
        board,
        assignee,
        label,
        search,
        column,
        all,
        full,
        archived,
        since,
        limit,
    } = args;
    let mut board = find_board(catalog, board.as_deref(), true)?.clone();
    if let Some(name) = &column {
        let id = find_column(&board, name)?.id.clone();
        board.columns.retain(|column| column.id == id);
    }
    let filter = CardFilter {
        assignee: assignee.map(|name| if name == "me" { session.into() } else { name }),
        label,
        search: search.map(|text| text.to_lowercase()),
        since_ms: since
            .as_deref()
            .map(|text| cutoff_ms("--since", text))
            .transpose()?,
    };
    let view = board_text::BoardView {
        filtered: filter.is_set(),
        whole: all || column.is_some(),
        full,
        search: filter.search.as_deref(),
    };
    if archived {
        let cards = archived_cards(&board, &filter, limit);
        board_text::archived(&board, &cards, &view, json_output);
    } else {
        filter.apply(&mut board);
        board_text::board(&board, &view, json_output);
    }
    Ok(())
}

fn guarded(mut edit: Value, if_title: Option<String>) -> Value {
    if let (Some(title), Some(fields)) = (if_title, edit.as_object_mut()) {
        fields.insert("if_title".into(), json!(title));
    }
    edit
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
        MoveCard {
            column,
            role,
            before,
            ..
        } => {
            let column = match (column, role) {
                (_, Some(role)) => find_role_column(board, &role)?,
                (Some(column), None) => find_column(board, &column)?,
                (None, None) => return Err("name a column or pass --role".into()),
            };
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
        // The daemon checks the expected title in the edit's transaction.
        Title { text, if_title, .. } => (guarded(edit("title", text.join(" ")), if_title), shows),
        Describe { text, if_title, .. } => {
            (guarded(edit("describe", text.join(" ")), if_title), shows)
        }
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

fn layout_edit(
    catalog: &BoardCatalog,
    session: &str,
    args: LayoutArgs,
) -> Result<(Value, Shows), String> {
    use LayoutArgs::*;
    let (AddCard { board, .. }
    | AddColumn { board, .. }
    | RenameColumn { board, .. }
    | MoveColumn { board, .. }
    | RemoveColumn { board, .. }
    | ColumnRole { board, .. }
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
            details,
            ..
        } => {
            let column = find_column(board, &column)?;
            let before = b
                .map(|card| card_on(board, &card).map(|card| card.id.clone()))
                .transpose()?;
            let shows = Shows::NewCard {
                board: board.id.clone(),
                column: column.id.clone(),
                details: details.is_set(),
            };
            let mut body = json!({"action":"add-card","board":board.id,"column":column.id,
                "text":title.join(" "),"before":before.unwrap_or_default()});
            if let (Some(body), Value::Object(fields)) =
                (body.as_object_mut(), details.fields(session)?)
            {
                body.extend(fields);
            }
            (body, shows)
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
        ColumnRole { column, role, .. } => (
            json!({"action":"set-column-role","board":board.id,"column":column_id(&column)?,
                "text":if role == "none" { "" } else { role.as_str() }}),
            shows,
        ),
        SetPrefix { prefix, .. } => (
            json!({"action":"set-prefix","board":board.id,"text":prefix}),
            shows,
        ),
    })
}

/// What `board archive` names: cards, a column of the board, or the cards of the board
/// or column last updated before a cutoff.
struct ArchiveTarget<'a> {
    cards: &'a [String],
    column: Option<&'a str>,
    older_than: Option<i64>,
    board: Option<&'a str>,
}

/// Each card is its own edit; a whole column is one edit that archives all its cards.
fn archive(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    catalog: &BoardCatalog,
    target: &ArchiveTarget<'_>,
) -> Result<(), String> {
    let mut archived = Vec::new();
    if let Some(cutoff) = target.older_than {
        let board = find_board(catalog, target.board, false)?;
        let cards = stale_cards(board, target.column, cutoff)?;
        for card in cards {
            post(
                endpoint,
                session,
                json!({"action":"archive-card","board":board.id,"card":card.id}),
            )?;
            archived.push(card.key.clone());
        }
    } else if let Some(column) = target.column {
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
        Shows::NewCard {
            board,
            column,
            details,
        } => {
            let (board, column, card) = new_card(before, after, &board, &column, details)?;
            board_text::new_card(board, column, card, json_output);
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
            board_text::board(board, &board_text::BoardView::default(), json_output);
        }
        Shows::Nothing => {
            if json_output {
                print_json(&json!({"ok":true}));
            }
        }
    }
    Ok(())
}

/// The card an add-card created: the one the daemon names. A daemon that names none
/// predates details and reported IDs, so the card is the only one in the column the
/// earlier read did not show, and details are refused because it dropped them.
fn new_card<'a>(
    before: &BoardCatalog,
    after: &'a BoardCatalog,
    board: &str,
    column: &str,
    details: bool,
) -> Result<(&'a ProjectBoard, &'a BoardColumn, &'a BoardCard), String> {
    if !after.created.is_empty() {
        return locate(after, |card| card.id == after.created)
            .into_iter()
            .next()
            .ok_or_else(|| "the new card is not visible".to_owned());
    }
    let known: std::collections::HashSet<&str> = locate(before, |_| true)
        .into_iter()
        .map(|(_, _, card)| card.id.as_str())
        .collect();
    let unknown: Vec<_> = locate(after, |card| !known.contains(card.id.as_str()))
        .into_iter()
        .filter(|(b, c, _)| b.id == board && c.id == column)
        .collect();
    let keys = || {
        unknown
            .iter()
            .map(|(_, _, card)| card.key.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match unknown.as_slice() {
        [(_, _, card)] if details => Err(format!(
            "added {} without its details: the daemon is too old for them; set them with \
             describe, label, priority, assign and link",
            card.key
        )),
        [found] => Ok(*found),
        [] => Err("the new card is not visible".into()),
        _ => Err(format!(
            "added a card, but {} also appeared in the column; run `board show` to find yours",
            keys()
        )),
    }
}

/// What a command reads before it edits. A command that names cards reads only those
/// (and summaries of the cards they link to); one that lists reads every card as a
/// summary, without comments or activity, unless it searches them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Fetch {
    /// Card IDs or keys; empty reads every card.
    pub(super) cards: Vec<String>,
    pub(super) archived: bool,
    pub(super) summary: bool,
}

impl Fetch {
    /// Every card as a summary: boards, columns, keys and titles, no discussion.
    pub(super) fn summaries() -> Self {
        Self {
            summary: true,
            ..Self::default()
        }
    }

    /// The named cards, archived ones too.
    pub(super) fn cards<'a>(cards: impl IntoIterator<Item = &'a String>) -> Self {
        Self {
            cards: cards.into_iter().cloned().collect(),
            archived: true,
            summary: false,
        }
    }

    fn for_command(args: &BoardArgs) -> Self {
        use BoardArgs::*;
        let named = |card: &String| Self::cards([card]);
        match args {
            List | Layout(_) | DeleteArchive { .. } | Attachment { .. } => Self::summaries(),
            // A search reads comments, so it reads every card in full.
            Show(show) => Self {
                cards: Vec::new(),
                archived: show.archived,
                summary: show.search.is_none(),
            },
            Cards(CardArgs::MoveCard { card, before, .. }) => {
                Self::cards(std::iter::once(card).chain(before))
            }
            Card { card, .. }
            | Cards(
                CardArgs::RemoveCard { card }
                | CardArgs::Title { card, .. }
                | CardArgs::Describe { card, .. }
                | CardArgs::Assign { card, .. }
                | CardArgs::Unassign { card }
                | CardArgs::Link { card, .. }
                | CardArgs::Unlink { card, .. },
            )
            | Discussion(
                DiscussionArgs::Comment { card, .. }
                | DiscussionArgs::EditComment { card, .. }
                | DiscussionArgs::RemoveComment { card, .. }
                | DiscussionArgs::RemoveActivity { card, .. },
            )
            | Metadata(
                CardMetadataArgs::Priority { card, .. }
                | CardMetadataArgs::Label { card, .. }
                | CardMetadataArgs::Unlabel { card, .. }
                | CardMetadataArgs::CheckAdd { card, .. }
                | CardMetadataArgs::Check { card, .. }
                | CardMetadataArgs::Uncheck { card, .. }
                | CardMetadataArgs::CheckEdit { card, .. }
                | CardMetadataArgs::CheckRemove { card, .. },
            )
            | Pictures(AttachmentArgs::Attach { card, .. } | AttachmentArgs::Detach { card, .. }) => {
                named(card)
            }
            Archive(ArchiveArgs::Archive {
                cards,
                column,
                older_than,
                ..
            }) => match (column, older_than) {
                (None, None) => Self::cards(cards),
                _ => Self::summaries(),
            },
            Archive(ArchiveArgs::Restore { card, .. }) => named(card),
        }
    }

    fn query(&self) -> String {
        let mut query = Vec::new();
        if !self.cards.is_empty() {
            let cards: Vec<_> = self
                .cards
                .iter()
                .map(|card| super::common::encode_component(card))
                .collect();
            query.push(format!("card={}", cards.join(",")));
        }
        if self.archived {
            query.push("archived=true".into());
        }
        if self.summary {
            query.push("summary=true".into());
        }
        query.join("&")
    }
}

pub(super) fn fetch(
    endpoint: &Endpoint,
    session: &str,
    fetch: &Fetch,
) -> Result<BoardCatalog, String> {
    let query = fetch.query();
    let path = if query.is_empty() {
        routes::BOARDS.to_owned()
    } else {
        format!("{}?{query}", routes::BOARDS)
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

/// The live cards of the board, or of one column, last updated before `cutoff`. A card
/// whose update time is unknown (zero) is never stale.
fn stale_cards<'a>(
    board: &'a ProjectBoard,
    column: Option<&str>,
    cutoff: i64,
) -> Result<Vec<&'a BoardCard>, String> {
    let columns: Vec<&BoardColumn> = match column {
        Some(name) => vec![find_column(board, name)?],
        None => board.columns.iter().collect(),
    };
    Ok(columns
        .into_iter()
        .flat_map(|column| &column.cards)
        .filter(|card| card.updated_ms > 0 && card.updated_ms < cutoff)
        .collect())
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

/// `--since` and `--older-than`: a local date (2026-11-30), or a span back from now in
/// days or weeks (7d, 2w).
fn cutoff_ms(flag: &str, text: &str) -> Result<i64, String> {
    let invalid = |reason: String| {
        format!("{flag} {text}: {reason}; use a date (2026-11-30) or a span (7d, 2w)")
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

#[cfg(test)]
#[path = "board_tests.rs"]
mod tests;
