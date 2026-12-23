//! Starting runs: explicit starts (the route), event and schedule triggers, and child runs
//! (`flows.start`, the engine's side of [`ChildRuns`](crate::flows::exec::ChildRuns)). Stages:
//!
//! 1. **Admit the flow**: one snapshot of it from the store (files, settings, owner, approval
//!    and grant read together). The starter is authorized against that snapshot; it exists,
//!    declares itself, passes its checks, has a `start()` trigger for explicit starts, is not
//!    Off, is approved when it runs On, and its owner can still act. Nothing is read again by
//!    name afterwards: the run pins the snapshot's sources and limits.
//! 2. **Guards**: chain depth from the causing run (at most `MAX_CHAIN_DEPTH`), no reaction to
//!    the flow's own runs unless `self_trigger=True`.
//! 3. **Inputs**: checked against the declaration and resolved to typed values (worktree,
//!    agent, card read with the run's scope), defaults applied; the key and subject follow.
//! 4. **Commit**: sources pinned by hash, then, holding the store against a delete of the
//!    flow (`EngineHost::hold`), one transaction holds the live and per-minute caps, the
//!    live-key index and the start counter (`runs::admit_run`).
//! 5. **Publish**: `run.started`, `RunsChanged`, and the run's first step.

use std::sync::Arc;
#[cfg(test)]
use std::sync::PoisonError;

use serde_json::{Map, Value as Json, json};

use super::host::FlowEntry;
use super::meta::{self, RunMeta};
use super::runs::{self, Admitted, Caps, Created, NewRun, RunRow};
use super::service::{Engine, Wake};
use super::step::context;
use super::{DEFAULT_LIVE_RUNS, DEFAULT_RUNS_PER_MINUTE, DEFAULT_WALL_TIME, MAX_CHAIN_DEPTH};
use crate::config::FlowAccess;
use crate::flows::api::call::Call;
use crate::flows::api::decl::{FlowDecl, ParamKind, ParamSpec, TriggerSpec};
use crate::flows::api::values;
use crate::flows::events::{Actor, Cause, EventKind, WorkspaceEvent};
use crate::flows::exec::{Executed, Executor, RunContext};
use crate::flows::store::{FlowMode, Outcome, RunTrigger};

/// Attempts at a fresh run id when one collides.
const ID_ATTEMPTS: usize = 4;

/// A start to admit.
#[derive(Clone, Debug)]
pub(crate) struct StartRequest {
    pub(crate) project: String,
    pub(crate) flow: String,
    /// Input name to a raw value (worktree id or name, agent name, card key, scalar), a
    /// reference (`{"$ref": "worktree", "id": ..}`, as `flows.start` passes typed values) or
    /// a typed record (`"$type"`). References and records are read again by id, name or key
    /// with the new run's scope: their other fields are never believed.
    pub(crate) inputs: Json,
    pub(crate) trigger: RunTrigger,
    /// Start a dry run even when the flow is On.
    pub(crate) dry_run: bool,
    /// The run whose `flows.start` this is.
    pub(crate) parent: Option<String>,
    /// The trigger event (event starts).
    pub(crate) event: Option<WorkspaceEvent>,
    /// The schedule that fired (schedule starts), as the read that found it due declared it.
    pub(crate) schedule: Option<TriggerSpec>,
    /// The calling agent's name: an `agent` input defaulting to `"attached"` takes it.
    pub(crate) caller_agent: Option<String>,
    /// Who asks, authorized against the snapshot the start admits.
    pub(crate) starter: Starter,
}

/// Who starts a run (or a dry run), as the start authorizes it against the flow's snapshot.
#[derive(Clone, Debug)]
pub(crate) enum Starter {
    /// The engine itself: an event or a schedule of an active flow.
    Trigger,
    /// The user.
    Host,
    /// An agent through the routes or slopctl: its stable identity, its project's ID and its
    /// `flows` permission.
    Agent {
        identity: String,
        project: Option<String>,
        access: FlowAccess,
    },
    /// A run's `flows.start`: as the run's owner's `flows` permission allows.
    Run {
        flow: String,
        owner: Actor,
        access: FlowAccess,
    },
}

impl Starter {
    /// Both preview and recorded dry runs read with the flow owner's permissions.
    pub(super) fn authorize_dry_run(&self, flow: &FlowEntry) -> Result<(), StartError> {
        let identity = match self {
            Self::Agent { identity, .. } => identity,
            Self::Run {
                owner: Actor::Agent { id, .. },
                ..
            } => id,
            _ => return Ok(()),
        };
        if flow.approval_pending
            && !matches!(&flow.owner, Actor::Agent { id, .. } if id == identity)
        {
            return Err(StartError::Forbidden(format!(
                "Flow {} awaits the user's approval; until then only the user or its owner may dry-run it.",
                flow.name
            )));
        }
        Ok(())
    }

    /// Whether this starter may start (or dry-run) `flow`: the user and triggers any flow; an
    /// agent, or a run of an agent's flow, by its `flows` permission (`deny` nothing, `own`
    /// the agent's own flows, `project` any flow of its project).
    fn authorize(&self, flow: &FlowEntry) -> Result<(), StartError> {
        let (identity, label, access) = match self {
            Starter::Agent {
                identity,
                project,
                access,
            } => {
                if project.as_deref() != Some(flow.project.as_str()) {
                    return Err(StartError::Forbidden(
                        "Agents act only on flows of their own project.".to_owned(),
                    ));
                }
                (identity, None, *access)
            }
            Starter::Run {
                owner: Actor::Agent { id, name },
                flow: parent,
                access,
            } => (id, Some((parent, name)), *access),
            // The user, the engine, and a run of the user's flow start any flow.
            Starter::Trigger | Starter::Host | Starter::Run { .. } => return Ok(()),
        };
        // (no permission, only its own flows) in the starter's words.
        let (deny, own) = match label {
            None => (
                "Running flows needs the flows permission.".to_owned(),
                "Your flows permission covers only flows you own.".to_owned(),
            ),
            Some((parent, name)) => (
                format!(
                    "flow {parent} cannot start flow {}: its owner {name} has no flows permission",
                    flow.name
                ),
                format!(
                    "flow {parent} cannot start flow {}: its owner {name}'s flows permission covers only flows {name} owns",
                    flow.name
                ),
            ),
        };
        match access {
            FlowAccess::Deny => Err(StartError::Forbidden(deny)),
            FlowAccess::Own => match &flow.owner {
                Actor::Agent { id, .. } if id == identity => Ok(()),
                _ => Err(StartError::Forbidden(own)),
            },
            FlowAccess::Project => Ok(()),
        }
    }
}

/// Why a start was refused.
#[derive(Debug)]
pub(crate) enum StartError {
    /// No such flow in the project.
    NotFound(String),
    /// The starter may not start this flow.
    Forbidden(String),
    /// The flow cannot start now (Off, invalid, no `start()`, owner gone, own event).
    Refused(String),
    /// A live run holds the key value.
    KeyHeld {
        run: String,
        key: String,
    },
    /// A cap: live runs, runs per minute, chain depth.
    Limit(String),
    /// The inputs do not match the declaration or do not resolve.
    Invalid(String),
    /// The engine could not evaluate (dry runs): try again.
    Unavailable(String),
    Internal(anyhow::Error),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::NotFound(message)
            | StartError::Forbidden(message)
            | StartError::Refused(message)
            | StartError::Limit(message)
            | StartError::Invalid(message)
            | StartError::Unavailable(message) => f.write_str(message),
            StartError::KeyHeld { run, key } => write!(f, "live run {run} holds key {key}"),
            StartError::Internal(error) => write!(f, "{error:#}"),
        }
    }
}

impl From<anyhow::Error> for StartError {
    /// A read that found no free evaluation child (the store's check of a flow, typed
    /// `EvalUnavailable` anywhere in the chain) is [`StartError::Unavailable`]: try again.
    fn from(error: anyhow::Error) -> Self {
        if error.chain().any(|cause| {
            cause
                .downcast_ref::<super::isolate::EvalUnavailable>()
                .is_some()
        }) {
            return StartError::Unavailable(format!("{error:#}"));
        }
        StartError::Internal(error)
    }
}

/// A flow admitted for a start or a dry run, with its declaration.
pub(super) struct Admissible {
    pub(super) flow: FlowEntry,
    pub(super) declaration: FlowDecl,
    pub(super) grant: super::host::Grant,
}

impl<X: Executor + 'static> Engine<X> {
    /// Starts a run; returns its row.
    pub(crate) async fn start(
        self: &Arc<Self>,
        request: StartRequest,
    ) -> Result<RunRow, StartError> {
        let admissible = self
            .admissible(&request.project, &request.flow, &request.starter)
            .await?;
        still_triggered(&admissible, &request)?;
        let mode = start_mode(&admissible, &request)?;
        let depth = self.chain_depth(&admissible, &request).await?;
        let (run, caps) = self.prepare(&admissible, &request, mode, depth).await?;
        let row = match self.commit(run, caps, &admissible.flow.name).await? {
            Committed::Created(row) => row,
            Committed::Duplicate(row) => return Ok(row),
        };

        // Stage: publish.
        self.host
            .record_event(crate::application::flow_events::event(
                row.project.clone(),
                Actor::Run {
                    flow: row.flow.clone(),
                    run: row.id.clone(),
                },
                EventKind::RunStarted {
                    run: row.id.clone(),
                    flow: row.flow.clone(),
                },
            ))
            .await;
        self.changed(vec![row.id.clone()]);
        self.wake(&row.id, Wake::Tick);
        Ok(row)
    }

    /// Guards: the depth of the run in its chain of runs (a parent, or the run whose event
    /// triggered it), refused past [`MAX_CHAIN_DEPTH`] and for a flow's own events unless
    /// `self_trigger`.
    async fn chain_depth(
        &self,
        Admissible {
            flow, declaration, ..
        }: &Admissible,
        request: &StartRequest,
    ) -> Result<u32, StartError> {
        let cause = match (&request.parent, &request.event) {
            (Some(parent), _) => Some(parent.clone()),
            (None, Some(event)) => event.cause.as_ref().map(|cause| cause.run.clone()),
            (None, None) => None,
        };
        let causing = match cause {
            Some(id) => self.db(move |db| runs::load_run(db, &id)).await?,
            None => None,
        };
        let depth = causing
            .as_ref()
            .map_or(1, |run| run.depth.saturating_add(1));
        if depth > MAX_CHAIN_DEPTH {
            return Err(StartError::Limit(format!(
                "a chain of runs stops at {MAX_CHAIN_DEPTH}: {} would be run {depth} of its chain",
                flow.name
            )));
        }
        if request.parent.is_none()
            && let Some(event) = &request.event
            && !declaration.self_trigger
            && own_event(flow, event.cause.as_ref(), causing.as_ref())
        {
            return Err(StartError::Refused(format!(
                "flow {} does not react to its own runs (flow(self_trigger=True) allows it)",
                flow.name
            )));
        }
        Ok(depth)
    }

    /// Resolves inputs, key, subject and the reserved meta (trigger event, wall deadline),
    /// pins the sources, and plans the row with its caps.
    async fn prepare(
        &self,
        Admissible {
            flow,
            declaration,
            grant,
        }: &Admissible,
        request: &StartRequest,
        mode: FlowMode,
        depth: u32,
    ) -> Result<(NewRun, Caps), StartError> {
        let now = self.host.now_ms();
        let id = runs::new_run_id();
        let ctx = start_context(flow, &flow.owner, grant, &id, mode, now);
        let inputs = self
            .resolve_inputs(
                &ctx,
                declaration,
                &request.inputs,
                request.caller_agent.as_deref(),
            )
            .await?;
        let key = declaration
            .key
            .as_ref()
            .map(|name| key_text(inputs.get(name).unwrap_or(&Json::Null)));
        let subject = subject(declaration, &inputs);
        let event = match &request.event {
            Some(event) => Some(self.host.event_value(&ctx, event).await?),
            None => None,
        };
        let wall = declaration
            .limits
            .wall_time
            .as_deref()
            .unwrap_or(DEFAULT_WALL_TIME);
        let wall_seconds = crate::config::timer_trigger::duration(wall).map_err(|error| {
            StartError::Refused(format!("limits(wall_time={wall:?}): {error:#}"))
        })?;
        let stored = meta::store(
            inputs,
            &RunMeta {
                event,
                wall_ms: Some(now.saturating_add(wall_seconds.saturating_mul(1000))),
                limits: Some(declaration.limits.clone()),
            },
        );
        let (entry, loads) = self.pin_sources(flow, now).await?;
        let caps = Caps {
            live_runs: declaration.limits.live_runs.unwrap_or(DEFAULT_LIVE_RUNS),
            runs_per_minute: declaration
                .limits
                .runs_per_minute
                .unwrap_or(DEFAULT_RUNS_PER_MINUTE),
        };
        let run = NewRun {
            id,
            project: flow.project.clone(),
            flow: flow.name.clone(),
            entry,
            loads,
            inputs: stored,
            trigger: request.trigger.clone(),
            key,
            subject,
            owner: flow.owner.clone(),
            mode,
            parent: request.parent.clone(),
            depth,
            now_ms: now,
        };
        Ok((run, caps))
    }

    /// Admits the planned row in one transaction (key, live cap, rate, event dedupe); a taken
    /// ID is retried with a new one. The store is held meanwhile, and the flow must still
    /// exist: a delete checks for live runs under the same hold. The hold moves into the
    /// blocking admission, which runs to its end even when the start's future is dropped: it
    /// is released only after the row is in (or refused), never while the admission is queued.
    async fn commit(&self, run: NewRun, caps: Caps, flow: &str) -> Result<Committed, StartError> {
        let held = self
            .host
            .hold(&run.project, flow)
            .await?
            .ok_or_else(|| StartError::NotFound(format!("flow {flow} was deleted")))?;
        #[cfg(test)]
        let pause = self
            .admit_pause
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let admitted = self.db(move |db| {
            let _held = held;
            #[cfg(test)]
            if let Some((reached, release)) = pause
                && reached.send(()).is_ok()
            {
                // A test that dropped its end releases at once.
                let _released = release.recv();
            }
            admit_with_retries(db, run, caps)
        });
        let (admitted, run) = admitted.await?;
        match admitted {
            (Admitted::Created(Created::Run), Some(row)) => Ok(Committed::Created(row)),
            (Admitted::Duplicate { .. }, Some(row)) => Ok(Committed::Duplicate(row)),
            (Admitted::Created(Created::KeyHeld { run: holder }), _) => Err(StartError::KeyHeld {
                run: holder,
                key: run.key.unwrap_or_default(),
            }),
            (Admitted::LiveCap { live }, _) => Err(StartError::Limit(format!(
                "flow {flow} has {live} live runs; limits(live_runs={})",
                caps.live_runs
            ))),
            (Admitted::RateLimited { started }, _) => Err(StartError::Limit(format!(
                "flow {flow} started {started} runs in the last minute; limits(runs_per_minute={})",
                caps.runs_per_minute
            ))),
            (admitted, _) => Err(StartError::Internal(anyhow::anyhow!(
                "starting a run: {admitted:?}"
            ))),
        }
    }

    /// The flow's snapshot if `starter` may start it and it may run now: saved, declared,
    /// valid, owner able to act. Approval and mode are [`start_mode`]'s, on the same snapshot.
    pub(super) async fn admissible(
        &self,
        project: &str,
        name: &str,
        starter: &Starter,
    ) -> Result<Admissible, StartError> {
        let flow = self
            .host
            .flow(project, name)
            .await?
            .ok_or_else(|| StartError::NotFound(format!("no flow {name} in this project")))?;
        starter.authorize(&flow)?;
        let declaration = flow.declaration.clone().ok_or_else(|| {
            StartError::Refused(format!("flow {name} does not declare itself with flow()"))
        })?;
        if !flow.valid {
            return Err(StartError::Refused(format!(
                "flow {name} has errors; fix its checks and tests first"
            )));
        }
        let grant = flow
            .grant
            .clone()
            .map_err(|gone| StartError::Refused(gone.message()))?;
        Ok(Admissible {
            flow,
            declaration,
            grant,
        })
    }

    /// Stores every file of the flow by hash: the entry, and the files `load()` may name, so
    /// replay sees exactly what existed at start.
    async fn pin_sources(
        &self,
        flow: &FlowEntry,
        now: u64,
    ) -> Result<(String, std::collections::BTreeMap<String, String>), StartError> {
        let entry_path = flow.entry();
        if !flow.sources.contains_key(&entry_path) {
            return Err(StartError::Refused(format!(
                "flow {} has no saved source",
                flow.name
            )));
        }
        let (project, sources) = (flow.project.clone(), flow.sources.clone());
        Ok(self
            .db(move |db| {
                let mut entry = String::new();
                let mut loads = std::collections::BTreeMap::new();
                for (path, text) in &sources {
                    let hash = runs::put_source(db, &project, path, text, now)?;
                    if *path == entry_path {
                        entry = hash;
                    } else {
                        loads.insert(path.clone(), hash);
                    }
                }
                Ok((entry, loads))
            })
            .await?)
    }

    // ── Inputs ──

    /// The declared inputs, checked and resolved. Typed inputs read their value through the
    /// executor with the run's scope, so a run starts only on what its owner may read.
    pub(super) async fn resolve_inputs(
        &self,
        ctx: &RunContext,
        declaration: &FlowDecl,
        raw: &Json,
        caller_agent: Option<&str>,
    ) -> Result<Map<String, Json>, StartError> {
        let given = match raw {
            Json::Null => Map::new(),
            Json::Object(given) => given.clone(),
            _ => return Err(StartError::Invalid("inputs must be an object".to_owned())),
        };
        for name in given.keys() {
            if !declaration.inputs.iter().any(|(input, _)| input == name) {
                return Err(StartError::Invalid(format!(
                    "flow {} has no input {name}",
                    declaration.name
                )));
            }
        }
        let mut resolved = Map::new();
        let mut attached = Vec::new();
        for (name, spec) in &declaration.inputs {
            let value = match given.get(name) {
                Some(value) if !value.is_null() => value.clone(),
                _ if spec.kind == ParamKind::Agent
                    && spec.default.as_ref().and_then(Json::as_str) == Some("attached") =>
                {
                    attached.push(name.clone());
                    continue;
                }
                _ => match &spec.default {
                    Some(default) => default.clone(),
                    None => {
                        return Err(StartError::Invalid(format!("input {name} is required")));
                    }
                },
            };
            let value = self.resolve_input(ctx, name, spec, value).await?;
            resolved.insert(name.clone(), value);
        }
        // `param.agent(default="attached")`: the calling agent, else the one agent attached
        // to the run's worktree input.
        for name in attached {
            let value = match caller_agent {
                Some(agent) => {
                    self.read(ctx, &name, "agent.get", json!({"name": agent}))
                        .await?
                }
                None => {
                    self.attached_agent(ctx, declaration, &resolved, &name)
                        .await?
                }
            };
            resolved.insert(name, value);
        }
        Ok(resolved)
    }

    async fn resolve_input(
        &self,
        ctx: &RunContext,
        name: &str,
        spec: &ParamSpec,
        value: Json,
    ) -> Result<Json, StartError> {
        let wrong = |wanted: &str| {
            StartError::Invalid(format!("input {name} must be {wanted}, not {value}"))
        };
        match spec.kind {
            ParamKind::Worktree | ParamKind::Agent | ParamKind::Card => {
                // (record type, reference kind, the field naming it, the read, its argument)
                let (tag, kind, by, call, field) = match spec.kind {
                    ParamKind::Worktree => {
                        ("Worktree", "worktree", "id", "worktree.get", "worktree")
                    }
                    ParamKind::Agent => ("Agent", "agent", "name", "agent.get", "name"),
                    _ => ("Card", "card", "key", "card.get", "key"),
                };
                let text = if value.get("$type").and_then(Json::as_str) == Some(tag)
                    || value.get("$ref").and_then(Json::as_str) == Some(kind)
                {
                    // An agent may have been renamed while its parent was parked.
                    if spec.kind == ParamKind::Agent
                        && let Some(id) = value
                            .get("id")
                            .and_then(Json::as_str)
                            .filter(|id| !id.is_empty())
                    {
                        let name_hint = value.get("name").and_then(Json::as_str).unwrap_or(id);
                        return self
                            .read(ctx, name, call, json!({"id": id, "name": name_hint}))
                            .await;
                    }
                    value.get(by).and_then(Json::as_str)
                } else {
                    value.as_str()
                };
                let Some(text) = text else {
                    return Err(wrong(&format!("a {} name", tag.to_lowercase())));
                };
                self.read(ctx, name, call, json!({ field: text })).await
            }
            ParamKind::Str => value
                .is_string()
                .then_some(value.clone())
                .ok_or_else(|| wrong("text")),
            ParamKind::Int => match &value {
                Json::Number(number) if number.is_i64() => Ok(value.clone()),
                Json::String(text) => text
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .map(Json::from)
                    .ok_or_else(|| wrong("an integer")),
                _ => Err(wrong("an integer")),
            },
            ParamKind::Bool => match &value {
                Json::Bool(_) => Ok(value.clone()),
                Json::String(text) if text == "true" || text == "false" => {
                    Ok(Json::Bool(text == "true"))
                }
                _ => Err(wrong("true or false")),
            },
            ParamKind::Choice => match value.as_str() {
                Some(choice) if spec.choices.iter().any(|known| known == choice) => {
                    Ok(value.clone())
                }
                _ => Err(wrong(&format!("one of {}", spec.choices.join(", ")))),
            },
        }
    }

    /// The single agent attached to the first worktree input.
    async fn attached_agent(
        &self,
        ctx: &RunContext,
        declaration: &FlowDecl,
        resolved: &Map<String, Json>,
        name: &str,
    ) -> Result<Json, StartError> {
        let worktree = declaration
            .inputs
            .iter()
            .filter(|(_, spec)| spec.kind == ParamKind::Worktree)
            .find_map(|(input, _)| resolved.get(input))
            .and_then(|worktree| serde_json::from_value::<values::Worktree>(worktree.clone()).ok())
            .ok_or_else(|| {
                StartError::Invalid(format!(
                    "input {name} defaults to the attached agent, but the flow has no worktree input; pass {name}"
                ))
            })?;
        let agents = self
            .read(
                ctx,
                name,
                "agent.attached",
                json!({"worktree": worktree.id}),
            )
            .await?;
        match agents.as_array().map(Vec::as_slice) {
            Some([agent]) => Ok(agent.clone()),
            Some([]) | None => Err(StartError::Invalid(format!(
                "no agent is attached to worktree {}; pass {name}",
                worktree.name
            ))),
            Some(several) => {
                let names: Vec<&str> = several
                    .iter()
                    .filter_map(|agent| agent.get("name").and_then(Json::as_str))
                    .collect();
                Err(StartError::Invalid(format!(
                    "several agents are attached to worktree {} ({}); pass {name}",
                    worktree.name,
                    names.join(", ")
                )))
            }
        }
    }

    /// A read through the executor, for an input.
    async fn read(
        &self,
        ctx: &RunContext,
        input: &str,
        call: &str,
        args: Json,
    ) -> Result<Json, StartError> {
        let call = Call {
            name: call.to_owned(),
            args,
        };
        match self.executor.execute(ctx, &call).await {
            Executed::Done(Outcome::Value(value)) => Ok(value),
            Executed::Done(Outcome::Error(error)) => {
                Err(StartError::Invalid(format!("input {input}: {error}")))
            }
            Executed::Wait { .. } => Err(StartError::Internal(anyhow::anyhow!(
                "reading input {input} waited"
            ))),
        }
    }

    // ── Child runs ──

    /// `flows.start` from a run: a child in the parent's project, caused by the parent. The
    /// result is a `Run` value or the refusal as an error.
    pub(crate) async fn start_child(
        self: &Arc<Self>,
        ctx: &RunContext,
        flow: &str,
        inputs: &Json,
    ) -> Outcome {
        let request = StartRequest {
            project: ctx.project.clone(),
            flow: flow.to_owned(),
            inputs: inputs.clone(),
            trigger: RunTrigger::Start {
                by: ctx.actor.clone(),
            },
            dry_run: ctx.mode == FlowMode::DryRun,
            parent: Some(ctx.run.clone()),
            event: None,
            schedule: None,
            caller_agent: None,
            // The run starts flows as its owner may: the `flows` permission the routes apply.
            starter: Starter::Run {
                flow: ctx.flow.clone(),
                owner: ctx.owner.clone(),
                access: ctx.permissions.flows,
            },
        };
        match self.start(request).await {
            Ok(row) => serde_json::to_value(values::Run {
                id: row.id,
                flow: row.flow,
                status: row.status.as_str().to_owned(),
            })
            .map_or_else(|error| Outcome::Error(error.to_string()), Outcome::Value),
            Err(error) => Outcome::Error(error.to_string()),
        }
    }

    /// A child's final outcome (`RunOutcome`), None while it is live. Runs of another project
    /// than the asking run's are unknown to it.
    pub(crate) async fn ended(&self, project: &str, run: &str) -> Option<Outcome> {
        let id = run.to_owned();
        let row = match self.db(move |db| runs::load_run(db, &id)).await {
            Ok(row) => row,
            // Unread: still pending; the next check reads again.
            Err(error) => {
                tracing::warn!(run, "reading a child run failed: {error:#}");
                return None;
            }
        };
        let Some(row) = row.filter(|row| row.project == project) else {
            return Some(Outcome::Error(format!("unknown run {run}")));
        };
        if row.status.is_live() {
            return None;
        }
        let outcome = values::RunOutcome {
            ok: row.status == crate::flows::store::RunStatus::Done,
            status: row.status.as_str().to_owned(),
            value: row.result.unwrap_or(Json::Null),
            error: row.error,
            id: row.id,
        };
        Some(
            serde_json::to_value(outcome)
                .map_or_else(|error| Outcome::Error(error.to_string()), Outcome::Value),
        )
    }
}

/// The context inputs resolve in: the new run's identity with the flow's grant.
fn start_context(
    flow: &FlowEntry,
    owner: &Actor,
    grant: &super::host::Grant,
    id: &str,
    mode: FlowMode,
    now: u64,
) -> RunContext {
    let row = RunRow {
        id: id.to_owned(),
        project: flow.project.clone(),
        flow: flow.name.clone(),
        entry: String::new(),
        loads: std::collections::BTreeMap::new(),
        inputs: Json::Null,
        trigger: RunTrigger::Schedule { at_ms: now },
        key: None,
        subject: None,
        owner: owner.clone(),
        mode,
        status: crate::flows::store::RunStatus::Running,
        agent_override: None,
        parent: None,
        depth: 1,
        result: None,
        error: None,
        evaluations: 0,
        started_ms: now,
        updated_ms: now,
        finished_ms: None,
    };
    context(&row, grant.clone(), now)
}

/// What [`Engine::commit`] admitted: a new row, or the row an earlier start of the same
/// event made.
enum Committed {
    Created(RunRow),
    Duplicate(RunRow),
}

/// An explicit start needs a `start()` trigger; Off refuses; Dry run (or a dry start) runs
/// dry; On needs the approval the flow's project asks for.
fn start_mode(
    Admissible {
        flow, declaration, ..
    }: &Admissible,
    request: &StartRequest,
) -> Result<FlowMode, StartError> {
    let explicit = matches!(request.trigger, RunTrigger::Start { .. });
    if explicit && !declaration.triggers.contains(&TriggerSpec::Start) {
        return Err(StartError::Refused(format!(
            "flow {} has no start() trigger",
            flow.name
        )));
    }
    let mode = match flow.mode {
        FlowMode::Off => {
            return Err(StartError::Refused(format!("flow {} is off", flow.name)));
        }
        FlowMode::DryRun => FlowMode::DryRun,
        FlowMode::On if request.dry_run => FlowMode::DryRun,
        FlowMode::On => FlowMode::On,
    };
    if mode == FlowMode::DryRun {
        request.starter.authorize_dry_run(flow)?;
    } else if flow.approval_pending {
        return Err(StartError::Refused(format!(
            "flow {} awaits the user's approval",
            flow.name
        )));
    }
    Ok(mode)
}

/// [`Engine::commit`]'s admission, in its blocking transaction: a taken ID is retried with a
/// new one. Returns the admission with the row it names and the run as last planned.
fn admit_with_retries(
    db: &mut rusqlite::Connection,
    mut run: NewRun,
    caps: Caps,
) -> anyhow::Result<((Admitted, Option<RunRow>), NewRun)> {
    let mut attempts = 0;
    loop {
        let admitted = runs::admit_run(db, &run, caps)?;
        let row = match &admitted {
            Admitted::Created(Created::Run) => runs::load_run(db, &run.id)?,
            Admitted::Duplicate { run } => runs::load_run(db, run)?,
            _ => None,
        };
        if matches!(admitted, Admitted::Created(Created::IdTaken)) && attempts < ID_ATTEMPTS {
            attempts += 1;
            run.id = runs::new_run_id();
            continue;
        }
        return Ok(((admitted, row), run));
    }
}

/// A trigger start re-matches what fired against the snapshot it starts: the event or the
/// schedule was matched on an earlier read of the flow, and a save since may have dropped the
/// trigger. A refusal is final: the event counts as consumed, the firing as passed.
fn still_triggered(
    Admissible {
        flow, declaration, ..
    }: &Admissible,
    request: &StartRequest,
) -> Result<(), StartError> {
    let (matched, what) = match (&request.trigger, &request.event, &request.schedule) {
        (RunTrigger::Event { .. }, Some(event), _) => (
            declaration
                .triggers
                .iter()
                .any(|trigger| crate::flows::filter::matches(trigger, event)),
            event.kind.name().to_owned(),
        ),
        // A schedule fires only while the snapshot declares that same schedule.
        (RunTrigger::Schedule { .. }, _, Some(schedule)) => (
            declaration.triggers.contains(schedule),
            "the schedule that fired".to_owned(),
        ),
        (RunTrigger::Schedule { .. }, _, None) => (false, "a schedule".to_owned()),
        _ => return Ok(()),
    };
    if matched {
        return Ok(());
    }
    Err(StartError::Refused(format!(
        "flow {} no longer declares a trigger matching {what}",
        flow.name
    )))
}

/// Whether an event was caused by a run of this same flow.
fn own_event(flow: &FlowEntry, cause: Option<&Cause>, causing: Option<&RunRow>) -> bool {
    match (cause, causing) {
        (_, Some(run)) => run.project == flow.project && run.flow == flow.name,
        (Some(cause), None) => cause.flow == flow.name,
        (None, None) => false,
    }
}

/// The text of a key value: a typed value's id, a string as is, anything else as JSON.
pub(crate) fn key_text(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        Json::Object(object) if object.contains_key("$type") => object
            .get("id")
            .and_then(Json::as_str)
            .map_or_else(|| value.to_string(), str::to_owned),
        other => other.to_string(),
    }
}

/// What the run is about: the key input when it is a typed value, else the first worktree,
/// card or agent input. A reference (`{"$ref": "worktree", "id", "label"}`).
fn subject(declaration: &FlowDecl, inputs: &Map<String, Json>) -> Option<Json> {
    let keyed = declaration.key.as_ref().and_then(|key| inputs.get(key));
    let ordered = [ParamKind::Worktree, ParamKind::Card, ParamKind::Agent]
        .into_iter()
        .flat_map(|kind| {
            declaration
                .inputs
                .iter()
                .filter(move |(_, spec)| spec.kind == kind)
                .filter_map(|(name, _)| inputs.get(name))
        });
    keyed.into_iter().chain(ordered).find_map(reference)
}

/// The reference form of a typed value.
pub(crate) fn reference(value: &Json) -> Option<Json> {
    let kind = match value.get("$type").and_then(Json::as_str)? {
        "Worktree" => "worktree",
        "Card" => "card",
        "Agent" => "agent",
        "Task" => "task",
        "Run" => "run",
        _ => return None,
    };
    let id = value.get("id").and_then(Json::as_str)?;
    let label = ["name", "key"]
        .iter()
        .find_map(|field| value.get(*field).and_then(Json::as_str))
        .unwrap_or(id);
    Some(json!({"$ref": kind, "id": id, "label": label}))
}

#[cfg(test)]
#[path = "starts_tests.rs"]
mod tests;
