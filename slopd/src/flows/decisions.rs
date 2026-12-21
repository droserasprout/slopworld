//! Decisions: questions to the user in the Inbox (SW-690 M4), asked by a flow run
//! (`ask.host`) or by an agent outside flows (`slopctl decision ask`), kept in the
//! `decisions` table of `flows.sqlite3`.
//!
//! This module owns validation, the lifecycle (`open` → `answered` | `withdrawn` |
//! `expired`), thread folding (`earlier`) and the `decision.*` workspace events. It holds no
//! authorization and no notification policy: `application::inbox` resolves callers and
//! reference labels, raises and resolves the decision notice, records answers on cards and
//! publishes `InboxChanged`. The engine (`ask.host`) calls the same coordinator.

use super::events::{Actor, Cause, EventKind, EventSink, NewEvent};
use super::store::{CommentRule, DecisionChoice, DecisionItem, DecisionItemAnswer, DecisionState};
use anyhow::Context;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Most characters in a title.
pub(crate) const MAX_TITLE_CHARS: usize = 200;
/// Most bytes in a Markdown body or an answer comment.
pub(crate) const MAX_BODY_BYTES: usize = 64 * 1024;
pub(crate) const MAX_COMMENT_BYTES: usize = 16 * 1024;
pub(crate) const MAX_CHOICES: usize = 20;
pub(crate) const MAX_ABOUT: usize = 20;
/// Most items (rows) on one decision, and the characters of an item's label and description.
pub(crate) const MAX_ITEMS: usize = 200;
pub(crate) const MAX_ITEM_LABEL_CHARS: usize = 200;
pub(crate) const MAX_ITEM_DESCRIPTION_CHARS: usize = 2000;
/// Most bytes in an item's answer text.
pub(crate) const MAX_ITEM_TEXT_BYTES: usize = 4 * 1024;

/// Most closed decisions a list returns besides every open one.
const CLOSED_LIMIT: usize = 200;
/// Decisions asked by the agent identity bound to `?1`.
const AGENT: &str = "json_extract(asker, '$.type')='agent' AND json_extract(asker, '$.id')=?1";

/// `next_deadline` before the connection has read the table.
const DEADLINE_UNKNOWN: u64 = 0;
/// `next_deadline` when no open decision has a deadline.
const NO_DEADLINE: u64 = u64::MAX;

/// What a decision is about: `worktree:ID`, `card:KEY`, `task:ID`, `run:ID`, and
/// `flow:PROJECT/NAME` (the daemon's own requests to approve a flow, never parsed from a
/// request).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RefKind {
    Worktree,
    Card,
    Task,
    Run,
    Flow,
}

impl RefKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RefKind::Worktree => "worktree",
            RefKind::Card => "card",
            RefKind::Task => "task",
            RefKind::Run => "run",
            RefKind::Flow => "flow",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "worktree" => Some(RefKind::Worktree),
            "card" => Some(RefKind::Card),
            "task" => Some(RefKind::Task),
            "run" => Some(RefKind::Run),
            _ => None,
        }
    }
}

/// One `about` entry as stored (`decisions.about`) and shown (`FlowLink`). The label is
/// resolved when the decision is asked, so the Inbox reads no other store.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Reference {
    pub(crate) kind: RefKind,
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) label: String,
    /// A card's stable ID, resolved at ask time: its key (`id`) changes with the board's
    /// prefix, and the board keeps only the one before.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) card: String,
}

impl Reference {
    pub(crate) fn new(kind: RefKind, id: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.into(),
            label: String::new(),
            card: String::new(),
        }
    }

    /// `KIND:ID`, as `slopctl decision ask --about` and `DecisionAsk.about` give it.
    pub(crate) fn parse(text: &str) -> Result<Self, DecisionError> {
        let (kind, id) = text
            .split_once(':')
            .and_then(|(kind, id)| Some((RefKind::parse(kind.trim())?, id.trim())))
            .filter(|(_, id)| !id.is_empty())
            .ok_or_else(|| {
                DecisionError::Invalid(format!(
                    "`{text}` is not a reference; use worktree:ID, card:KEY, task:ID or run:ID"
                ))
            })?;
        Ok(Self::new(kind, id))
    }
}

/// A question as asked. Runs pass their journal position and the thread `run:<id>:<line>`;
/// agents and the user leave `thread` empty and get a fresh one.
#[derive(Clone, Debug)]
pub(crate) struct AskRequest {
    /// Project ID.
    pub(crate) project: String,
    pub(crate) asker: Actor,
    pub(crate) run: Option<String>,
    pub(crate) idx: Option<i64>,
    pub(crate) thread: Option<String>,
    /// Empty takes the body's first line.
    pub(crate) title: String,
    /// Markdown.
    pub(crate) body: String,
    pub(crate) about: Vec<Reference>,
    /// Empty: an open question answered by a comment under `comment`.
    pub(crate) choices: Vec<DecisionChoice>,
    pub(crate) comment: CommentRule,
    /// Rows the user ticks and may write on, answered with the choice.
    pub(crate) items: Vec<DecisionItem>,
    pub(crate) deadline_ms: Option<u64>,
    pub(crate) default_choice: Option<String>,
}

/// Who answered: the user, or the deadline with the default choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnsweredBy {
    Host,
    Deadline,
}

impl AnsweredBy {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            AnsweredBy::Host => "host",
            AnsweredBy::Deadline => "deadline",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "host" => Some(AnsweredBy::Host),
            "deadline" => Some(AnsweredBy::Deadline),
            _ => None,
        }
    }
}

/// The recorded answer. `choice` is empty for an open question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AnswerRecord {
    pub(crate) choice: String,
    pub(crate) comment: String,
    /// Every item of the decision, in the asked order.
    pub(crate) items: Vec<DecisionItemAnswer>,
    pub(crate) by: AnsweredBy,
    pub(crate) at_ms: u64,
}

/// The user's reply to an open decision.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reply {
    /// A choice key; empty for an open question.
    pub(crate) choice: String,
    pub(crate) comment: String,
    /// The items the user changed or wrote on, any order; the rest keep their defaults.
    pub(crate) items: Vec<DecisionItemAnswer>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Decision {
    pub(crate) id: String,
    pub(crate) project: String,
    pub(crate) asker: Actor,
    pub(crate) run: Option<String>,
    pub(crate) idx: Option<i64>,
    pub(crate) thread: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) about: Vec<Reference>,
    pub(crate) choices: Vec<DecisionChoice>,
    pub(crate) comment: CommentRule,
    pub(crate) items: Vec<DecisionItem>,
    pub(crate) deadline_ms: Option<u64>,
    pub(crate) default_choice: Option<String>,
    pub(crate) state: DecisionState,
    /// Set when answered or expired.
    pub(crate) answer: Option<AnswerRecord>,
    pub(crate) created_ms: u64,
    /// Earlier answered asks of the same thread, oldest first; filled on reads that fold.
    pub(crate) earlier: Vec<Decision>,
}

impl Decision {
    /// The label of a choice key, or the key when it names none (open questions).
    pub(crate) fn choice_label<'a>(&'a self, key: &'a str) -> &'a str {
        self.choices
            .iter()
            .find(|choice| choice.key == key)
            .map_or(key, |choice| choice.label.as_str())
    }

    /// Asked by this agent identity.
    pub(crate) fn asked_by_agent(&self, identity: &str) -> bool {
        matches!(&self.asker, Actor::Agent { id, .. } if id == identity)
    }
}

/// Why an operation was refused. The API maps these to 400, 404, 409 and 500.
#[derive(Debug)]
pub(crate) enum DecisionError {
    Invalid(String),
    NotFound,
    /// The decision has left the Inbox; the first answer won.
    Closed(DecisionState),
    Internal(anyhow::Error),
}

impl std::fmt::Display for DecisionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecisionError::Invalid(message) => f.write_str(message),
            DecisionError::NotFound => f.write_str("No such decision."),
            DecisionError::Closed(state) => {
                write!(f, "The decision is already {}.", state.as_str())
            }
            DecisionError::Internal(error) => write!(f, "{error:#}"),
        }
    }
}

impl From<anyhow::Error> for DecisionError {
    fn from(error: anyhow::Error) -> Self {
        DecisionError::Internal(error)
    }
}

impl From<rusqlite::Error> for DecisionError {
    fn from(error: rusqlite::Error) -> Self {
        DecisionError::Internal(error.into())
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T, DecisionError> {
    Err(DecisionError::Invalid(message.into()))
}

/// The decisions table behind one lazily opened writer connection, like the board store's.
/// Every operation runs on the blocking pool; the event sink is called after the commit.
#[derive(Clone)]
pub(crate) struct DecisionStore {
    path: PathBuf,
    db: Arc<Mutex<Option<Connection>>>,
    sink: Arc<dyn EventSink>,
    /// Open decisions after the last commit, for `InboxChanged`.
    open: Arc<AtomicU32>,
    /// The earliest open deadline after the last commit, so idle maintenance ticks skip the
    /// database: [`DEADLINE_UNKNOWN`] until the connection has read it.
    next_deadline: Arc<AtomicU64>,
    /// Test hook: this many coming reads fail, as a transient store failure would.
    #[cfg(test)]
    pub(crate) failing_reads: Arc<AtomicU32>,
}

impl DecisionStore {
    pub(crate) fn new(path: PathBuf, sink: Arc<dyn EventSink>) -> Self {
        Self {
            path,
            db: Arc::default(),
            sink,
            open: Arc::default(),
            next_deadline: Arc::new(AtomicU64::new(DEADLINE_UNKNOWN)),
            #[cfg(test)]
            failing_reads: Arc::default(),
        }
    }

    /// `flows.sqlite3`, which the engine opens too.
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// The open count, shared with the Inbox signal.
    pub(crate) fn open_counter(&self) -> Arc<AtomicU32> {
        self.open.clone()
    }

    // ── Changes ──
    //
    // Every change first expires the open decisions whose deadline has passed, in the same
    // transaction: an overdue default answers before a late reply or withdrawal can compete.
    // Those expiries commit even when the change itself is refused, and come back in
    // `Committed::expired` for the caller to publish.

    pub(crate) async fn ask(&self, request: AskRequest, now: u64) -> Committed<Decision> {
        let ask = match validate(request, now) {
            Ok(ask) => ask,
            Err(error) => return Committed::refused(error),
        };
        self.write(now, move |tx| {
            let id = crate::storage_id::allocate(|id| {
                Ok(tx
                    .prepare_cached("SELECT EXISTS(SELECT 1 FROM decisions WHERE id=?)")?
                    .query_row([id], |r| r.get::<_, bool>(0))?)
            })?;
            let thread = ask.thread.clone().unwrap_or_else(|| format!("ask:{id}"));
            tx.prepare_cached(
                "INSERT INTO decisions (id, project, asker, run, idx, thread, title, body, about,
                     choices, comment, deadline_ms, default_choice, state, created_ms, items)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            )?
            .execute(params![
                id,
                ask.project,
                json(&ask.asker)?,
                ask.run,
                ask.idx,
                thread,
                ask.title,
                ask.body,
                json(&ask.about)?,
                json(&ask.choices)?,
                ask.comment.as_str(),
                ask.deadline_ms.map(sql_ms),
                ask.default_choice,
                DecisionState::Open.as_str(),
                sql_ms(now),
                json(&ask.items)?,
            ])?;
            let decision = folded(tx, &id)?.context("the asked decision is missing")?;
            let event = event(
                &decision,
                decision.asker.clone(),
                now,
                EventKind::DecisionAsked { decision: id },
            );
            Ok((decision, vec![event]))
        })
        .await
    }

    /// The user's answer. The first answer wins: a decision that has left the Inbox,
    /// its deadline included, refuses with [`DecisionError::Closed`].
    pub(crate) async fn answer(&self, id: &str, reply: Reply, now: u64) -> Committed<Decision> {
        let id = id.to_owned();
        self.write(now, move |tx| {
            let decision = open_decision(tx, &id)?;
            let reply = check_reply(&decision, reply)?;
            tx.prepare_cached(
                "UPDATE decisions SET state=?2, choice=?3, answer_comment=?4,
                     answered_by=?5, answered_ms=?6, answer_items=?7
                 WHERE id=?1 AND state='open'",
            )?
            .execute(params![
                id,
                DecisionState::Answered.as_str(),
                (!reply.choice.is_empty()).then_some(&reply.choice),
                reply.comment,
                AnsweredBy::Host.as_str(),
                sql_ms(now),
                json(&reply.items)?,
            ])?;
            let decision = folded(tx, &id)?.context("the answered decision is missing")?;
            let event = event(
                &decision,
                Actor::Host,
                now,
                EventKind::DecisionAnswered {
                    decision: id,
                    choice: reply.choice,
                    by: AnsweredBy::Host.as_str().to_owned(),
                },
            );
            Ok((decision, vec![event]))
        })
        .await
    }

    /// Withdraw an open decision: its asker took it back, its asker is gone, or its run
    /// was cancelled. `by` is recorded on the event; the caller has checked that it may.
    pub(crate) async fn withdraw(&self, id: &str, by: Actor, now: u64) -> Committed<Decision> {
        let id = id.to_owned();
        self.write(now, move |tx| {
            open_decision(tx, &id)?;
            let decision = withdraw_row(tx, &id)?;
            let event = withdrawn_event(&decision, by, now);
            Ok((decision, vec![event]))
        })
        .await
    }

    /// Withdraw every open decision of a run (the engine cancels it). Returns those withdrawn.
    pub(crate) async fn withdraw_for_run(
        &self,
        run: &str,
        by: Actor,
        now: u64,
    ) -> Committed<Vec<Decision>> {
        let run = run.to_owned();
        self.write(now, move |tx| {
            let ids = select_ids(
                tx,
                "SELECT id FROM decisions WHERE run=? AND state='open' ORDER BY created_ms, rowid",
                &run,
            )?;
            let mut withdrawn = Vec::with_capacity(ids.len());
            let mut events = Vec::with_capacity(ids.len());
            for id in ids {
                let decision = withdraw_row(tx, &id)?;
                events.push(withdrawn_event(&decision, by.clone(), now));
                withdrawn.push(decision);
            }
            Ok((withdrawn, events))
        })
        .await
    }

    /// Expire open decisions whose deadline has passed: the default choice is the answer,
    /// recorded as answered by the deadline at the deadline. Without a due deadline this
    /// reads only an atomic, so every maintenance tick may call it.
    pub(crate) async fn expire_due(&self, now: u64) -> Committed<()> {
        let next = self.next_deadline.load(Ordering::Acquire);
        if next != DEADLINE_UNKNOWN && next > now {
            return Committed {
                value: Ok(()),
                expired: Vec::new(),
            };
        }
        self.write(now, |_| Ok(((), Vec::new()))).await
    }

    // ── Reads ──

    /// Open decisions, newest first, each with the earlier answers of its thread.
    pub(crate) async fn open(&self) -> Result<Vec<Decision>, DecisionError> {
        self.read(|tx| {
            list(
                tx,
                "SELECT id FROM decisions WHERE state='open' ORDER BY created_ms DESC, rowid DESC",
                None,
            )
        })
        .await
    }

    /// One decision with its thread's earlier answers.
    pub(crate) async fn get(&self, id: &str) -> Result<Option<Decision>, DecisionError> {
        let id = id.to_owned();
        self.read(move |tx| folded(tx, &id)).await
    }

    /// An agent's own decisions (by stable identity), newest first: every open one and the
    /// newest closed ones.
    pub(crate) async fn asked_by_agent(
        &self,
        identity: &str,
    ) -> Result<Vec<Decision>, DecisionError> {
        let identity = identity.to_owned();
        self.read(move |tx| {
            list(
                tx,
                &format!(
                    "SELECT id FROM decisions WHERE {AGENT} AND (state='open' OR id IN
                         (SELECT id FROM decisions WHERE {AGENT} AND state!='open'
                          ORDER BY created_ms DESC, rowid DESC LIMIT {CLOSED_LIMIT}))
                     ORDER BY created_ms DESC, rowid DESC"
                ),
                Some(&identity),
            )
        })
        .await
    }

    /// The user's list, newest first: every open decision and the newest closed ones.
    pub(crate) async fn recent(&self) -> Result<Vec<Decision>, DecisionError> {
        self.read(|tx| {
            list(
                tx,
                &format!(
                    "SELECT id FROM decisions WHERE state='open' OR id IN
                         (SELECT id FROM decisions WHERE state!='open'
                          ORDER BY created_ms DESC, rowid DESC LIMIT {CLOSED_LIMIT})
                     ORDER BY created_ms DESC, rowid DESC"
                ),
                None,
            )
        })
        .await
    }

    /// One page of answered and expired decisions about cards, oldest first, after the
    /// `after` cursor (0 for the first page): what a restart replays onto their cards.
    /// Unfolded, since replay needs no thread, and at most `limit`, so a long history
    /// costs one page of rows at a time. The cursor for the next page is None at the end.
    pub(crate) async fn answered_about_cards(
        &self,
        after: i64,
        limit: u32,
    ) -> Result<(Vec<Decision>, Option<i64>), DecisionError> {
        self.read(move |tx| {
            let page: Vec<(i64, String)> = tx
                .prepare_cached(
                    "SELECT rowid, id FROM decisions
                     WHERE rowid>?1 AND state IN ('answered','expired')
                       AND EXISTS (SELECT 1 FROM json_each(about)
                                   WHERE json_extract(value, '$.kind')='card')
                     ORDER BY rowid LIMIT ?2",
                )?
                .query_map(params![after, limit], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let next = page
                .last()
                .map(|(rowid, _)| *rowid)
                .filter(|_| page.len() >= usize::try_from(limit).unwrap_or(usize::MAX));
            let decisions = page
                .iter()
                .filter_map(|(_, id)| one(tx, id).transpose())
                .collect::<Result<_, _>>()?;
            Ok((decisions, next))
        })
        .await
    }

    /// A run's project and flow name, for `run:ID` references.
    pub(crate) async fn run_flow(
        &self,
        run: &str,
    ) -> Result<Option<(String, String)>, DecisionError> {
        let run = run.to_owned();
        self.read(move |tx| {
            Ok(tx
                .prepare_cached("SELECT project, flow FROM runs WHERE id=?")?
                .query_row([&run], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?)
        })
        .await
    }

    // ── Connection ──

    async fn read<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T, DecisionError> + Send + 'static,
    ) -> Result<T, DecisionError> {
        #[cfg(test)]
        if self
            .failing_reads
            .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                left.checked_sub(1)
            })
            .is_ok()
        {
            return Err(DecisionError::Internal(anyhow::anyhow!(
                "injected read failure"
            )));
        }
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut slot = connection(&store.db);
            let db = store.connected(&mut slot)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
            let value = operation(&tx)?;
            tx.commit()?;
            Ok(value)
        })
        .await
        .map_err(|error| DecisionError::Internal(error.into()))?
    }

    /// A write transaction: due expiries, then `operation`. A refusal (anything but
    /// `Internal`) keeps the expiries, which commit with it; an internal failure rolls
    /// everything back. The caches are computed inside the transaction and stored after
    /// the commit, so nothing after the commit can fail: event sink failures are logged,
    /// since events are facts readers recover from by re-reading state.
    async fn write<T: Send + 'static>(
        &self,
        now: u64,
        operation: impl FnOnce(&Transaction<'_>) -> Result<(T, Vec<NewEvent>), DecisionError>
        + Send
        + 'static,
    ) -> Committed<T> {
        let store = self.clone();
        let written = tokio::task::spawn_blocking(move || {
            let mut slot = connection(&store.db);
            let db = store.connected(&mut slot)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (expired, mut events) = expire_rows(&tx, now)?;
            let value = match operation(&tx) {
                Ok((value, more)) => {
                    events.extend(more);
                    Ok(value)
                }
                Err(DecisionError::Internal(error)) => return Err(DecisionError::Internal(error)),
                Err(refused) => Err(refused),
            };
            let caches = Caches::read(&tx)?;
            tx.commit()?;
            caches.store(&store);
            for event in events {
                if let Err(error) = store.sink.append(event) {
                    tracing::warn!("appending a decision event: {error:#}");
                }
            }
            Ok(Committed { value, expired })
        })
        .await;
        match written {
            Ok(Ok(committed)) => committed,
            Ok(Err(error)) => Committed::refused(error),
            Err(error) => Committed::refused(DecisionError::Internal(error.into())),
        }
    }

    /// The open connection, opening it (and reading the caches) on first use.
    fn connected<'c>(
        &self,
        slot: &'c mut Option<Connection>,
    ) -> Result<&'c mut Connection, DecisionError> {
        if let Some(db) = slot {
            return Ok(db);
        }
        let mut db = super::store::open(&self.path)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let caches = Caches::read(&tx)?;
        tx.commit()?;
        caches.store(self);
        Ok(slot.insert(db))
    }
}

/// The open count and earliest open deadline as a transaction sees them.
struct Caches {
    open: u32,
    deadline: Option<i64>,
}

impl Caches {
    fn read(tx: &Transaction<'_>) -> rusqlite::Result<Self> {
        tx.prepare_cached("SELECT count(*), min(deadline_ms) FROM decisions WHERE state='open'")?
            .query_row([], |r| {
                Ok(Self {
                    open: r.get(0)?,
                    deadline: r.get(1)?,
                })
            })
    }

    fn store(&self, store: &DecisionStore) {
        store.open.store(self.open, Ordering::Release);
        store.next_deadline.store(
            self.deadline.map_or(NO_DEADLINE, ms_from_sql),
            Ordering::Release,
        );
    }
}

/// What a write committed: its own result, and the decisions it expired first.
#[derive(Debug)]
pub(crate) struct Committed<T> {
    pub(crate) value: Result<T, DecisionError>,
    /// Open decisions found past their deadline and expired in the same transaction.
    pub(crate) expired: Vec<Decision>,
}

impl<T> Committed<T> {
    fn refused(error: DecisionError) -> Self {
        Self {
            value: Err(error),
            expired: Vec::new(),
        }
    }
}

/// Expire the open decisions due at `now`, with their events.
fn expire_rows(
    tx: &Transaction<'_>,
    now: u64,
) -> Result<(Vec<Decision>, Vec<NewEvent>), DecisionError> {
    let due: Vec<(String, i64, Option<String>, String)> = tx
        .prepare_cached(
            "SELECT id, deadline_ms, default_choice, items FROM decisions
             WHERE state='open' AND deadline_ms IS NOT NULL AND deadline_ms<=?
             ORDER BY deadline_ms, rowid",
        )?
        .query_map([sql_ms(now)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut expired = Vec::with_capacity(due.len());
    let mut events = Vec::with_capacity(due.len());
    for (id, deadline, default, items) in due {
        // The default answer ticks each item as asked and writes nothing on it.
        let items = default
            .as_ref()
            .map(|_| default_items(&id, &items))
            .transpose()?;
        tx.prepare_cached(
            "UPDATE decisions SET state=?2, choice=?3, answer_comment='',
                 answered_by=?4, answered_ms=?5, answer_items=?6
             WHERE id=?1 AND state='open'",
        )?
        .execute(params![
            id,
            DecisionState::Expired.as_str(),
            default,
            AnsweredBy::Deadline.as_str(),
            deadline,
            items,
        ])?;
        let decision = folded(tx, &id)?.context("the expired decision is missing")?;
        let kind = match default {
            Some(choice) => EventKind::DecisionAnswered {
                decision: id,
                choice,
                by: AnsweredBy::Deadline.as_str().to_owned(),
            },
            // A run's ask without a default: nothing answered it, its question is over.
            None => EventKind::DecisionWithdrawn { decision: id },
        };
        events.push(event(&decision, Actor::Daemon, now, kind));
        expired.push(decision);
    }
    Ok((expired, events))
}

/// A stored `items` column as its default answer, encoded for `answer_items`.
fn default_items(id: &str, items: &str) -> anyhow::Result<String> {
    let items: Vec<DecisionItem> =
        serde_json::from_str(items).with_context(|| format!("decision {id} items"))?;
    json(
        &items
            .iter()
            .map(DecisionItem::default_answer)
            .collect::<Vec<_>>(),
    )
}

/// A connection slot. A panic mid-transaction drops the connection; the next call reopens it.
fn connection(slot: &Mutex<Option<Connection>>) -> MutexGuard<'_, Option<Connection>> {
    slot.lock().unwrap_or_else(|poisoned| {
        let mut slot = poisoned.into_inner();
        *slot = None;
        slot
    })
}

// ── Validation ──

/// Trimmed, checked and filled: what the insert writes.
fn validate(mut ask: AskRequest, now: u64) -> Result<AskRequest, DecisionError> {
    if ask.project.trim().is_empty() {
        return invalid("A decision needs a project.");
    }
    ask.title = trimmed(std::mem::take(&mut ask.title));
    if ask.title.is_empty() {
        ask.body
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
            .trim_start_matches('#')
            .trim()
            .clone_into(&mut ask.title);
    }
    if ask.title.is_empty() {
        return invalid("A decision needs a title or a body.");
    }
    if ask.title.chars().count() > MAX_TITLE_CHARS {
        ask.title = ask.title.chars().take(MAX_TITLE_CHARS - 1).collect();
        ask.title.push('…');
    }
    if ask.body.len() > MAX_BODY_BYTES {
        return invalid(format!("The body is over {MAX_BODY_BYTES} bytes."));
    }
    if ask.about.len() > MAX_ABOUT {
        return invalid(format!("A decision is about at most {MAX_ABOUT} things."));
    }
    if ask.choices.len() > MAX_CHOICES {
        return invalid(format!("A decision has at most {MAX_CHOICES} choices."));
    }
    let mut keys = std::collections::HashSet::new();
    for choice in &mut ask.choices {
        choice.key = trimmed(std::mem::take(&mut choice.key));
        choice.label = trimmed(std::mem::take(&mut choice.label));
        if choice.key.is_empty() {
            return invalid("A choice needs a key.");
        }
        if !keys.insert(choice.key.clone()) {
            return invalid(format!("The choice `{}` is given twice.", choice.key));
        }
        if choice.label.is_empty() {
            choice.label.clone_from(&choice.key);
        }
    }
    validate_items(&mut ask.items)?;
    if ask.choices.is_empty() {
        if ask.comment == CommentRule::None {
            return invalid(
                "An open question (no choices) needs comment `optional` or `required`.",
            );
        }
    } else if ask.comment != CommentRule::None {
        return invalid("With choices, each choice carries its own comment rule.");
    }
    ask.default_choice = ask
        .default_choice
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty());
    match (ask.deadline_ms, &ask.default_choice) {
        (None, None) => {}
        // A run's ask without a default times out at its deadline: the decision carries it so
        // answering and expiring are one transition, decided by stored times.
        (Some(deadline), None) if matches!(ask.asker, Actor::Run { .. }) => {
            if deadline <= now {
                return invalid("The deadline has already passed.");
            }
        }
        (Some(_), None) => return invalid("A deadline needs a default choice."),
        (None, Some(_)) => return invalid("A default choice needs a deadline."),
        (Some(deadline), Some(default)) => {
            if !keys.contains(default) {
                return invalid(format!(
                    "The default `{default}` is not one of the choices."
                ));
            }
            if deadline <= now {
                return invalid("The deadline has already passed.");
            }
        }
    }
    if ask.run.is_some() != matches!(ask.asker, Actor::Run { .. }) {
        return invalid("Only a run's decision names a run.");
    }
    ask.thread = ask
        .thread
        .map(|thread| thread.trim().to_owned())
        .filter(|thread| !thread.is_empty());
    Ok(ask)
}

/// Items trimmed, keyed uniquely and within their limits; an empty label takes the key.
pub(crate) fn validate_items(items: &mut [DecisionItem]) -> Result<(), DecisionError> {
    if items.len() > MAX_ITEMS {
        return invalid(format!("A decision has at most {MAX_ITEMS} items."));
    }
    let mut keys = std::collections::HashSet::new();
    for item in items {
        item.key = trimmed(std::mem::take(&mut item.key));
        item.label = trimmed(std::mem::take(&mut item.label));
        item.description = trimmed(std::mem::take(&mut item.description));
        if item.key.is_empty() {
            return invalid("An item needs a key.");
        }
        if !keys.insert(item.key.clone()) {
            return invalid(format!("The item `{}` is given twice.", item.key));
        }
        if item.label.is_empty() {
            item.label.clone_from(&item.key);
        }
        if item.label.chars().count() > MAX_ITEM_LABEL_CHARS {
            return invalid(format!(
                "The label of item `{}` is over {MAX_ITEM_LABEL_CHARS} characters.",
                item.key
            ));
        }
        if item.description.chars().count() > MAX_ITEM_DESCRIPTION_CHARS {
            return invalid(format!(
                "The description of item `{}` is over {MAX_ITEM_DESCRIPTION_CHARS} characters.",
                item.key
            ));
        }
    }
    Ok(())
}

/// Every item of the decision answered, in the asked order: the reply's rows checked against
/// the items' input rules, the rows it leaves out at their defaults.
fn reply_items(
    decision: &Decision,
    given: Vec<DecisionItemAnswer>,
) -> Result<Vec<DecisionItemAnswer>, DecisionError> {
    let mut answers: Vec<Option<DecisionItemAnswer>> = vec![None; decision.items.len()];
    for mut answer in given {
        answer.key = trimmed(std::mem::take(&mut answer.key));
        answer.text = trimmed(std::mem::take(&mut answer.text));
        let Some(index) = decision
            .items
            .iter()
            .position(|item| item.key == answer.key)
        else {
            return invalid(if decision.items.is_empty() {
                format!("This decision has no items; `{}` is not one.", answer.key)
            } else {
                format!("`{}` is not an item of this decision.", answer.key)
            });
        };
        let Some(slot @ None) = answers.get_mut(index) else {
            return invalid(format!("The item `{}` is answered twice.", answer.key));
        };
        *slot = Some(answer);
    }
    decision
        .items
        .iter()
        .zip(answers)
        .map(|(item, answer)| {
            let answer = answer.unwrap_or_else(|| item.default_answer());
            if answer.text.len() > MAX_ITEM_TEXT_BYTES {
                return invalid(format!(
                    "The text of item `{}` is over {MAX_ITEM_TEXT_BYTES} bytes.",
                    item.key
                ));
            }
            match item.input {
                CommentRule::None if !answer.text.is_empty() => {
                    invalid(format!("The item `{}` takes no text.", item.key))
                }
                CommentRule::Required if answer.checked && answer.text.is_empty() => {
                    invalid(format!("The item `{}` needs text when checked.", item.key))
                }
                _ => Ok(answer),
            }
        })
        .collect()
}

/// The reply checked against the decision's choices, comment rules and items.
fn check_reply(decision: &Decision, mut reply: Reply) -> Result<Reply, DecisionError> {
    reply.items = reply_items(decision, std::mem::take(&mut reply.items))?;
    reply.choice = trimmed(std::mem::take(&mut reply.choice));
    reply.comment = trimmed(std::mem::take(&mut reply.comment));
    let rule = if decision.choices.is_empty() {
        if !reply.choice.is_empty() {
            return invalid("This is an open question: answer with a comment, not a choice.");
        }
        decision.comment
    } else {
        let Some(choice) = decision
            .choices
            .iter()
            .find(|choice| choice.key == reply.choice)
        else {
            let keys: Vec<&str> = decision.choices.iter().map(|c| c.key.as_str()).collect();
            return invalid(format!(
                "`{}` is not a choice; choose one of: {}.",
                reply.choice,
                keys.join(", ")
            ));
        };
        choice.comment
    };
    if reply.comment.len() > MAX_COMMENT_BYTES {
        return invalid(format!("The comment is over {MAX_COMMENT_BYTES} bytes."));
    }
    match rule {
        CommentRule::Required if reply.comment.is_empty() => {
            invalid("This answer needs a comment.")
        }
        CommentRule::None if !reply.comment.is_empty() => invalid("This choice takes no comment."),
        _ => Ok(reply),
    }
}

// ── Rows ──

const COLUMNS: &str = "id, project, asker, run, idx, thread, title, body, about, choices, comment,
    deadline_ms, default_choice, state, choice, answer_comment, answered_by, answered_ms,
    created_ms, items, answer_items";

/// A row before its JSON and text columns are decoded.
struct Row {
    id: String,
    project: String,
    asker: String,
    run: Option<String>,
    idx: Option<i64>,
    thread: String,
    title: String,
    body: String,
    about: String,
    choices: String,
    comment: String,
    deadline_ms: Option<i64>,
    default_choice: Option<String>,
    state: String,
    choice: Option<String>,
    answer_comment: Option<String>,
    answered_by: Option<String>,
    answered_ms: Option<i64>,
    created_ms: i64,
    items: String,
    answer_items: Option<String>,
}

impl Row {
    fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            project: r.get(1)?,
            asker: r.get(2)?,
            run: r.get(3)?,
            idx: r.get(4)?,
            thread: r.get(5)?,
            title: r.get(6)?,
            body: r.get(7)?,
            about: r.get(8)?,
            choices: r.get(9)?,
            comment: r.get(10)?,
            deadline_ms: r.get(11)?,
            default_choice: r.get(12)?,
            state: r.get(13)?,
            choice: r.get(14)?,
            answer_comment: r.get(15)?,
            answered_by: r.get(16)?,
            answered_ms: r.get(17)?,
            created_ms: r.get(18)?,
            items: r.get(19)?,
            answer_items: r.get(20)?,
        })
    }

    fn decode(self) -> anyhow::Result<Decision> {
        let id = self.id;
        let state = DecisionState::parse(&self.state)
            .with_context(|| format!("decision {id} has state `{}`", self.state))?;
        let items: Vec<DecisionItem> =
            serde_json::from_str(&self.items).with_context(|| format!("decision {id} items"))?;
        // An answer recorded before decisions had items has none; any row then has its default.
        let answer_items = match &self.answer_items {
            Some(text) => serde_json::from_str(text)
                .with_context(|| format!("decision {id} answered items"))?,
            None => items.iter().map(DecisionItem::default_answer).collect(),
        };
        let answer = match (
            self.answered_by.as_deref().and_then(AnsweredBy::parse),
            self.answered_ms,
        ) {
            // An expiry without a default (a run's ask that timed out) answered nothing.
            (Some(by), Some(at_ms))
                if state == DecisionState::Answered
                    || (state == DecisionState::Expired && self.choice.is_some()) =>
            {
                Some(AnswerRecord {
                    choice: self.choice.unwrap_or_default(),
                    comment: self.answer_comment.unwrap_or_default(),
                    items: answer_items,
                    by,
                    at_ms: ms_from_sql(at_ms),
                })
            }
            _ => None,
        };
        Ok(Decision {
            asker: serde_json::from_str(&self.asker)
                .with_context(|| format!("decision {id} asker"))?,
            about: serde_json::from_str(&self.about)
                .with_context(|| format!("decision {id} references"))?,
            choices: serde_json::from_str(&self.choices)
                .with_context(|| format!("decision {id} choices"))?,
            comment: CommentRule::parse(&self.comment).unwrap_or(CommentRule::None),
            items,
            id,
            project: self.project,
            run: self.run,
            idx: self.idx,
            thread: self.thread,
            title: self.title,
            body: self.body,
            deadline_ms: self.deadline_ms.map(ms_from_sql),
            default_choice: self.default_choice,
            state,
            answer,
            created_ms: ms_from_sql(self.created_ms),
            earlier: Vec::new(),
        })
    }
}

/// The text without surrounding whitespace, reusing its buffer when there is none.
fn trimmed(text: String) -> String {
    match text.trim() {
        trim if trim.len() == text.len() => text,
        trim => trim.to_owned(),
    }
}

/// Milliseconds as SQLite integers hold them.
fn sql_ms(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

fn ms_from_sql(ms: i64) -> u64 {
    u64::try_from(ms).unwrap_or_default()
}

fn json(value: &impl Serialize) -> anyhow::Result<String> {
    serde_json::to_string(value).context("encoding a decision column")
}

fn one(tx: &Transaction<'_>, id: &str) -> Result<Option<Decision>, DecisionError> {
    let row = tx
        .prepare_cached(&format!("SELECT {COLUMNS} FROM decisions WHERE id=?"))?
        .query_row([id], Row::read)
        .optional()?;
    Ok(row.map(Row::decode).transpose()?)
}

/// The decision with `earlier`: the answered or expired asks of its thread before it.
fn folded(tx: &Transaction<'_>, id: &str) -> Result<Option<Decision>, DecisionError> {
    let Some(mut decision) = one(tx, id)? else {
        return Ok(None);
    };
    decision.earlier = tx
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM decisions
             WHERE thread=?1 AND id!=?2 AND state IN ('answered', 'expired')
               AND (created_ms, rowid) < (SELECT created_ms, rowid FROM decisions WHERE id=?2)
             ORDER BY created_ms, rowid"
        ))?
        .query_map(params![decision.thread, decision.id], Row::read)?
        .map(|row| Ok(row?.decode()?))
        .collect::<Result<_, DecisionError>>()?;
    Ok(Some(decision))
}

fn select_ids(tx: &Transaction<'_>, sql: &str, value: &str) -> Result<Vec<String>, DecisionError> {
    Ok(tx
        .prepare_cached(sql)?
        .query_map([value], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// The decisions `sql` selects (by ID), folded.
fn list(
    tx: &Transaction<'_>,
    sql: &str,
    value: Option<&str>,
) -> Result<Vec<Decision>, DecisionError> {
    let mut statement = tx.prepare_cached(sql)?;
    let ids: Vec<String> = match value {
        Some(value) => statement
            .query_map([value], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?,
        None => statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?,
    };
    ids.iter()
        .filter_map(|id| folded(tx, id).transpose())
        .collect()
}

/// The decision, which must still be open.
fn open_decision(tx: &Transaction<'_>, id: &str) -> Result<Decision, DecisionError> {
    let decision = one(tx, id)?.ok_or(DecisionError::NotFound)?;
    if decision.state != DecisionState::Open {
        return Err(DecisionError::Closed(decision.state));
    }
    Ok(decision)
}

fn withdraw_row(tx: &Transaction<'_>, id: &str) -> Result<Decision, DecisionError> {
    tx.prepare_cached("UPDATE decisions SET state=?2 WHERE id=?1 AND state='open'")?
        .execute(params![id, DecisionState::Withdrawn.as_str()])?;
    Ok(folded(tx, id)?.context("the withdrawn decision is missing")?)
}

// ── Events ──

/// A decision event. A run acting is the event's cause, for cascade guards.
fn event(decision: &Decision, actor: Actor, now: u64, kind: EventKind) -> NewEvent {
    let cause = match &actor {
        Actor::Run { flow, run } => Some(Cause {
            run: run.clone(),
            flow: flow.clone(),
        }),
        _ => None,
    };
    NewEvent {
        project: decision.project.clone(),
        actor,
        cause,
        at_ms: now,
        kind,
    }
}

fn withdrawn_event(decision: &Decision, by: Actor, now: u64) -> NewEvent {
    event(
        decision,
        by,
        now,
        EventKind::DecisionWithdrawn {
            decision: decision.id.clone(),
        },
    )
}

#[cfg(test)]
#[path = "decisions_tests.rs"]
mod tests;
