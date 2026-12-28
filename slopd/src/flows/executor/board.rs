//! `card.*`: board reads and edits as the run, through the board store and the edit path
//! the HTTP handler uses (`application::board_edits`). The run sees the boards its
//! permissions show (`seen_boards`) and edits with `board_access`; each edit carries the
//! write token `RUN:INDEX:N` (N counts the call's edits), so a retried call applies once.
use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::Value as Json;

use super::args::decode;
use super::refs::{self, AgentRef, Subject};
use super::{deadline, done, nothing, require};
use crate::application::Application;
use crate::application::boards::{Action, Editor, Read};
use crate::config::BoardAccess;
use crate::flows::api::call::Call;
use crate::flows::api::values;
use crate::flows::exec::{Checked, Executed, RunContext};
use crate::flows::store::{Outcome, WaitSpec};
use crate::shared::wire;

pub(super) async fn execute(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    match call.name.as_str() {
        "card.get" => get(app, ctx, call).await,
        "card.create" => create(app, ctx, call).await,
        "card.update" => update(app, ctx, call).await,
        "card.comment" | "card.check_add" => note(app, ctx, call).await,
        "card.link" => link(app, ctx, call).await,
        "card.wait_column" => wait_column(app, ctx, call).await,
        _ => Err(anyhow!("unknown call {}", call.name)),
    }
}

// ── Reading ────────────────────────────────────────────────────────────

/// The boards a run reads and edits: every project's board identity and the ones its
/// permissions show.
pub(super) struct Boards {
    projects: Vec<(String, String)>,
    visible: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub(super) struct Column {
    id: String,
    name: String,
    role: String,
}

impl Column {
    fn of(column: &wire::BoardColumn) -> Self {
        Self {
            id: column.id.clone(),
            name: column.name.clone(),
            role: column.role.clone(),
        }
    }

    /// A column filter among its board's `columns`: a role, or a name without regard to case
    /// unless another column holds the role it spells (`ColumnRef::matches`).
    fn matches(&self, wanted: &str, columns: &[Column]) -> bool {
        let holds = |column: &Column| !column.role.is_empty() && column.role == wanted;
        holds(self) || (self.name.eq_ignore_ascii_case(wanted) && !columns.iter().any(holds))
    }
}

/// A board's columns for a message: each name, with its role when that differs.
fn listed(columns: &[Column]) -> String {
    let named: Vec<String> = columns
        .iter()
        .map(|column| {
            if column.role.is_empty() || column.role.eq_ignore_ascii_case(&column.name) {
                column.name.clone()
            } else {
                format!("{} ({})", column.name, column.role)
            }
        })
        .collect();
    named.join(", ")
}

/// A card where it is: its board, the board's columns and its own column.
#[derive(Clone)]
pub(super) struct Placed {
    board: String,
    columns: Vec<Column>,
    column: Column,
    card: wire::BoardCard,
}

impl Placed {
    pub(super) fn value(&self) -> values::Card {
        let some = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
        values::Card {
            id: self.card.id.clone(),
            key: self.card.key.clone(),
            title: self.card.title.clone(),
            column: if self.column.role.is_empty() {
                self.column.name.clone()
            } else {
                self.column.role.clone()
            },
            column_name: self.column.name.clone(),
            assignee: some(&self.card.assignee),
            labels: self.card.labels.clone(),
            priority: some(&self.card.priority),
            project: self.board.clone(),
        }
    }

    fn column_id(&self, wanted: &str) -> Result<String> {
        self.columns
            .iter()
            .find(|column| column.matches(wanted, &self.columns))
            .map(|column| column.id.clone())
            .ok_or_else(|| {
                anyhow!(
                    "card {}'s board has no column {wanted} (its columns: {})",
                    self.card.key,
                    listed(&self.columns)
                )
            })
    }

    /// An edit of this card on its board; the caller sets the action and its text.
    pub(super) fn card_edit(&self) -> wire::BoardEdit {
        wire::BoardEdit {
            board: self.board.clone(),
            card: self.card.id.clone(),
            ..wire::BoardEdit::default()
        }
    }

    /// Whether the card links `kind`/`target` (a worktree's cards).
    fn links(&self, kind: &str, target: &str) -> bool {
        self.card
            .links
            .iter()
            .any(|link| link.kind == kind && link.target == target)
    }
}

/// Matches a card reference: its ID, key or an earlier key (keys without regard to case).
fn names(card: &wire::BoardCard, reference: &str) -> bool {
    card.id == reference
        || card.key.eq_ignore_ascii_case(reference)
        || card
            .previous_keys
            .iter()
            .any(|key| key.eq_ignore_ascii_case(reference))
}

/// Every card of a catalog where it is.
fn placed(catalog: wire::BoardCatalog) -> Vec<Placed> {
    let mut found = Vec::new();
    for board in catalog.boards {
        let columns: Vec<Column> = board.columns.iter().map(Column::of).collect();
        for column in board.columns {
            let place = Column::of(&column);
            for card in column.cards {
                found.push(Placed {
                    board: board.id.clone(),
                    columns: columns.clone(),
                    column: place.clone(),
                    card,
                });
            }
        }
    }
    found
}

/// Refuses unless the run's board access reaches `need`: [`Boards::open`]'s check, for a
/// call that decides it before opening the boards (a dry run's write never opens them).
pub(super) fn require_access(ctx: &RunContext, need: BoardAccess) -> Result<()> {
    let permission = match need {
        BoardAccess::Off | BoardAccess::Read => "board_access: read",
        BoardAccess::Write => "board_access: write",
        BoardAccess::Admin => "board_access: admin",
    };
    require(ctx.permissions.board_access >= need, permission)
}

impl Boards {
    /// Refuses unless the run's board access reaches `need`.
    pub(super) async fn open(
        app: &Application,
        ctx: &RunContext,
        need: BoardAccess,
    ) -> Result<Self> {
        require_access(ctx, need)?;
        let config = app.config_authority.read_config().await;
        let projects = crate::application::boards::identities(&config);
        drop(config);
        Ok(Self {
            projects,
            visible: ctx.permissions.seen_boards(Some(&ctx.project)),
        })
    }

    async fn read(&self, app: &Application, cards: Vec<String>) -> Result<wire::BoardCatalog> {
        app.services
            .boards
            .read(
                self.projects.clone(),
                Read {
                    cards,
                    summary: true,
                    visible: self.visible.clone(),
                    ..Read::default()
                },
            )
            .await
    }

    /// The cards `references` name, in that order, a card named twice once; a card the run
    /// cannot see is unknown.
    pub(super) async fn cards(
        &self,
        app: &Application,
        references: &[String],
    ) -> Result<Vec<Placed>> {
        self.find(app, references)
            .await?
            .map_err(|missing| anyhow!(missing))
    }

    /// [`cards`](Self::cards), telling a failed read (the outer error) from a card that is
    /// not there or not visible (the inner one, a definitive answer).
    async fn find(
        &self,
        app: &Application,
        references: &[String],
    ) -> Result<std::result::Result<Vec<Placed>, String>> {
        if references.is_empty() {
            return Ok(Ok(Vec::new()));
        }
        let found = placed(self.read(app, references.to_vec()).await?);
        let mut named: Vec<Placed> = Vec::new();
        for reference in references {
            let Some(place) = found.iter().find(|place| names(&place.card, reference)) else {
                return Ok(Err(format!("no card {reference}")));
            };
            if !named.iter().any(|known| known.card.id == place.card.id) {
                named.push(place.clone());
            }
        }
        Ok(Ok(named))
    }

    /// Every card of the run's project board that links `kind`/`target`.
    pub(super) async fn linking(
        &self,
        app: &Application,
        ctx: &RunContext,
        kind: &str,
        target: &str,
    ) -> Result<Vec<Placed>> {
        let catalog = app
            .services
            .boards
            .read(
                self.projects.clone(),
                Read {
                    summary: true,
                    visible: Some(vec![ctx.project.clone()]),
                    ..Read::default()
                },
            )
            .await?;
        Ok(placed(catalog)
            .into_iter()
            .filter(|place| place.links(kind, target))
            .collect())
    }

    /// The run's project board, its columns only.
    async fn project_board(&self, app: &Application, ctx: &RunContext) -> Result<Vec<Column>> {
        // A reference that names no card reads the columns alone.
        let catalog = self.read(app, vec![String::from("\u{0}")]).await?;
        catalog
            .boards
            .iter()
            .find(|board| board.id == ctx.project && !board.archived)
            .map(|board| board.columns.iter().map(Column::of).collect())
            .ok_or_else(|| anyhow!("the project has no board"))
    }

    /// Applies `edits` in order, each with the call's next write token.
    pub(super) async fn apply_all(
        &self,
        app: &Application,
        ctx: &RunContext,
        edits: impl IntoIterator<Item = wire::BoardEdit>,
        sequence: &mut u32,
    ) -> Result<()> {
        for edit in edits {
            self.edit(app, ctx, edit, sequence).await?;
        }
        Ok(())
    }

    /// Applies one edit as the run, with the call's next write token.
    async fn edit(
        &self,
        app: &Application,
        ctx: &RunContext,
        edit: wire::BoardEdit,
        sequence: &mut u32,
    ) -> Result<wire::BoardCatalog> {
        let action = Action::parse(&edit.action)?;
        require(
            !action.host_only() && ctx.permissions.board_access >= action.access(),
            "board_access",
        )?;
        require(
            ctx.permissions.sees_board(&edit.board, Some(&ctx.project)),
            "boards",
        )?;
        let token = format!("{}:{}:{}", ctx.run, ctx.index, sequence);
        *sequence += 1;
        let editor = Editor::new(ctx.actor.clone(), Vec::new());
        crate::application::board_edits::apply(
            app,
            self.projects.clone(),
            edit,
            editor,
            Some(token),
        )
        .await
    }
}

/// A card write's checks before its effect, for a dry run: write access, the project
/// board for a new card, and each named card on a board the run may see (a dry run's
/// placeholder cards pass).
pub(super) async fn authorize(app: &Application, ctx: &RunContext, call: &Call) -> Result<()> {
    let boards = Boards::open(app, ctx, BoardAccess::Write).await?;
    match call.name.as_str() {
        "card.create" => {
            boards.project_board(app, ctx).await?;
        }
        "card.update" | "card.comment" | "card.check_add" | "card.link" => {
            let named = refs::cards(call.args.get("cards").unwrap_or(&Json::Null))?;
            let real: Vec<String> = named
                .into_iter()
                .filter(|card| !super::dry::is_placeholder(card))
                .collect();
            boards.cards(app, &real).await?;
        }
        _ => {}
    }
    Ok(())
}

/// A card edit on `place`'s board.
fn card_edit(place: &Placed, action: &str, text: impl Into<String>) -> wire::BoardEdit {
    wire::BoardEdit {
        action: action.to_owned(),
        text: text.into(),
        ..place.card_edit()
    }
}

/// The name an assignment records: `host`, or the agent's current name when its identity
/// still resolves (a renamed agent keeps its assignments).
async fn assignee(app: &Application, agent: &AgentRef) -> String {
    match agent {
        AgentRef::Host => crate::tasks::HOST.to_owned(),
        AgentRef::Agent { id: Some(id), name } => app
            .sessions
            .session_cfg_by_identity(id)
            .await
            .map_or_else(|| name.clone(), |session| session.name),
        AgentRef::Agent { id: None, name } => name.clone(),
    }
}

// ── Calls ──────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct GetArgs {
    key: String,
}

async fn get(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: GetArgs = decode(call)?;
    let boards = Boards::open(app, ctx, BoardAccess::Read).await?;
    let place = boards.cards(app, &[args.key]).await?.remove(0);
    done(place.value())
}

#[derive(Deserialize)]
struct CreateArgs {
    title: String,
    #[serde(default = "backlog")]
    column: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    labels: Option<Vec<String>>,
    #[serde(default)]
    assignee: Json,
    #[serde(default)]
    link: Json,
}

fn backlog() -> String {
    "backlog".to_owned()
}

async fn create(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: CreateArgs = decode(call)?;
    let boards = Boards::open(app, ctx, BoardAccess::Write).await?;
    let columns = boards.project_board(app, ctx).await?;
    let column = columns
        .iter()
        .find(|column| column.matches(&args.column, &columns))
        .ok_or_else(|| {
            anyhow!(
                "the project's board has no column {} (its columns: {})",
                args.column,
                listed(&columns)
            )
        })?;
    let assignee = match &args.assignee {
        Json::Null => String::new(),
        value => assignee(app, &AgentRef::parse(value)?).await,
    };
    let links = Subject::list(&args.link)?
        .iter()
        .map(|subject| {
            let (kind, target) = subject.link();
            wire::BoardLink {
                kind: kind.to_owned(),
                target: target.to_owned(),
                ..wire::BoardLink::default()
            }
        })
        .collect();
    let edit = wire::BoardEdit {
        action: "add-card".to_owned(),
        board: ctx.project.clone(),
        column: column.id.clone(),
        text: args.title,
        description: args.description,
        labels: args.labels.unwrap_or_default(),
        assignee,
        links,
        ..wire::BoardEdit::default()
    };
    let created = boards.edit(app, ctx, edit, &mut 0).await?.created;
    if created.is_empty() {
        bail!("the board created no card");
    }
    done(boards.cards(app, &[created]).await?.remove(0).value())
}

#[derive(Deserialize)]
struct UpdateArgs {
    cards: Json,
    #[serde(default)]
    column: Option<String>,
    #[serde(default)]
    assignee: Json,
    #[serde(default)]
    labels: Option<Vec<String>>,
    #[serde(default)]
    comment: Option<String>,
}

/// Each change in a fixed order per card (move, assign, labels, comment), so a retried
/// call numbers its edits as the first attempt did.
async fn update(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: UpdateArgs = decode(call)?;
    let references = refs::cards(&args.cards)?;
    let boards = Boards::open(app, ctx, BoardAccess::Write).await?;
    let places = boards.cards(app, &references).await?;
    let assignee = match &args.assignee {
        Json::Null => None,
        value => Some(assignee(app, &AgentRef::parse(value)?).await),
    };
    let mut sequence = 0;
    for place in &places {
        if let Some(column) = &args.column {
            let edit = wire::BoardEdit {
                column: place.column_id(column)?,
                ..card_edit(place, "move-card", "")
            };
            boards.edit(app, ctx, edit, &mut sequence).await?;
        }
        if let Some(name) = &assignee {
            let edit = card_edit(place, "assign", name.clone());
            boards.edit(app, ctx, edit, &mut sequence).await?;
        }
        for label in args.labels.iter().flatten() {
            let edit = card_edit(place, "label", label.clone());
            boards.edit(app, ctx, edit, &mut sequence).await?;
        }
        if let Some(comment) = &args.comment {
            let edit = card_edit(place, "comment", comment.clone());
            boards.edit(app, ctx, edit, &mut sequence).await?;
        }
    }
    let ids: Vec<String> = places.iter().map(|place| place.card.id.clone()).collect();
    let after = boards.cards(app, &ids).await?;
    done(after.iter().map(Placed::value).collect::<Vec<_>>())
}

#[derive(Deserialize)]
struct NoteArgs {
    cards: Json,
    text: String,
}

/// `card.comment` and `card.check_add`: one entry per card.
async fn note(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: NoteArgs = decode(call)?;
    let action = if call.name == "card.comment" {
        "comment"
    } else {
        "add-check"
    };
    let boards = Boards::open(app, ctx, BoardAccess::Write).await?;
    let places = boards.cards(app, &refs::cards(&args.cards)?).await?;
    let mut sequence = 0;
    for place in &places {
        let edit = card_edit(place, action, args.text.clone());
        boards.edit(app, ctx, edit, &mut sequence).await?;
    }
    nothing()
}

#[derive(Deserialize)]
struct LinkArgs {
    cards: Json,
    target: Json,
}

async fn link(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: LinkArgs = decode(call)?;
    let targets = Subject::list(&args.target)?;
    let boards = Boards::open(app, ctx, BoardAccess::Write).await?;
    let places = boards.cards(app, &refs::cards(&args.cards)?).await?;
    let mut sequence = 0;
    for place in &places {
        for target in &targets {
            let (kind, text) = target.link();
            let edit = wire::BoardEdit {
                kind: kind.to_owned(),
                ..card_edit(place, "link", text)
            };
            boards.edit(app, ctx, edit, &mut sequence).await?;
        }
    }
    nothing()
}

#[derive(Deserialize)]
struct WaitColumnArgs {
    cards: Json,
    column: String,
    #[serde(default)]
    timeout: Option<String>,
}

async fn wait_column(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: WaitColumnArgs = decode(call)?;
    let references = refs::cards(&args.cards)?;
    if references.is_empty() {
        bail!("card.wait_column needs a card");
    }
    if let Some(placeholder) = super::dry::card(&references) {
        return done(placeholder);
    }
    let deadline = deadline(ctx, args.timeout.as_deref())?;
    let boards = Boards::open(app, ctx, BoardAccess::Read).await?;
    let places = boards.cards(app, &references).await?;
    if let Some(card) = in_column(&places, &args.column) {
        return done(card);
    }
    Ok(Executed::Wait {
        spec: WaitSpec::CardColumn {
            cards: places.iter().map(|place| place.card.id.clone()).collect(),
            column: args.column,
            keys: places.iter().map(|place| place.card.key.clone()).collect(),
        },
        deadline_ms: deadline,
        effect: Json::Null,
    })
}

/// The first card, once every card is in `column`.
fn in_column(places: &[Placed], column: &str) -> Option<values::Card> {
    places
        .iter()
        .all(|place| place.column.matches(column, &place.columns))
        .then(|| places.first().map(Placed::value))
        .flatten()
}

/// Re-checks a `CardColumn` wait. A card that disappeared ends the wait with an error.
pub(super) async fn check_column(
    app: &Application,
    ctx: &RunContext,
    cards: &[String],
    column: &str,
) -> Result<Checked> {
    // A refused permission or a card gone ends the wait; a failed read is retried.
    let boards = match Boards::open(app, ctx, BoardAccess::Read).await {
        Ok(boards) => boards,
        Err(refused) => return Ok(Checked::Ready(Outcome::Error(format!("{refused:#}")))),
    };
    let places = match boards.find(app, cards).await? {
        Ok(places) => places,
        Err(missing) => return Ok(Checked::Ready(Outcome::Error(missing))),
    };
    Ok(match in_column(&places, column) {
        Some(card) => Checked::Ready(Outcome::Value(serde_json::to_value(card)?)),
        None => Checked::Pending,
    })
}

#[cfg(test)]
#[path = "board_tests.rs"]
mod tests;
