//! The Inbox: open decisions and alerts (pending notifications of the alert kinds), and the
//! coordination around each decision change.
//!
//! `flows::decisions` owns the decisions themselves; `notifications` owns alerts and the
//! decision notice; boards record answers on cards. A change runs in stages: commit in the
//! decision store, raise or resolve the notices (for the change and for any decision the
//! same transaction expired), record answers on linked cards (a failure there leaves the
//! answer standing), then publish `InboxChanged` through [`InboxSignal`]. Each change runs
//! as an owned task under [`InboxRuntime`]'s change lock, so a dropped request cannot skip
//! its effects and two changes cannot interleave theirs. Reads are conditional on the
//! signal's revision. The API handlers, the maintenance tick and the flow engine
//! (`ask.host`, run cancellation) all come through [`Inbox`].

use super::boards::DecisionActivity;
use super::notifications::{NotificationDraft, NotificationKind, NotificationView, asks};
use super::{Application, Event, EventPublisher};
use crate::clock::unix_ms;
use crate::flows::decisions::{
    AnsweredBy, AskRequest, Committed, Decision, DecisionError, MAX_ABOUT, RefKind, Reference,
    Reply,
};
use crate::flows::events::Actor;
use crate::flows::store::DecisionState;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Longest answer comment quoted in a card's activity.
const ACTIVITY_COMMENT_CHARS: usize = 500;
/// Longest task line used as a reference label.
const LABEL_CHARS: usize = 80;
/// Answers replayed onto cards per store read and board transaction.
const REPLAY_PAGE: u32 = 100;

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

/// Agent identities that went away for good. Sessions count a departure when they forget a
/// session; the maintenance tick then withdraws questions whose asker no longer exists.
#[derive(Default)]
pub(crate) struct Departures(AtomicU64);

impl Departures {
    pub(crate) fn mark(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn count(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
}

/// What the last successful asker check saw. A check is due when any part moved: a
/// session was forgotten, the configuration changed, or an agent's ask committed since
/// (its asker may have departed while the ask waited, after a check had already run).
struct AskerCheckpoint {
    departures: u64,
    agent_asks: u64,
    config: Arc<crate::config::Config>,
}

impl AskerCheckpoint {
    fn same(&self, other: &Self) -> bool {
        self.departures == other.departures
            && self.agent_asks == other.agent_asks
            && Arc::ptr_eq(&self.config, &other.config)
    }
}

/// Daemon-lifetime Inbox state beside the decision store.
pub(crate) struct InboxRuntime {
    pub(crate) signal: Arc<InboxSignal>,
    pub(crate) departures: Arc<Departures>,
    /// Held from a change's commit through its effects.
    changes: Arc<tokio::sync::Mutex<()>>,
    /// Persisted notices were reconciled with the store; ticks retry until they are.
    reconciled: AtomicBool,
    /// Agent asks committed, counted after each commit for the asker check.
    agent_asks: AtomicU64,
    /// The last successful asker check; None before the first. A failed check leaves it,
    /// so the next tick retries.
    askers_seen: Mutex<Option<AskerCheckpoint>>,
    /// Test hook: a committed ask waits here before its effects.
    #[cfg(test)]
    pub(crate) ask_pause: crate::test_support::Pause,
    /// Test hook: reconciliation waits here after reading a page of answers to replay.
    #[cfg(test)]
    pub(crate) replay_pause: crate::test_support::Pause,
}

impl InboxRuntime {
    pub(crate) fn new(signal: Arc<InboxSignal>) -> Self {
        Self {
            signal,
            departures: Arc::default(),
            changes: Arc::default(),
            reconciled: AtomicBool::new(false),
            agent_asks: AtomicU64::new(0),
            askers_seen: Mutex::new(None),
            #[cfg(test)]
            ask_pause: Mutex::new(None),
            #[cfg(test)]
            replay_pause: Mutex::new(None),
        }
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

/// Who a reference check is for. Agents may name only tasks they take part in and cards
/// on boards they may read, as the board routes decide; anything else answers as missing.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Viewer<'a> {
    /// The user or a flow run.
    Any,
    Agent {
        /// The agent's stable identity.
        identity: &'a str,
        permissions: &'a crate::config::AgentPermissions,
        /// The agent's own project ID, which its own-board permission names.
        project: &'a str,
    },
}

impl Viewer<'_> {
    /// Whether the viewer may read cards on `board` (a project ID): board access of at
    /// least Read and the board shown to it, the board routes' `agent_scope` checks.
    fn reads_board(&self, board: &str) -> bool {
        match self {
            Viewer::Any => true,
            Viewer::Agent {
                permissions,
                project,
                ..
            } => {
                permissions.board_access >= crate::config::BoardAccess::Read
                    && permissions.sees_board(board, Some(project))
            }
        }
    }

    /// Whether the viewer may read the flows and runs of `project` (an ID): the flow and
    /// run routes' read check (`flows::access::Caller::may_read`): an agent reads
    /// those its `flows` permission reaches.
    fn reads_flows(&self, project: &str) -> bool {
        match self {
            Viewer::Any => true,
            Viewer::Agent {
                permissions,
                project: own,
                ..
            } => permissions.flows.reaches(*own == project),
        }
    }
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

    fn runtime(&self) -> &InboxRuntime {
        &self.app.services.inbox
    }

    // ── Reads ──

    pub(crate) async fn read(&self, since: Option<&str>) -> Result<InboxView, DecisionError> {
        let revision = self.runtime().signal.revision();
        if since == Some(revision.as_str()) {
            return Ok(InboxView {
                revision,
                content: None,
            });
        }
        let mut decisions = self.store().open().await?;
        self.name_askers(&mut decisions).await;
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

    /// A decision stores the name its agent had when it asked. Put the one it has now in its
    /// place; an agent that is gone keeps the stored one.
    pub(crate) async fn name_askers(&self, decisions: &mut [Decision]) {
        let mut rest: Vec<&mut Decision> = decisions.iter_mut().collect();
        while let Some(decision) = rest.pop() {
            if let Actor::Agent { id, name } = &mut decision.asker
                && let Some(agent) = self.app.sessions.session_cfg_by_identity(id).await
            {
                *name = agent.name;
            }
            rest.extend(&mut decision.earlier);
        }
    }

    // ── Changes ──

    /// Run `change` as an owned task under the change lock, so its effects complete even
    /// when the caller is dropped, and never interleave with another change's.
    async fn owned<T, F, Fut>(&self, change: F) -> Result<T, DecisionError>
    where
        T: Send + 'static,
        F: FnOnce(Application) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, DecisionError>> + Send + 'static,
    {
        let app = self.app.clone();
        let lock = self.runtime().changes.clone();
        tokio::spawn(async move {
            let _serial = lock.lock_owned().await;
            change(app).await
        })
        .await
        .map_err(|error| DecisionError::Internal(error.into()))?
    }

    /// Ask the user. The request is checked and its references labelled first; the notice
    /// and push follow the commit in the same owned change.
    pub(crate) async fn ask(
        &self,
        mut request: AskRequest,
        viewer: Viewer<'_>,
    ) -> Result<Decision, DecisionError> {
        // Before any lookup, so an oversized request costs nothing.
        if request.about.len() > MAX_ABOUT {
            return Err(DecisionError::Invalid(format!(
                "A decision is about at most {MAX_ABOUT} things."
            )));
        }
        self.check_project(&request.project).await?;
        request.about = self
            .label_references(&request.project, request.about, viewer)
            .await?;
        self.owned(move |app| async move {
            let inbox = Inbox::new(&app);
            let committed = inbox.store().ask(request, unix_ms()).await;
            #[cfg(test)]
            crate::test_support::pause_at(&inbox.runtime().ask_pause).await;
            let decision = inbox.publish(committed).await?;
            if matches!(decision.asker, Actor::Agent { .. }) {
                // After the commit: a check that ran before the insert missed this one.
                inbox.runtime().agent_asks.fetch_add(1, Ordering::AcqRel);
            }
            inbox.raise_notice(&decision).await;
            inbox.runtime().signal.changed();
            Ok(decision)
        })
        .await
    }

    /// The user's answer; the first one wins, and a passed deadline counts as the first.
    pub(crate) async fn answer(&self, id: &str, reply: Reply) -> Result<Decision, DecisionError> {
        let id = id.to_owned();
        self.owned(move |app| async move {
            let inbox = Inbox::new(&app);
            let committed = inbox.store().answer(&id, reply, unix_ms()).await;
            let decision = inbox.publish(committed).await?;
            inbox.left_inbox(&decision).await;
            Ok(decision)
        })
        .await
    }

    /// Withdraw an open decision. The caller has checked that `by` may.
    pub(crate) async fn withdraw(&self, id: &str, by: Actor) -> Result<Decision, DecisionError> {
        let id = id.to_owned();
        self.owned(move |app| async move {
            let inbox = Inbox::new(&app);
            let committed = inbox.store().withdraw(&id, by, unix_ms()).await;
            let decision = inbox.publish(committed).await?;
            inbox.left_inbox(&decision).await;
            Ok(decision)
        })
        .await
    }

    /// Withdraw a cancelled or failed run's open decisions.
    pub(crate) async fn withdraw_for_run(
        &self,
        run: &str,
        by: Actor,
    ) -> Result<Vec<Decision>, DecisionError> {
        let run = run.to_owned();
        self.owned(move |app| async move {
            let inbox = Inbox::new(&app);
            let committed = inbox.store().withdraw_for_run(&run, by, unix_ms()).await;
            let withdrawn = inbox.publish(committed).await?;
            for decision in &withdrawn {
                inbox.left_inbox(decision).await;
            }
            Ok(withdrawn)
        })
        .await
    }

    /// Expire decisions past their deadline; cheap when none is due. Returns those expired.
    pub(crate) async fn expire_due(&self, now: u64) -> Result<Vec<Decision>, DecisionError> {
        let committed = self.store().expire_due(now).await;
        if committed.expired.is_empty() {
            // Nothing committed: an idle tick needs no change lock.
            return committed.value.map(|()| Vec::new());
        }
        self.owned(move |app| async move {
            let inbox = Inbox::new(&app);
            let expired = committed.expired.clone();
            inbox.publish(committed).await?;
            Ok(expired)
        })
        .await
    }

    /// Publish the expiries a write committed, then hand back its own result.
    async fn publish<T>(&self, committed: Committed<T>) -> Result<T, DecisionError> {
        for decision in &committed.expired {
            self.left_inbox(decision).await;
        }
        committed.value
    }

    /// The maintenance tick: reconcile persisted notices until that succeeds once, expire
    /// due decisions, withdraw the questions of agents that are gone, resolve failed-task
    /// alerts. A failed reconciliation or asker check is retried on the next tick.
    pub(crate) async fn maintain(&self, now: u64) {
        // Claimed before the replay reads anything: a card write that fails meanwhile
        // re-arms it, and that survives this pass's success.
        if !self.runtime().reconciled.swap(true, Ordering::AcqRel)
            && let Err(error) = self.reconcile().await
        {
            tracing::warn!("reconciling decisions: {error}");
            self.runtime().reconciled.store(false, Ordering::Release);
        }
        if let Err(error) = self.expire_due(now).await {
            tracing::warn!("decision deadlines: {error}");
        }
        if let Some(checkpoint) = self.asker_check_due().await {
            match self.withdraw_orphans().await {
                Ok(_) => self.asker_checked(checkpoint),
                Err(error) => {
                    tracing::warn!("withdrawing questions of departed agents: {error}");
                }
            }
        }
        self.resolve_task_alerts().await;
    }

    /// Notices persisted in `notifications.json` against the store: a notice whose
    /// decision is no longer open goes, an open decision without one gets one (a crash can
    /// fall between the commit and the notice).
    /// Startup repair, retried until it succeeds: notices against the store, then every
    /// answer replayed onto its cards (a crash or a failed board write between an answer's
    /// commit and its activity loses nothing; the board writes each pair once).
    async fn reconcile(&self) -> Result<(), DecisionError> {
        self.reconcile_notices().await?;
        let mut after = Some(0);
        while let Some(cursor) = after {
            let (page, next) = self
                .store()
                .answered_about_cards(cursor, REPLAY_PAGE)
                .await?;
            #[cfg(test)]
            crate::test_support::pause_at(&self.runtime().replay_pause).await;
            let answers = page.iter().filter_map(card_activity).collect();
            self.record_on_cards(answers)
                .await
                .map_err(DecisionError::Internal)?;
            after = next;
        }
        Ok(())
    }

    pub(crate) async fn reconcile_notices(&self) -> Result<(), DecisionError> {
        self.owned(|app| async move {
            let inbox = Inbox::new(&app);
            let open = inbox.store().open().await?;
            let notifications = &app.services.notifications;
            let notices = notifications.decision_notices();
            let stale: Vec<u64> = notices
                .iter()
                .filter(|(_, decision)| !open.iter().any(|open| &open.id == decision))
                .map(|(id, _)| *id)
                .collect();
            notifications.resolve_ids(&stale);
            for decision in &open {
                if !notices.iter().any(|(_, id)| id == &decision.id) {
                    inbox.raise_notice(decision).await;
                }
            }
            Ok(())
        })
        .await
    }

    /// The checkpoint to record if an asker check now succeeds, when one is due: on the
    /// first tick (so a restart reconciles too) and whenever a session was forgotten, the
    /// configuration changed or an agent asked since the last successful check. Read
    /// before the check, so anything after it makes the next tick check again.
    async fn asker_check_due(&self) -> Option<AskerCheckpoint> {
        let runtime = self.runtime();
        let now = AskerCheckpoint {
            departures: runtime.departures.count(),
            agent_asks: runtime.agent_asks.load(Ordering::Acquire),
            config: self.app.config_authority.snapshot().await,
        };
        let seen = runtime
            .askers_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (!seen.as_ref().is_some_and(|seen| seen.same(&now))).then_some(now)
    }

    fn asker_checked(&self, checkpoint: AskerCheckpoint) {
        *self
            .runtime()
            .askers_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(checkpoint);
    }

    /// Withdraw open questions whose agent no longer exists under any name. Stopped and
    /// renamed agents keep their stable identity, so their questions stay.
    pub(crate) async fn withdraw_orphans(&self) -> Result<Vec<Decision>, DecisionError> {
        if self.store().open_counter().load(Ordering::Acquire) == 0
            && self.runtime().reconciled.load(Ordering::Acquire)
        {
            return Ok(Vec::new());
        }
        let mut orphans = Vec::new();
        for decision in self.store().open().await? {
            if let Actor::Agent { id, .. } = &decision.asker
                && self
                    .app
                    .sessions
                    .session_cfg_by_identity(id)
                    .await
                    .is_none()
            {
                orphans.push(decision.id);
            }
        }
        let mut withdrawn = Vec::with_capacity(orphans.len());
        for id in orphans {
            match self.withdraw(&id, Actor::Daemon).await {
                Ok(decision) => withdrawn.push(decision),
                // Answered or expired meanwhile: nothing left to withdraw.
                Err(DecisionError::Closed(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(withdrawn)
    }

    /// Failed-task alerts whose task was reopened or removed. Reads only in-memory task
    /// state, and nothing when no such alert is pending. Resolves exactly the entries it
    /// checked: an alert raised during the reads has a new id and stays.
    pub(crate) async fn resolve_task_alerts(&self) {
        let notifications = &self.app.services.notifications;
        let snapshot = notifications.failed_task_alerts();
        if snapshot.is_empty() {
            return;
        }
        let cleared = self.cleared_task_alerts(snapshot).await;
        notifications.resolve_ids(&cleared);
    }

    /// The entries of `snapshot` whose task is known to be no longer failed.
    pub(crate) async fn cleared_task_alerts(&self, snapshot: Vec<(u64, String)>) -> Vec<u64> {
        let mut cleared = Vec::new();
        for (entry, task) in snapshot {
            match self.app.sessions.task_store().task_any_async(&task).await {
                Ok(Some(task)) if task.status == crate::tasks::Status::Failed => {}
                Ok(_) => cleared.push(entry),
                // Unknown is not cleared: only a known change resolves an alert.
                Err(error) => tracing::warn!("reading task {task} for its alert: {error:#}"),
            }
        }
        cleared
    }

    // ── Effects ──

    async fn raise_notice(&self, decision: &Decision) {
        // Reconciliation may raise it long after the question, and after a rename.
        let mut decision = decision.clone();
        self.name_askers(std::slice::from_mut(&mut decision)).await;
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
                title: asks(&decision.asker.label()) + &decision.title,
                body: first_line(&decision.body, 160),
                task_id: String::new(),
                decision: Some(decision.id.clone()),
                about: Vec::new(),
                project: String::new(),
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
        if let Some(answer) = card_activity(decision)
            && let Err(error) = self.record_on_cards(vec![answer]).await
        {
            // The answer stands; the next tick's reconciliation replays it onto the cards.
            tracing::warn!("recording decision {} on its cards: {error:#}", decision.id);
            self.runtime().reconciled.store(false, Ordering::Release);
        }
        self.runtime().signal.changed();
    }

    async fn record_on_cards(&self, answers: Vec<DecisionActivity>) -> anyhow::Result<()> {
        if answers.is_empty() {
            return Ok(());
        }
        let projects = super::boards::identities(&*self.app.config_authority.read_config().await);
        self.app
            .services
            .boards
            .record_decisions(projects, answers)
            .await
            .map(drop)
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

    /// A flow notice's references with their labels. One that is gone stays as it was given and
    /// has no label, so clients do not link it: a notice may well be about what the flow just
    /// removed.
    pub(crate) async fn label_notice(
        &self,
        project: &str,
        references: Vec<Reference>,
    ) -> Vec<Reference> {
        let mut labelled = Vec::with_capacity(references.len());
        for reference in references {
            let found = self
                .label_references(project, vec![reference.clone()], Viewer::Any)
                .await
                .ok()
                .and_then(|mut found| found.pop());
            labelled.push(found.unwrap_or(reference));
        }
        labelled
    }

    /// Check each reference against the decision's project and give it its label: the
    /// worktree's name, the card's title, the task's first line, the run's identity, the
    /// flow's name (a flow is `PROJECT/NAME`).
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
        // A board the viewer may not read answers as one without the card, before any
        // lookup, so a guessed key reveals nothing.
        let mut found_cards = if cards.is_empty() || !viewer.reads_board(project) {
            cards.iter().map(|_| None).collect()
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
                    reference.card = card.id;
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
                        Viewer::Agent { identity, .. } => {
                            tasks.task_for_async(identity, &reference.id).await?
                        }
                    }
                    .ok_or_else(missing)?;
                    reference.label = first_line(&task.body, LABEL_CHARS);
                }
                // A flow or run the viewer may not read answers as a missing one, before
                // any lookup, so a guessed name or a known run ID reveals nothing.
                RefKind::Flow | RefKind::Run if !viewer.reads_flows(project) => {
                    return Err(missing());
                }
                RefKind::Flow => {
                    // `PROJECT/NAME`, in the decision's project.
                    let name = reference
                        .id
                        .split_once('/')
                        .filter(|(flow_project, _)| *flow_project == project)
                        .map(|(_, name)| name.to_owned())
                        .filter(|name| super::flows::Flows::new(self.app).has_flow(project, name))
                        .ok_or_else(missing)?;
                    reference.label = name;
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

/// What an answer leaves on the cards it is about; None without an answer or cards.
fn card_activity(decision: &Decision) -> Option<DecisionActivity> {
    let cards: Vec<String> = decision
        .about
        .iter()
        .filter(|reference| reference.kind == RefKind::Card)
        // The stable ID survives key changes; decisions asked without one have the key.
        .map(|reference| {
            if reference.card.is_empty() {
                reference.id.clone()
            } else {
                reference.card.clone()
            }
        })
        .collect();
    if cards.is_empty() {
        return None;
    }
    let (author, text) = activity(decision)?;
    Some(DecisionActivity {
        decision: decision.id.clone(),
        board: decision.project.clone(),
        cards,
        author,
        text,
        at_ms: decision.answer.as_ref()?.at_ms,
    })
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
pub(crate) fn first_line(text: &str, limit: usize) -> String {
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
