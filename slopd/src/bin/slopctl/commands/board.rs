//! Board commands use stable IDs from list/show. The daemon validates destination
//! membership under its transaction and returns the committed catalog.
use super::super::{
    format::print_json,
    http::{Endpoint, request},
};
use crate::shared::protocol::routes;
use serde_json::{Value, json};

#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum BoardArgs {
    /// List active and archived boards with their stable IDs
    List,
    /// Show ordered columns, cards, assignments, comments and resource links
    Show {
        /// Omit to show the first visible board.
        board: Option<String>,
    },
    SetPrefix {
        board: String,
        prefix: String,
    },
    EditComment {
        board: String,
        card: String,
        entry: i64,
        text: String,
    },
    RemoveComment {
        board: String,
        card: String,
        entry: i64,
    },
    RemoveActivity {
        board: String,
        card: String,
        entry: i64,
    },
    /// Append a column, or insert it before another column
    AddColumn {
        board: String,
        name: String,
        #[arg(long)]
        before: Option<String>,
    },
    RenameColumn {
        board: String,
        column: String,
        name: String,
    },
    /// Reorder a column; omit --before to append
    MoveColumn {
        board: String,
        column: String,
        #[arg(long)]
        before: Option<String>,
    },
    /// Remove an empty column
    RemoveColumn {
        board: String,
        column: String,
    },
    AddCard {
        board: String,
        column: String,
        title: String,
        #[arg(long)]
        before: Option<String>,
    },
    /// Move an existing card between columns of the same board
    MoveCard {
        board: String,
        column: String,
        card: String,
        #[arg(long)]
        before: Option<String>,
    },
    RemoveCard {
        board: String,
        card: String,
    },
    Title {
        board: String,
        card: String,
        text: String,
    },
    Describe {
        board: String,
        card: String,
        text: String,
    },
    /// Set the sole assignee; omit name to assign yourself
    Assign {
        board: String,
        card: String,
        name: Option<String>,
    },
    Unassign {
        board: String,
        card: String,
    },
    Comment {
        board: String,
        card: String,
        text: String,
    },
    Link {
        board: String,
        card: String,
        kind: String,
        target: String,
    },
    Unlink {
        board: String,
        card: String,
        kind: String,
        target: String,
    },
    #[command(flatten)]
    Metadata(CardMetadataArgs),
    #[command(flatten)]
    Pictures(AttachmentArgs),
    /// Permanently delete an archived board and its remaining cards
    DeleteArchive {
        board: String,
        #[arg(long, required = true)]
        confirm: bool,
    },
}

/// Pictures attached to cards.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum AttachmentArgs {
    /// Attach a PNG, JPEG, GIF or WebP picture to a card
    Attach {
        board: String,
        card: String,
        file: std::path::PathBuf,
    },
    Detach {
        board: String,
        card: String,
        attachment: String,
    },
    /// Save an attachment's picture; IDs are in the card's attachments
    Attachment {
        id: String,
        output: std::path::PathBuf,
    },
}

/// Priority, label and checklist edits on one card.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum CardMetadataArgs {
    /// Set the priority: low, medium, high or urgent; omit it to clear
    Priority {
        board: String,
        card: String,
        #[arg(value_parser = ["low", "medium", "high", "urgent"])]
        level: Option<String>,
    },
    Label {
        board: String,
        card: String,
        name: String,
    },
    Unlabel {
        board: String,
        card: String,
        name: String,
    },
    /// Append a checklist item
    CheckAdd {
        board: String,
        card: String,
        text: String,
    },
    /// Mark a checklist item done; IDs are in the card's checklist
    Check {
        board: String,
        card: String,
        item: i64,
    },
    Uncheck {
        board: String,
        card: String,
        item: i64,
    },
    CheckEdit {
        board: String,
        card: String,
        item: i64,
        text: String,
    },
    CheckRemove {
        board: String,
        card: String,
        item: i64,
    },
}

pub(super) fn run(endpoint: &Endpoint, session: &str, args: BoardArgs) -> Result<(), String> {
    use BoardArgs::*;
    let body = match args {
        List | Show { .. } => {
            let catalog = request(endpoint, session, "GET", routes::BOARDS, None)?;
            return show(&catalog, args);
        }
        SetPrefix { board, prefix } => json!({"action":"set-prefix","board":board,"text":prefix}),
        EditComment {
            board,
            card,
            entry,
            text,
        } => {
            json!({"action":"edit-comment","board":board,"card":card,"entry_id":entry,"text":text})
        }
        RemoveComment { board, card, entry } => {
            json!({"action":"remove-comment","board":board,"card":card,"text":entry.to_string()})
        }
        RemoveActivity { board, card, entry } => {
            json!({"action":"remove-activity","board":board,"card":card,"text":entry.to_string()})
        }
        AddColumn {
            board,
            name,
            before,
        } => {
            json!({"action":"add-column","board":board,"text":name,"before":before.unwrap_or_default()})
        }
        RenameColumn {
            board,
            column,
            name,
        } => json!({"action":"rename-column","board":board,"column":column,"text":name}),
        MoveColumn {
            board,
            column,
            before,
        } => {
            json!({"action":"move-column","board":board,"column":column,"before":before.unwrap_or_default()})
        }
        RemoveColumn { board, column } => {
            json!({"action":"remove-column","board":board,"column":column})
        }
        AddCard {
            board,
            column,
            title,
            before,
        } => {
            json!({"action":"add-card","board":board,"column":column,"text":title,"before":before.unwrap_or_default()})
        }
        MoveCard {
            board,
            column,
            card,
            before,
        } => {
            if writable_card_board(endpoint, session, &card)? != board {
                return Err("cards can only move between columns of the same board".into());
            }
            json!({"action":"move-card","board":board,"column":column,"card":card,"before":before.unwrap_or_default()})
        }
        RemoveCard { board, card } => json!({"action":"remove-card","board":board,"card":card}),
        Title { board, card, text } => {
            json!({"action":"title","board":board,"card":card,"text":text})
        }
        Describe { board, card, text } => {
            json!({"action":"describe","board":board,"card":card,"text":text})
        }
        Assign { board, card, name } => {
            json!({"action":"assign","board":board,"card":card,"text":name.as_deref().unwrap_or(session)})
        }
        Unassign { board, card } => json!({"action":"assign","board":board,"card":card,"text":""}),
        Comment { board, card, text } => {
            json!({"action":"comment","board":board,"card":card,"text":text})
        }
        Link {
            board,
            card,
            kind,
            target,
        } => json!({"action":"link","board":board,"card":card,"kind":kind,"text":target}),
        Unlink {
            board,
            card,
            kind,
            target,
        } => json!({"action":"unlink","board":board,"card":card,"kind":kind,"text":target}),
        Metadata(args) => metadata_body(args),
        Pictures(args) => return pictures(endpoint, session, args),
        DeleteArchive { board, confirm } => {
            json!({"action":"delete-archive","board":board,"confirm":confirm})
        }
    };
    post(endpoint, session, body)
}

fn post(endpoint: &Endpoint, session: &str, body: Value) -> Result<(), String> {
    print_json(&request(
        endpoint,
        session,
        "POST",
        routes::BOARDS,
        Some(body),
    )?);
    Ok(())
}

fn pictures(endpoint: &Endpoint, session: &str, args: AttachmentArgs) -> Result<(), String> {
    match args {
        AttachmentArgs::Attach { board, card, file } => {
            let mime =
                picture_type(&file).ok_or("attach a .png, .jpg, .jpeg, .gif or .webp file")?;
            let data = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let name = file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            post(
                endpoint,
                session,
                json!({"action":"attach","board":board,"card":card,"kind":mime,"text":name,"data":data}),
            )
        }
        AttachmentArgs::Detach {
            board,
            card,
            attachment,
        } => post(
            endpoint,
            session,
            json!({"action":"detach","board":board,"card":card,"text":attachment}),
        ),
        AttachmentArgs::Attachment { id, output } => {
            let path =
                routes::BOARD_ATTACHMENT.replace(":id", &super::common::encode_component(&id));
            let reply = request(endpoint, session, "GET", &path, None)?;
            let picture: crate::shared::wire::BoardAttachmentData =
                serde_json::from_value(reply).map_err(|e| e.to_string())?;
            std::fs::write(&output, &picture.data)
                .map_err(|e| format!("{}: {e}", output.display()))?;
            print_json(&json!({"path":output,"mime":picture.mime,"bytes":picture.data.len()}));
            Ok(())
        }
    }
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

fn metadata_body(args: CardMetadataArgs) -> Value {
    use CardMetadataArgs::*;
    match args {
        Priority { board, card, level } => {
            json!({"action":"priority","board":board,"card":card,"text":level.unwrap_or_default()})
        }
        Label { board, card, name } => {
            json!({"action":"label","board":board,"card":card,"text":name})
        }
        Unlabel { board, card, name } => {
            json!({"action":"unlabel","board":board,"card":card,"text":name})
        }
        CheckAdd { board, card, text } => {
            json!({"action":"add-check","board":board,"card":card,"text":text})
        }
        Check { board, card, item } => {
            json!({"action":"check","board":board,"card":card,"entry_id":item})
        }
        Uncheck { board, card, item } => {
            json!({"action":"uncheck","board":board,"card":card,"entry_id":item})
        }
        CheckEdit {
            board,
            card,
            item,
            text,
        } => json!({"action":"edit-check","board":board,"card":card,"entry_id":item,"text":text}),
        CheckRemove { board, card, item } => {
            json!({"action":"remove-check","board":board,"card":card,"entry_id":item})
        }
    }
}

fn writable_card_board(
    endpoint: &Endpoint,
    session: &str,
    reference: &str,
) -> Result<String, String> {
    let value = request(endpoint, session, "GET", routes::BOARDS, None)?;
    let catalog: crate::shared::wire::BoardCatalog =
        serde_json::from_value(value).map_err(|e| e.to_string())?;
    if !catalog.can_write {
        return Err("board write access required".into());
    }
    let board = catalog
        .boards
        .into_iter()
        .find(|board| {
            board.columns.iter().flat_map(|col| &col.cards).any(|card| {
                card.key == reference
                    || card.id == reference
                    || card.previous_keys.iter().any(|key| key == reference)
            })
        })
        .ok_or_else(|| format!("card {reference} not found"))?;
    if board.archived {
        return Err("board is archived".into());
    }
    Ok(board.id)
}

pub(super) fn attachment_target<'a>(
    endpoint: &Endpoint,
    session: &str,
    card: Option<&'a str>,
) -> Result<Option<(String, &'a str)>, String> {
    card.map(|key| writable_card_board(endpoint, session, key).map(|board| (board, key)))
        .transpose()
}

pub(super) fn attach_created(
    endpoint: &Endpoint,
    session: &str,
    target: Option<(String, &str)>,
    result: &Value,
) -> Result<(), String> {
    let Some((board, card)) = target else {
        return Ok(());
    };
    let id = result
        .pointer("/task/id")
        .and_then(Value::as_str)
        .ok_or("missing created task ID")?;
    request(endpoint, session, "POST", routes::BOARDS, Some(json!({"action":"link","board":board,"card":card,"kind":"task","text":id})))
        .map(|_| ())
        .map_err(|e| format!("Created task {id}. Attachment failed: {e}. Retry with slopctl board link {board} {card} task {id}"))
}

fn show(catalog: &Value, args: BoardArgs) -> Result<(), String> {
    let boards = catalog
        .get("boards")
        .and_then(Value::as_array)
        .ok_or("missing boards")?;
    if let BoardArgs::Show { board } = args {
        print_json(
            boards
                .iter()
                .find(|b| board.as_ref().is_none_or(|id| b["id"] == id.as_str()))
                .ok_or("board not found")?,
        );
    } else {
        print_json(&Value::Array(
            boards
                .iter()
                .map(
                    |b| json!({"id":b.get("id"),"name":b.get("name"),"archived":b.get("archived")}),
                )
                .collect(),
        ));
    }
    Ok(())
}
