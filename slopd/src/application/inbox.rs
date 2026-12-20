//! The Inbox: open decisions and alerts (pending notifications of the alert kinds), and the
//! coordination around each decision change.
//!
//! `flows::decisions` owns the decisions themselves; `notifications` owns alerts and the
//! decision notice; boards record answers on cards. A change runs in stages: commit in the
//! decision store, raise or resolve the notice, record the answer on linked cards (a failure
//! there leaves the answer standing), then publish `InboxChanged` through [`InboxSignal`].
//! Reads are conditional on the signal's revision. The API handlers, the maintenance tick
//! and the flow engine (`ask.host`, run cancellation) all come through [`Inbox`].

use super::notifications::{NotificationDraft, NotificationKind, NotificationView};
use super::{Application, Event, EventPublisher};
use crate::clock::unix_ms;
use crate::flows::decisions::{
    AnsweredBy, AskRequest, Decision, DecisionError, RefKind, Reference, Reply,
};
use crate::flows::events::Actor;
use crate::flows::store::DecisionState;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Longest answer comment quoted in a card's activity.
const ACTIVITY_COMMENT_CHARS: usize = 500;
/// Longest task line used as a reference label.
const LABEL_CHARS: usize = 80;

/// The Inbox revision and its push. Every committed decision change and every change to the
/// pending notifications bumps the generation, then emits `InboxChanged` with the open count
/// the decision store last committed. The epoch is random per daemon start, so a revision
/// never matches across restarts.
pub(crate) struct InboxSignal {
    events: EventPublisher,
    epoch: String,
    generation: AtomicU64,
    open: Arc<AtomicU32>,
}

impl InboxSignal {
    pub(crate) fn new(events: EventPublisher, open: Arc<AtomicU32>) -> Self {
        Self {
            events,
            epoch: format!("{:016x}", rand::random::<u64>()),
            generation: AtomicU64::new(0),
            open,
        }
    }

    /// Read it before the content it labels: a change in between then only costs the
    /// reader one more full read.
    pub(crate) fn revision(&self) -> String {
        format!("{}-{}", self.epoch, self.generation.load(Ordering::Acquire))
    }

    pub(crate) fn changed(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.events.emit(Event::InboxChanged {
            open_decisions: self.open.load(Ordering::Acquire),
        });
    }
}

/// An Inbox read: `content` is None when the reader's revision is current.
pub(crate) struct InboxView {
    pub(crate) revision: String,
    pub(crate) content: Option<InboxContent>,
}

pub(crate) struct InboxContent {
    /// Open decisions, newest first, each folded with its thread's earlier answers.
    pub(crate) decisions: Vec<Decision>,
    /// Pending alerts, newest first.
    pub(crate) alerts: Vec<NotificationView>,
}

/// Who a reference check is for: agents may name only tasks they take part in.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Viewer<'a> {
    /// The user or a flow run.
    Any,
    /// An agent's stable identity.
    Agent(&'a str),
}

/// Decision operations with their notice, card and push effects. Borrowed from the
/// application per call, like `Workers`.
pub(crate) struct Inbox<'a> {
    app: &'a Application,
}

impl<'a> Inbox<'a> {
    pub(crate) fn new(app: &'a Application) -> Self {
        Self { app }
    }

    fn store(&self) -> &crate::flows::decisions::DecisionStore {
        &self.app.services.decisions
    }

    // ── Reads ──

    pub(crate) async fn read(&self, since: Option<&str>) -> Result<InboxView, DecisionError> {
        let revision = self.app.services.inbox.revision();
        if since == Some(revision.as_str()) {
            return Ok(InboxView {
                revision,
                content: None,
            });
        }
        let decisions = self.store().open().await?;
        let mut alerts: Vec<NotificationView> = self
            .app
            .services
            .notifications
            .pending()
            .into_iter()
            .filter(|view| view.kind.is_alert())
            .collect();
        alerts.reverse();
        Ok(InboxView {
            revision,
            content: Some(InboxContent { decisions, alerts }),
        })
    }

    // ── Changes ──

    /// Ask the user. References are checked and labelled first; the notice follows the
    /// commit.
    pub(crate) async fn ask(
        &self,
        mut request: AskRequest,
        viewer: Viewer<'_>,
    ) -> Result<Decision, DecisionError> {
        self.check_project(&request.project).await?;
        request.about = self
            .label_references(&request.project, request.about, viewer)
            .await?;
        let decision = self.store().ask(request, unix_ms()).await?;
        self.raise_notice(&decision).await;
        self.app.services.inbox.changed();
        Ok(decision)
    }

    /// The user's answer; the first one wins.
    pub(crate) async fn answer(&self, id: &str, reply: Reply) -> Result<Decision, DecisionError> {
        let decision = self.store().answer(id, reply, unix_ms()).await?;
        self.left_inbox(&decision).await;
        Ok(decision)
    }

    /// Withdraw an open decision. The caller has checked that `by` may.
    pub(crate) async fn withdraw(&self, id: &str, by: Actor) -> Result<Decision, DecisionError> {
        let decision = self.store().withdraw(id, by, unix_ms()).await?;
        self.left_inbox(&decision).await;
        Ok(decision)
    }

    /// Withdraw a cancelled run's open decisions.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the flow engine (SW-690 M2) calls it when it cancels a run"
        )
    )]
    pub(crate) async fn withdraw_for_run(
        &self,
        run: &str,
        by: Actor,
    ) -> Result<Vec<Decision>, DecisionError> {
        let withdrawn = self.store().withdraw_for_run(run, by, unix_ms()).await?;
        for decision in &withdrawn {
            self.left_inbox(decision).await;
        }
        Ok(withdrawn)
    }

    /// Expire decisions past their deadline; cheap when none is due.
    pub(crate) async fn expire_due(&self, now: u64) -> Result<Vec<Decision>, DecisionError> {
        let expired = self.store().expire_due(now).await?;
        for decision in &expired {
            self.left_inbox(decision).await;
        }
        Ok(expired)
    }

    /// Failed-task alerts whose task was reopened or removed. Reads only in-memory task
    /// state, and nothing when no such alert is pending.
    pub(crate) async fn resolve_task_alerts(&self) {
        let notifications = &self.app.services.notifications;
        let ids = notifications.failed_task_alerts();
        if ids.is_empty() {
            return;
        }
        let mut failed = std::collections::HashSet::new();
        for id in ids {
            match self.app.sessions.task_store().task_any_async(&id).await {
                Ok(Some(task)) if task.status == crate::tasks::Status::Failed => {
                    failed.insert(id);
                }
                Ok(_) => {}
                // Unknown is not cleared: only a known change resolves an alert.
                Err(error) => {
                    tracing::warn!("reading task {id} for its alert: {error:#}");
                    failed.insert(id);
                }
            }
        }
        notifications.resolve_tasks(|id| failed.contains(id));
    }

    // ── Effects ──

    async fn raise_notice(&self, decision: &Decision) {
        let settings = self
            .app
            .config_authority
            .read_config()
            .await
            .daemon
            .notifications
            .clone();
        let session = match &decision.asker {
            Actor::Agent { name, .. } => name.clone(),
            _ => String::new(),
        };
        self.app.services.notifications.raise(
            &settings,
            NotificationDraft {
                kind: NotificationKind::Decision,
                session,
                title: format!("{} asks: {}", decision.asker.label(), decision.title),
                body: first_line(&decision.body, 160),
                task_id: String::new(),
                decision: Some(decision.id.clone()),
            },
        );
    }

    /// The decision is no longer open: its notice goes, an answer is recorded on the cards
    /// it is about, and the Inbox changed.
    async fn left_inbox(&self, decision: &Decision) {
        self.app
            .services
            .notifications
            .resolve_decision(&decision.id);
        if let Some((author, text)) = activity(decision) {
            self.record_on_cards(decision, author, text).await;
        }
        self.app.services.inbox.changed();
    }

    async fn record_on_cards(&self, decision: &Decision, author: String, text: String) {
        let cards: Vec<String> = decision
            .about
            .iter()
            .filter(|reference| reference.kind == RefKind::Card)
            .map(|reference| reference.id.clone())
            .collect();
        if cards.is_empty() {
            return;
        }
        let projects = super::boards::identities(&*self.app.config_authority.read_config().await);
        if let Err(error) = self
            .app
            .services
            .boards
            .record_decision(projects, decision.project.clone(), cards, author, text)
            .await
        {
            tracing::warn!("recording decision {} on its cards: {error:#}", decision.id);
        }
    }

    // ── References ──

    async fn check_project(&self, project: &str) -> Result<(), DecisionError> {
        let known = self
            .app
            .config_authority
            .read_config()
            .await
            .projects
            .iter()
            .any(|cfg| cfg.id == project);
        if known {
            Ok(())
        } else {
            Err(DecisionError::Invalid(format!(
                "Unknown project `{project}`."
            )))
        }
    }

    /// Check each reference against the decision's project and give it its label: the
    /// worktree's name, the card's title, the task's first line, the run's identity.
    pub(crate) async fn label_references(
        &self,
        project: &str,
        references: Vec<Reference>,
        viewer: Viewer<'_>,
    ) -> Result<Vec<Reference>, DecisionError> {
        let cards: Vec<String> = references
            .iter()
            .filter(|reference| reference.kind == RefKind::Card)
            .map(|reference| reference.id.clone())
            .collect();
        let mut found_cards = if cards.is_empty() {
            Vec::new()
        } else {
            let projects =
                super::boards::identities(&*self.app.config_authority.read_config().await);
            self.app
                .services
                .boards
                .decision_cards(projects, project.to_owned(), cards)
                .await?
        }
        .into_iter();
        let mut labelled = Vec::with_capacity(references.len());
        for mut reference in references {
            let missing = || {
                DecisionError::Invalid(format!(
                    "No {} `{}` in this project.",
                    reference.kind.as_str(),
                    reference.id
                ))
            };
            match reference.kind {
                RefKind::Card => {
                    let card = found_cards.next().flatten().ok_or_else(missing)?;
                    reference.id = card.key;
                    reference.label = card.title;
                }
                RefKind::Worktree => {
                    let records = self.app.workspace.configuration.records.worktrees();
                    let tree = records
                        .worktrees
                        .into_iter()
                        .find(|tree| {
                            tree.project_id == project
                                && (tree.id == reference.id || tree.name == reference.id)
                        })
                        .ok_or_else(missing)?;
                    reference.id = tree.id;
                    reference.label = tree.name;
                }
                RefKind::Task => {
                    let tasks = self.app.sessions.task_store();
                    let task = match viewer {
                        Viewer::Any => tasks.task_any_async(&reference.id).await?,
                        Viewer::Agent(identity) => {
                            tasks.task_for_async(identity, &reference.id).await?
                        }
                    }
                    .ok_or_else(missing)?;
                    reference.label = first_line(&task.body, LABEL_CHARS);
                }
                RefKind::Run => {
                    let (_, flow) = self
                        .store()
                        .run_flow(&reference.id)
                        .await?
                        .filter(|(run_project, _)| run_project == project)
                        .ok_or_else(missing)?;
                    reference.label = Actor::Run {
                        flow,
                        run: reference.id.clone(),
                    }
                    .label();
                }
            }
            labelled.push(reference);
        }
        Ok(labelled)
    }
}

/// What an answer leaves on the decision's cards: author and text. Withdrawn decisions
/// leave nothing.
fn activity(decision: &Decision) -> Option<(String, String)> {
    let answer = decision.answer.as_ref()?;
    let title = &decision.title;
    let label = decision.choice_label(&answer.choice);
    let comment = first_line(&answer.comment, ACTIVITY_COMMENT_CHARS);
    match (decision.state, answer.by) {
        (DecisionState::Expired, _) | (_, AnsweredBy::Deadline) => Some((
            Actor::Daemon.label(),
            format!("Decision “{title}” expired; the default answered: {label}"),
        )),
        (_, AnsweredBy::Host) => {
            let text = match (label.is_empty(), comment.is_empty()) {
                (true, _) => format!("Answered “{title}”: {comment}"),
                (false, true) => format!("Answered “{title}”: {label}"),
                (false, false) => format!("Answered “{title}”: {label} ({comment})"),
            };
            Some((Actor::Host.label(), text))
        }
    }
}

/// The first non-empty line, cut to `limit` characters.
fn first_line(text: &str, limit: usize) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    if line.chars().count() <= limit {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(limit.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
#[path = "inbox_tests.rs"]
mod tests;
