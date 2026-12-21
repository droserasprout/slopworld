//! The engine as the daemon runs it: [`DaemonHost`] implements the engine's host over the
//! application services, [`DaemonChildren`] gives the executor the engine's child runs, and
//! [`spawn`] builds the engine, registers it in `Services::flow_engine` and starts its loop.
//!
//! The flow store's read side comes through [`FlowCatalog`], which the flow store (M2 wave
//! 2a) implements; until it is registered the catalog has no flows, so nothing starts.

use std::sync::{Arc, Weak};

use futures::future::BoxFuture;
use serde_json::Value as Json;
use tokio::sync::Notify;

use super::actions::UNCERTAIN_CHOICES;
use super::host::{DecisionStatus, EngineHost, FlowEntry, Gone, Granted, UncertainAsk};
use super::service::{Engine, Evaluator};
use crate::application::inbox::{Inbox, Viewer};
use crate::application::{Application, Event};
use crate::flows::decisions::{DecisionError, RefKind, Reference};
use crate::flows::events::{Actor, EventSource, NewEvent, Outbox, WorkspaceEvent};
use crate::flows::exec::{ChildRuns, RunContext};
use crate::flows::executor::DaemonExecutor;
use crate::flows::store::{CommentRule, DecisionChoice, DecisionState, Outcome};

/// The daemon's engine.
pub(crate) type DaemonEngine = Engine<DaemonExecutor<DaemonChildren>>;

/// The flow store's read side, as the engine needs it.
pub(crate) trait FlowCatalog: Send + Sync {
    /// A saved flow by project ID and name.
    fn flow<'a>(
        &'a self,
        project: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Option<FlowEntry>>>;
    /// Every saved flow whose mode is not Off.
    fn active_flows(&self) -> BoxFuture<'_, anyhow::Result<Vec<FlowEntry>>>;
    /// The owner's current permissions ∩ the flow's limits (`flow_permissions`), with the
    /// owner's own `host_commands` permission (the host narrows it to the flow's limits), or why
    /// its runs can no longer act.
    fn grant<'a>(&'a self, project: &'a str, flow: &'a str) -> BoxFuture<'a, Granted>;
}

/// No flows: the catalog until the flow store registers its own.
pub(crate) struct NoFlows;

impl FlowCatalog for NoFlows {
    fn flow<'a>(
        &'a self,
        _project: &'a str,
        _name: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Option<FlowEntry>>> {
        Box::pin(async { Ok(None) })
    }

    fn active_flows(&self) -> BoxFuture<'_, anyhow::Result<Vec<FlowEntry>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn grant<'a>(&'a self, _project: &'a str, _flow: &'a str) -> BoxFuture<'a, Granted> {
        Box::pin(async { Ok(Err(Gone::Flow)) })
    }
}

/// The Inbox thread of call `idx`'s uncertainty: one per call, so asking again folds.
fn uncertain_thread(run: &str, idx: usize) -> String {
    format!("run:{run}:{idx}:uncertain")
}

/// Builds the engine, registers it and starts its loop.
pub(crate) fn spawn(app: &Application) -> tokio::task::JoinHandle<()> {
    let host: Arc<dyn EngineHost> = Arc::new(DaemonHost {
        app: app.clone(),
        catalog: Arc::new(NoFlows),
    });
    let path = app.services.decisions.path().to_owned();
    let engine = Arc::new_cyclic(|engine: &Weak<DaemonEngine>| {
        let executor = DaemonExecutor::new(app, DaemonChildren::new(engine.clone()));
        Engine::new(path, host, executor, Evaluator::Isolated)
    });
    if app.services.flow_engine.set(Arc::clone(&engine)).is_err() {
        tracing::error!("the flow engine was already registered; this one does not run");
        return tokio::spawn(async {});
    }
    tokio::spawn(engine.run())
}

/// The engine's child runs, for the executor. Weak: the engine owns the executor.
pub(crate) struct DaemonChildren(Weak<DaemonEngine>);

impl DaemonChildren {
    /// Child runs of `engine` (built with `Arc::new_cyclic`, as `spawn` does).
    pub(crate) fn new(engine: Weak<DaemonEngine>) -> Self {
        Self(engine)
    }
}

impl ChildRuns for DaemonChildren {
    fn start(
        &self,
        ctx: &RunContext,
        flow: &str,
        inputs: &Json,
    ) -> impl Future<Output = Outcome> + Send {
        let engine = self.0.upgrade();
        let (ctx, flow, inputs) = (ctx.clone(), flow.to_owned(), inputs.clone());
        // Boxed: starting a child resolves its inputs through the executor that called here.
        let started: BoxFuture<'static, Outcome> = Box::pin(async move {
            match engine {
                Some(engine) => engine.start_child(&ctx, &flow, &inputs).await,
                None => Outcome::Error("the flow engine has stopped".to_owned()),
            }
        });
        started
    }

    fn ended(&self, ctx: &RunContext, run: &str) -> impl Future<Output = Option<Outcome>> + Send {
        let engine = self.0.upgrade();
        let (project, run) = (ctx.project.clone(), run.to_owned());
        let ended: BoxFuture<'static, Option<Outcome>> = Box::pin(async move {
            match engine {
                Some(engine) => engine.ended(&project, &run).await,
                None => None,
            }
        });
        ended
    }
}

/// The engine's host over the application.
pub(crate) struct DaemonHost {
    app: Application,
    catalog: Arc<dyn FlowCatalog>,
}

impl EngineHost for DaemonHost {
    fn now_ms(&self) -> u64 {
        crate::clock::unix_ms()
    }

    fn flow<'a>(
        &'a self,
        project: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Option<FlowEntry>>> {
        self.catalog.flow(project, name)
    }

    fn active_flows(&self) -> BoxFuture<'_, anyhow::Result<Vec<FlowEntry>>> {
        self.catalog.active_flows()
    }

    /// The catalog's grant, with `host_commands` per the ownership rule
    /// ([`super::host::host_commands`]) against the flow's current declaration.
    fn grant<'a>(&'a self, project: &'a str, flow: &'a str) -> BoxFuture<'a, Granted> {
        Box::pin(async move {
            let mut grant = match self.catalog.grant(project, flow).await? {
                Ok(grant) => grant,
                Err(gone) => return Ok(Err(gone)),
            };
            let Some(entry) = self.catalog.flow(project, flow).await? else {
                return Ok(Err(Gone::Flow));
            };
            let limits = entry
                .declaration
                .as_ref()
                .map(|declaration| declaration.limits.host_commands.as_slice())
                .unwrap_or_default();
            grant.host_commands =
                super::host::host_commands(&entry.owner, &grant.host_commands, limits);
            Ok(Ok(grant))
        })
    }

    /// Workers whose parent is one of this flow's runs (`flow:NAME#RUN`) in its project.
    fn live_workers<'a>(&'a self, project: &'a str, flow: &'a str) -> BoxFuture<'a, u32> {
        Box::pin(async move {
            let name = self
                .app
                .config_authority
                .read_config()
                .await
                .projects
                .iter()
                .find(|candidate| candidate.id == project)
                .map(|candidate| candidate.name.clone());
            let Some(name) = name else { return 0 };
            let prefix = format!("flow:{flow}#");
            let count = self
                .app
                .sessions
                .agent_owners()
                .await
                .iter()
                .filter(|session| {
                    session.worker
                        && session.project == name
                        && session.parent_id.starts_with(&prefix)
                })
                .count();
            u32::try_from(count).unwrap_or(u32::MAX)
        })
    }

    fn source(&self, outbox: Outbox) -> Arc<dyn EventSource> {
        self.app.services.flow_events.source(outbox)
    }

    fn appended(&self) -> Arc<Notify> {
        Arc::clone(&self.app.services.flow_events.appended)
    }

    fn record_event(&self, event: NewEvent) -> BoxFuture<'_, ()> {
        Box::pin(self.app.services.flow_events.workspace.record_async(event))
    }

    fn event_value<'a>(
        &'a self,
        ctx: &'a RunContext,
        event: &'a WorkspaceEvent,
    ) -> BoxFuture<'a, anyhow::Result<Json>> {
        Box::pin(async move {
            let value = crate::flows::executor::event_value(&self.app, ctx, event).await?;
            Ok(serde_json::to_value(value)?)
        })
    }

    fn ask(&self, ask: UncertainAsk) -> BoxFuture<'_, anyhow::Result<String>> {
        Box::pin(async move {
            let request = crate::flows::decisions::AskRequest {
                project: ask.project,
                asker: Actor::Run {
                    flow: ask.flow,
                    run: ask.run.clone(),
                },
                run: Some(ask.run.clone()),
                idx: Some(i64::try_from(ask.idx).unwrap_or(i64::MAX)),
                // One thread per uncertain call: asking again folds into it.
                thread: Some(uncertain_thread(&ask.run, ask.idx)),
                title: ask.title,
                body: ask.body,
                about: vec![Reference::new(RefKind::Run, ask.run)],
                choices: UNCERTAIN_CHOICES
                    .iter()
                    .map(|(key, label)| DecisionChoice {
                        key: (*key).to_owned(),
                        label: (*label).to_owned(),
                        comment: CommentRule::None,
                    })
                    .collect(),
                comment: CommentRule::None,
                deadline_ms: None,
                default_choice: None,
            };
            let decision = Inbox::new(&self.app)
                .ask(request, Viewer::Any)
                .await
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            Ok(decision.id)
        })
    }

    fn open_uncertain<'a>(
        &'a self,
        run: &'a str,
        idx: usize,
    ) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        Box::pin(async move {
            let thread = uncertain_thread(run, idx);
            let open = self
                .app
                .services
                .decisions
                .open()
                .await
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            Ok(open
                .into_iter()
                .find(|decision| decision.run.as_deref() == Some(run) && decision.thread == thread)
                .map(|decision| decision.id))
        })
    }

    fn decision<'a>(&'a self, id: &'a str) -> BoxFuture<'a, anyhow::Result<DecisionStatus>> {
        Box::pin(async move {
            let decision = self
                .app
                .services
                .decisions
                .get(id)
                .await
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            Ok(match decision {
                Some(decision) if decision.state == DecisionState::Open => DecisionStatus::Open,
                Some(decision) => match decision.answer {
                    Some(answer) => DecisionStatus::Answered(answer.choice),
                    None => DecisionStatus::Closed,
                },
                None => DecisionStatus::Closed,
            })
        })
    }

    fn withdraw<'a>(&'a self, id: &'a str) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            match Inbox::new(&self.app).withdraw(id, Actor::Daemon).await {
                Ok(_) | Err(DecisionError::Closed(_) | DecisionError::NotFound) => Ok(()),
                Err(error) => Err(anyhow::anyhow!("{error}")),
            }
        })
    }

    fn withdraw_run<'a>(&'a self, run: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Err(error) = Inbox::new(&self.app)
                .withdraw_for_run(run, Actor::Daemon)
                .await
            {
                tracing::warn!(run, "withdrawing a failed run's decisions: {error}");
            }
        })
    }

    fn runs_changed(&self, runs: Vec<String>) {
        self.app.services.emit(Event::RunsChanged { runs });
    }
}
