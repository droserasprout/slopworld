//! Requests to approve a flow (SW-690 M2): an agent that turns a flow the user has not approved
//! On or Dry run asks the user through the Inbox instead. The request lives in the flow's settings
//! (`FlowSettingsCfg.approval_request`) beside a decision (`application::inbox`) with the
//! choices `approve` and `reject`, about the flow, naming the saved version's review hash (its
//! source and every file it loads).
//!
//! - Approving approves that version and applies the requested mode, through the same policy
//!   as the user's own settings change (`flows::access::change_settings`); a flow that can no
//!   longer turn on keeps the approval and stays as it was. An approval the policy refuses (a
//!   file the flow loads does not parse) changes nothing, and a notice tells the user why.
//! - A save of the flow, any other settings change, or a file edited or deleted on disk
//!   settles the request: its decision is withdrawn. Rejecting, expiry or withdrawal (the agent's own, or
//!   the Inbox's when the agent is gone) clears it.
//! - The maintenance tick settles answered requests. It reads them outside every lock (an
//!   approved flow's check may run in a child) and takes the exclusive boundary and the write
//!   lock (`Flows::exclusive`) only when something settles, committing each settlement whose
//!   files and settings are still as read; a tick with only open requests takes neither.
//!   Asking holds the write lock, so a save never races an approval. An approval whose check could not run (no
//!   free child) waits for a later tick: an unsettled check is never a verdict.

use std::collections::{BTreeMap, BTreeSet};

use super::{Flows, ProjectFiles, Result, SavedState, flow_file, project_mut, too_many};
use crate::application::inbox::{Inbox, Viewer};
use crate::application::notifications::{NotificationDraft, NotificationKind};
use crate::config::transactions::ConfigMutation;
use crate::config::{ApprovalRequestCfg, FlowSettingsCfg, ProjectCfg};
use crate::flows::access::{self, AgentCaller, Caller, SettingsChange, Settled};
use crate::flows::decisions::{AskRequest, DecisionError, RefKind, Reference};
use crate::flows::events::Actor;
use crate::flows::store::{CommentRule, DecisionChoice, DecisionState, FlowMode};

/// The decision's choices.
const APPROVE: &str = "approve";
const REJECT: &str = "reject";

/// What the tick does with one open request.
enum Settle {
    /// The decision is still open on the saved version.
    Wait,
    /// Clear the request; withdraw its decision first when it is still open.
    Clear { withdraw: bool },
    /// The user approved what cannot be approved: clear the request and say why.
    Refused(String),
    /// The user approved: commit these settings.
    Apply(FlowSettingsCfg),
}

impl Flows {
    /// Asks the user to approve the saved version of `name` and what it loads (`hash`, its
    /// review hash) and turn it to `mode`.
    /// The same request still open is kept; a different one replaces it. The caller holds
    /// the write lock.
    pub(super) async fn ask_approval(
        &self,
        agent: &AgentCaller,
        project: &ProjectCfg,
        name: &str,
        current: &FlowSettingsCfg,
        hash: &str,
        mode: FlowMode,
    ) -> Result<()> {
        if current
            .approval_request
            .as_ref()
            .is_some_and(|open| open.hash == hash && open.mode == mode)
        {
            return Ok(());
        }
        let decision = Inbox::new(&self.app)
            .ask(question(agent, &project.id, name, hash, mode), Viewer::Any)
            .await
            .map_err(|error| match error {
                DecisionError::Invalid(message) => access::Refusal::Invalid(message).into(),
                other => super::FlowError::Internal(anyhow::anyhow!("{other}")),
            })?;
        let request = ApprovalRequestCfg {
            decision: decision.id.clone(),
            hash: hash.to_owned(),
            mode,
        };
        let project_id = project.id.clone();
        let flow = name.to_owned();
        // A file written outside the daemon has no entry yet: it starts from the settings
        // the policy read (the user's, Off).
        let read = current.clone();
        let committed = self
            .configuration()
            .update_cfg(ConfigMutation::Projects, move |cfg| {
                project_mut(cfg, &project_id)?
                    .flows
                    .entry(flow)
                    .or_insert(read)
                    .approval_request = Some(request);
                Ok(())
            })
            .await;
        if let Err(error) = committed {
            // Nothing records the question: take it back.
            self.withdraw(&decision.id, Actor::Daemon).await;
            return Err(error.into());
        }
        if let Some(replaced) = &current.approval_request {
            self.withdraw(&replaced.decision, Caller::Agent(agent.clone()).actor())
                .await;
        }
        self.changed(&project.id).await;
        Ok(())
    }

    /// Withdraws a request's decision. One already answered, withdrawn or expired stays as it
    /// is; another failure is logged, and the Inbox shows the question until it is answered.
    pub(super) async fn withdraw(&self, decision: &str, by: Actor) {
        match Inbox::new(&self.app).withdraw(decision, by).await {
            Ok(_) | Err(DecisionError::Closed(_) | DecisionError::NotFound) => {}
            Err(error) => {
                tracing::warn!(decision = %decision, "withdrawing a flow approval request failed: {error}");
            }
        }
    }

    /// The tick: settles every request whose decision closed, or whose flow changed on disk.
    /// Requests are read outside every lock (an approved flow's check may run in a child);
    /// only when something settles does it take the exclusive boundary and the write lock,
    /// and then it commits each settlement whose flow's files and settings are still as read.
    pub(super) async fn settle_requests(&self) -> anyhow::Result<()> {
        if !has_requests(&*self.config().await) {
            return Ok(());
        }
        let (mut settled, files) = self.read_requests().await?;
        settled.retain(|settling| !matches!(settling.settle, Settle::Wait));
        if settled.is_empty() {
            return Ok(());
        }
        let committed = self
            .exclusive(move |this| async move { this.commit_settled(settled, files).await })
            .await?;
        // Withdrawn once cleared: a decision left open shows in the Inbox until answered.
        for settling in &committed {
            if matches!(settling.settle, Settle::Clear { withdraw: true }) {
                self.withdraw(&settling.decision, Actor::Daemon).await;
            }
            if let Settle::Refused(reason) = &settling.settle {
                self.notify_refused(&settling.project, &settling.flow, reason)
                    .await;
            }
        }
        let mut projects: Vec<String> = committed.iter().map(|s| s.project.clone()).collect();
        projects.dedup();
        for project in projects {
            self.changed(&project).await;
        }
        Ok(())
    }

    /// Tells the user their approval in the Inbox did nothing: the decision is closed, so
    /// nothing else would. A notice that stays in the Inbox, as `notify.host` raises.
    async fn notify_refused(&self, project: &str, flow: &str, reason: &str) {
        let config = self.config().await;
        self.app.services.notifications.raise(
            &config.daemon.notifications,
            NotificationDraft {
                kind: NotificationKind::FlowNotice,
                session: String::new(),
                title: format!("Flow {flow} was not approved"),
                body: reason.to_owned(),
                task_id: String::new(),
                decision: None,
                about: vec![Reference {
                    label: flow.to_owned(),
                    ..Reference::new(RefKind::Flow, format!("{project}/{flow}"))
                }],
                project: project.to_owned(),
            },
        );
    }

    /// The settlements still valid under the exclusive boundary and the write lock, committed:
    /// those of projects whose files are as read, and of flows whose settings are. The rest
    /// wait for the next tick, which reads them again.
    async fn commit_settled(
        &self,
        mut settled: Vec<Settling>,
        files: BTreeMap<String, ProjectFiles>,
    ) -> anyhow::Result<Vec<Settling>> {
        let mut changed = BTreeSet::new();
        for (project, read) in &files {
            if !self.unchanged(project, read).await? {
                changed.insert(project.clone());
            }
        }
        settled.retain(|settling| !changed.contains(&settling.project));
        if settled.is_empty() {
            return Ok(settled);
        }
        self.configuration()
            .update_cfg(ConfigMutation::Projects, move |cfg| {
                let mut committed = Vec::new();
                for settling in settled {
                    let flows = &mut project_mut(cfg, &settling.project)?.flows;
                    let Some(settings) = flows.get_mut(&settling.flow) else {
                        continue;
                    };
                    // Only the settings this tick read, its request included.
                    if *settings != settling.read {
                        continue;
                    }
                    match &settling.settle {
                        Settle::Apply(next) => {
                            next.clone_into(settings);
                            access::approve_loaded(flows, &settling.loaded);
                        }
                        Settle::Wait | Settle::Clear { .. } | Settle::Refused(_) => {
                            settings.approval_request = None;
                        }
                    }
                    committed.push(settling);
                }
                Ok(committed)
            })
            .await
    }

    /// What the tick does with each open request, with the files of each project read. Runs
    /// outside every lock: an approved flow's check may run in a child.
    async fn read_requests(
        &self,
    ) -> anyhow::Result<(Vec<Settling>, BTreeMap<String, ProjectFiles>)> {
        let config = self.config().await;
        let mut settled = Vec::new();
        let mut read = BTreeMap::new();
        for project in &config.projects {
            let requested: Vec<(&String, &FlowSettingsCfg, &ApprovalRequestCfg)> = project
                .flows
                .iter()
                .filter_map(|(name, settings)| {
                    Some((name, settings, settings.approval_request.as_ref()?))
                })
                .collect();
            if requested.is_empty() {
                continue;
            }
            let files = match self.files().read(&project.id).await {
                Ok(files) => files,
                // It stays so until the user deletes flows: its requests wait, others settle.
                Err(error) if too_many(&error) => {
                    tracing::warn!("reading flows to approve: {error:#}");
                    continue;
                }
                Err(error) => return Err(error),
            };
            for (name, settings, request) in requested {
                let settle = self
                    .settle_one(&config, project, &files, name, settings, request)
                    .await?;
                settled.push(Settling {
                    project: project.id.clone(),
                    flow: name.clone(),
                    decision: request.decision.clone(),
                    read: settings.clone(),
                    // Unknown loads refuse the approval, so nothing applies them.
                    loaded: files.resolved_loads(name).unwrap_or_default(),
                    settle,
                });
            }
            read.insert(project.id.clone(), files);
        }
        Ok((settled, read))
    }

    /// What the tick does with one open request.
    async fn settle_one(
        &self,
        config: &crate::config::Config,
        project: &ProjectCfg,
        files: &ProjectFiles,
        name: &str,
        settings: &FlowSettingsCfg,
        request: &ApprovalRequestCfg,
    ) -> anyhow::Result<Settle> {
        let Some(text) = files.text(name) else {
            // The file was deleted on disk: nothing is left to approve.
            return Ok(Settle::Clear { withdraw: true });
        };
        let decision = self
            .app
            .services
            .decisions
            .get(&request.decision)
            .await
            .map_err(|error| anyhow::anyhow!("reading a decision: {error}"))?;
        Ok(match decision {
            Some(decision) if decision.state == DecisionState::Open => {
                // The flow or a file it loads changed: the question shows other code.
                if files.review_hash(name, text) == request.hash {
                    Settle::Wait
                } else {
                    Settle::Clear { withdraw: true }
                }
            }
            Some(decision)
                if decision.state == DecisionState::Answered
                    && decision
                        .answer
                        .as_ref()
                        .is_some_and(|answer| answer.choice == APPROVE) =>
            {
                let saved = self.saved_state(config, project, files, name).await;
                if saved.settled {
                    approved(settings, request, &saved)
                } else {
                    // No child checked it (a busy host): no verdict, so the request and its
                    // mode wait for the next tick.
                    Settle::Wait
                }
            }
            _ => Settle::Clear { withdraw: false },
        })
    }
}

/// One request the tick read.
struct Settling {
    project: String,
    flow: String,
    decision: String,
    /// The flow's settings as read: the commit applies only to these.
    read: FlowSettingsCfg,
    /// The files its version loads, by flow name: what an approval of it covers too.
    loaded: Vec<String>,
    settle: Settle,
}

/// Whether any flow has an open request: the tick reads no files or decisions without one.
fn has_requests(config: &crate::config::Config) -> bool {
    config.projects.iter().any(|project| {
        project
            .flows
            .values()
            .any(|settings| settings.approval_request.is_some())
    })
}

/// The settings an approval gives: the named version approved and the requested mode, as the
/// user's own change would; approved alone when the flow can no longer turn on, and refused
/// when the version changed or what it loads is unknown.
fn approved(
    settings: &FlowSettingsCfg,
    request: &ApprovalRequestCfg,
    saved: &SavedState,
) -> Settle {
    let approve = |mode: Option<FlowMode>| SettingsChange {
        mode,
        approved: Some(true),
        approved_hash: Some(request.hash.clone()),
    };
    let state = saved.state();
    match access::change_settings(&Caller::Host, settings, state, &approve(Some(request.mode))) {
        Ok(Settled::Apply(next)) => Settle::Apply(next),
        Ok(Settled::Ask(_)) | Err(_) => {
            match access::change_settings(&Caller::Host, settings, state, &approve(None)) {
                Ok(Settled::Apply(next)) => Settle::Apply(next),
                Ok(Settled::Ask(_)) => Settle::Clear { withdraw: false },
                Err(refusal) => Settle::Refused(refusal.message().to_owned()),
            }
        }
    }
}

/// The question: about the flow, naming the version it approves and what its runs may do,
/// which is more than the asking agent may.
fn question(
    agent: &AgentCaller,
    project: &str,
    name: &str,
    hash: &str,
    mode: FlowMode,
) -> AskRequest {
    let (title, turn) = match mode {
        FlowMode::DryRun => (format!("Dry-run flow {name}?"), "to dry run"),
        FlowMode::On | FlowMode::Off => (format!("Turn on flow {name}?"), "on"),
    };
    let agent_name = &agent.name;
    let file = flow_file(name);
    let body = format!(
        "{agent_name} asks to turn flow `{name}` {turn}. It needs your approval: its runs act \
         with full permissions in the project, within the flow's `limits()`.\n\n\
         Approving approves `{file}` and every file it loads as they are now (review hash \
         `{hash}`) and turns the flow {turn}. Review them in Flows first; a new save of any of \
         them withdraws this question."
    );
    AskRequest {
        project: project.to_owned(),
        asker: Caller::Agent(agent.clone()).actor(),
        run: None,
        idx: None,
        // Earlier answers about the same flow fold under the new question.
        thread: Some(format!("flow:{project}/{name}")),
        title,
        body,
        about: vec![Reference::new(RefKind::Flow, format!("{project}/{name}"))],
        choices: vec![
            DecisionChoice {
                key: APPROVE.to_owned(),
                label: "Approve".to_owned(),
                comment: CommentRule::None,
            },
            DecisionChoice {
                key: REJECT.to_owned(),
                label: "Reject".to_owned(),
                comment: CommentRule::Optional,
            },
        ],
        comment: CommentRule::None,
        items: Vec::new(),
        deadline_ms: None,
        default_choice: None,
    }
}

#[cfg(test)]
#[path = "flows_approval_tests.rs"]
mod tests;
