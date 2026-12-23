//! The executor end to end on a real project: a repository with a ready worktree, agents in
//! and outside the project, the project board, and fakes for the engine's child runs and the
//! Inbox. Namespace tests (`*_tests.rs` beside each namespace) share this fixture; the tests
//! here cover dispatch, retry classes, dry runs and cancellation.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Value as Json, json};

use super::*;
use crate::config::{
    AgentPermissions, BoardAccess, CheckCfg, Config, PermissionScope, ProjectCfg, SessionCfg,
};
use crate::flows::api::values;
use crate::flows::events::Actor;
use crate::flows::exec::{ChildRuns, Executor};
use crate::test_support::run_git;
use crate::worktrees::{Store, Worktree, WorktreePhase};

pub(super) const PROJECT: &str = "2222222222222222";
pub(super) const ELSEWHERE: &str = "6666666666666666";
pub(super) const TREE: &str = "1111111111111111";
/// `agent`: an agent of the project.
pub(super) const AGENT: &str = "3333333333333333";
/// `other`: another agent of the project.
pub(super) const OTHER: &str = "4444444444444444";
/// `stranger`: an agent of another project.
pub(super) const STRANGER: &str = "5555555555555555";

/// The engine's side of child runs, scripted.
#[derive(Default)]
pub(super) struct FakeRuns {
    pub(super) started: Mutex<Vec<(String, Json)>>,
    pub(super) ended: Mutex<HashMap<String, Outcome>>,
}

impl ChildRuns for FakeRuns {
    async fn start(&self, _ctx: &RunContext, flow: &str, inputs: &Json) -> Outcome {
        if flow == "missing" {
            return Outcome::Error("no flow missing".into());
        }
        self.started
            .lock()
            .unwrap()
            .push((flow.to_owned(), inputs.clone()));
        Outcome::Value(
            serde_json::to_value(values::Run {
                id: "child".into(),
                flow: flow.into(),
                status: "running".into(),
            })
            .unwrap(),
        )
    }

    async fn ended(&self, _ctx: &RunContext, run: &str) -> Option<Outcome> {
        if run == "unknown" {
            return Some(Outcome::Error("no run unknown".into()));
        }
        self.ended.lock().unwrap().get(run).cloned()
    }
}

pub(super) struct Fixture {
    pub(super) manager: Arc<crate::session::SessionRuntime>,
    pub(super) app: Application,
    pub(super) executor: DaemonExecutor<FakeRuns>,
    pub(super) root: PathBuf,
    trees: PathBuf,
    /// The ready worktree `feature`, one commit ahead of the base.
    pub(super) tree: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.root));
        drop(std::fs::remove_dir_all(&self.trees));
    }
}

fn session(name: &str, project: &str, state: &str) -> SessionCfg {
    SessionCfg::named(name)
        .in_project(project)
        .with_state_id(state)
}

impl Fixture {
    /// The project `repo` with one check per command (none: no checks), its board on.
    pub(super) async fn new(checks: &[&str]) -> Self {
        Self::with(checks, |_| {}).await
    }

    pub(super) async fn with(checks: &[&str], edit: impl FnOnce(&mut Config)) -> Self {
        let root = crate::worktrees::tests::repo();
        let trees = root.with_extension("trees");
        let tree = trees.join("feature");
        std::fs::create_dir_all(&tree).unwrap();
        let project = ProjectCfg {
            worktree_root: trees.to_string_lossy().into_owned(),
            checks: checks
                .iter()
                .enumerate()
                .map(|(index, command)| CheckCfg {
                    name: format!("check{index}"),
                    command: (*command).into(),
                    paths: Vec::new(),
                    timeout_s: 60,
                    network: false,
                })
                .collect(),
            ..ProjectCfg::at("repo", root.to_string_lossy().into_owned()).with_id(PROJECT)
        };
        let elsewhere =
            ProjectCfg::at("elsewhere", trees.to_string_lossy().into_owned()).with_id(ELSEWHERE);
        let mut config = Config {
            projects: vec![project, elsewhere],
            sessions: vec![
                session("agent", "repo", AGENT),
                session("other", "repo", OTHER),
                session("stranger", "elsewhere", STRANGER),
            ],
            ..Default::default()
        };
        edit(&mut config);
        let manager = crate::session::test_manager(config);
        let base = run_git(&root, &["rev-parse", "HEAD"]).trim().to_owned();
        crate::worktrees::allocate(&root, &tree, "feature", &base)
            .await
            .unwrap();
        manager
            .save_worktrees(&Store {
                worktrees: vec![Worktree {
                    id: TREE.into(),
                    project_id: PROJECT.into(),
                    name: "feature".into(),
                    path: tree.to_string_lossy().into_owned(),
                    repository: root
                        .join(".git")
                        .canonicalize()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    managed: true,
                    initial_branch: "feature".into(),
                    base,
                    phase: WorktreePhase::Ready,
                    ..Default::default()
                }],
            })
            .await
            .unwrap();
        std::fs::write(tree.join("feature.txt"), "feature").unwrap();
        run_git(&tree, &["add", "feature.txt"]);
        run_git(&tree, &["commit", "-qm", "Add the feature"]);
        let app = Application::from_runtime(&manager);
        let fixture = Self {
            executor: DaemonExecutor::new(&app, FakeRuns::default()),
            manager,
            app,
            root,
            trees,
            tree,
        };
        fixture.enable_board().await;
        fixture.seed_run("r1");
        fixture
    }

    /// The engine's row for run `id` in `flows.sqlite3`, which decisions refer to.
    pub(super) fn seed_run(&self, id: &str) {
        let db = crate::flows::store::open(self.app.services.decisions.path()).unwrap();
        db.execute(
            "INSERT OR IGNORE INTO sources VALUES ('h', ?1, 'deliver.star', '', 0)",
            [PROJECT],
        )
        .unwrap();
        db.execute(
            "INSERT INTO runs (id, project, flow, entry, inputs, trigger, owner, mode, status,
                 started_ms, updated_ms)
             VALUES (?1, ?2, 'deliver', 'h', '{}', ?3, ?4, 'on', 'running', 0, 0)",
            rusqlite::params![
                id,
                PROJECT,
                serde_json::to_string(&crate::flows::store::RunTrigger::Start { by: Actor::Host })
                    .unwrap(),
                serde_json::to_string(&Actor::Host).unwrap(),
            ],
        )
        .unwrap();
    }

    async fn enable_board(&self) {
        let projects = {
            let config = self.app.config_authority.read_config().await;
            crate::application::boards::identities(&config)
        };
        let enable = crate::shared::wire::BoardEdit {
            action: "enable-board".into(),
            board: PROJECT.into(),
            text: "repo".into(),
            ..Default::default()
        };
        self.app
            .services
            .boards
            .run(projects, Some((enable, "host".into())))
            .await
            .unwrap();
    }

    /// A host-owned run `deliver#r1` with wide permissions, at journal index 1, now.
    pub(super) fn ctx(&self) -> RunContext {
        RunContext {
            run: "r1".into(),
            project: PROJECT.into(),
            flow: "deliver".into(),
            actor: Actor::Run {
                flow: "deliver".into(),
                run: "r1".into(),
            },
            owner: Actor::Host,
            limits: Some(crate::flows::api::decl::LimitsSpec::default()),
            permissions: AgentPermissions {
                followup: PermissionScope::ProjectAgents,
                cancel: PermissionScope::ProjectAgents,
                terminal: PermissionScope::ProjectAgents,
                lifecycle: PermissionScope::ProjectAgents,
                delete: PermissionScope::Deny,
                board_access: BoardAccess::Admin,
                own_project_board: true,
                visible_boards: Default::default(),
                worktrees: true,
                land: true,
                ..AgentPermissions::default()
            },
            host_commands: Vec::new(),
            mode: FlowMode::On,
            agent_override: None,
            index: 1,
            wait_deadline_ms: None,
            now_ms: crate::clock::unix_ms(),
        }
    }

    pub(super) async fn execute(&self, ctx: &RunContext, name: &str, args: Json) -> Executed {
        self.executor.execute(ctx, &call(name, args)).await
    }

    /// A call that must finish with a value.
    pub(super) async fn value(&self, ctx: &RunContext, name: &str, args: Json) -> Json {
        value(self.execute(ctx, name, args).await)
    }

    /// A call that must fail; its message.
    pub(super) async fn error(&self, ctx: &RunContext, name: &str, args: Json) -> String {
        error(self.execute(ctx, name, args).await)
    }

    pub(super) async fn check(
        &self,
        ctx: &RunContext,
        name: &str,
        args: Json,
        spec: &WaitSpec,
    ) -> Checked {
        self.executor
            .check(ctx, &call(name, args), spec, None)
            .await
    }

    /// A card created by the host on the project board, in `column` (a role).
    pub(super) async fn card(&self, title: &str, column: &str) -> values::Card {
        let mut ctx = self.ctx();
        ctx.index = 900 + u32::try_from(title.len()).unwrap();
        ctx.run = format!("setup-{title}");
        let card = self
            .value(
                &ctx,
                "card.create",
                json!({"title": title, "column": column}),
            )
            .await;
        serde_json::from_value(card).unwrap()
    }

    pub(super) async fn task(&self, id: &str) -> crate::tasks::Task {
        self.app
            .sessions
            .task_store()
            .task_any_async(id)
            .await
            .unwrap()
            .unwrap()
    }
}

pub(super) fn call(name: &str, args: Json) -> Call {
    Call {
        name: name.into(),
        args,
    }
}

#[track_caller]
pub(super) fn value(executed: Executed) -> Json {
    match executed {
        Executed::Done(Outcome::Value(value)) => value,
        other => panic!("expected a value, got {other:?}"),
    }
}

#[track_caller]
pub(super) fn error(executed: Executed) -> String {
    match executed {
        Executed::Done(Outcome::Error(error)) => error,
        other => panic!("expected an error, got {other:?}"),
    }
}

#[track_caller]
pub(super) fn ready(checked: Checked) -> Json {
    match checked {
        Checked::Ready(Outcome::Value(value)) => value,
        other => panic!("expected a ready value, got {other:?}"),
    }
}

pub(super) fn agent_ref(name: &str, id: &str) -> Json {
    json!({"$ref": "agent", "id": id, "name": name})
}

// ── Dispatch, retries, dry runs, cancellation ──────────────────────────

#[test]
fn reads_waits_and_board_edits_are_repeatable_and_other_effects_are_not() {
    let executor = DaemonExecutor::new(
        &crate::application::test_application(Config::default()),
        FakeRuns::default(),
    );
    let repeatable = |name: &str| executor.repeatable(&call(name, Json::Null));
    for name in [
        "card.get",
        "card.update",
        "card.comment",
        "task.get",
        "task.wait",
        "worker.result",
        "worktree.get",
        "prompt",
        "wait_all",
        "wait_event",
        "sleep",
        "run.wait",
    ] {
        assert!(repeatable(name), "{name}");
    }
    for name in [
        "task.send",
        "task.followup",
        "worker.spawn",
        "flows.start",
        "agent.prompt",
        "worktree.rebase",
        "worktree.land",
        "worktree.remove",
        "checks.run",
        "ask.host",
        "host.run",
        "no.such_call",
    ] {
        assert!(!repeatable(name), "{name}");
    }
}

#[tokio::test]
async fn an_unknown_call_or_malformed_arguments_are_errors() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    assert!(
        fixture
            .error(&ctx, "card.explode", json!({}))
            .await
            .contains("unknown call card.explode")
    );
    assert!(
        fixture
            .error(&ctx, "card.get", json!({"id": 3}))
            .await
            .contains("malformed arguments")
    );
    assert!(
        fixture
            .error(&ctx, "sleep", json!({"duration": "soon"}))
            .await
            .contains("duration")
    );
}

#[tokio::test]
async fn a_dry_run_reads_for_real_and_answers_writes_with_placeholders() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Real", "ready").await;
    let mut ctx = fixture.ctx();
    ctx.mode = FlowMode::DryRun;
    ctx.index = 7;

    // Reads execute.
    let read = fixture
        .value(&ctx, "card.get", json!({"key": card.key}))
        .await;
    assert_eq!(read["title"], "Real");

    // A write touches nothing and says what it would have done.
    let update = fixture
        .value(
            &ctx,
            "card.update",
            json!({"cards": [card.key], "column": "review", "comment": "hi"}),
        )
        .await;
    assert_eq!(update[0]["column"], "review");
    assert!(
        update[0]["$dry_run"]
            .as_str()
            .unwrap()
            .contains("would update")
    );
    let after = fixture
        .value(&fixture.ctx(), "card.get", json!({"key": card.key}))
        .await;
    assert_eq!(after["column"], "ready");

    // A task sent with wait=True is answered done at once, its declared fields filled.
    let sent = fixture
        .value(
            &ctx,
            "worker.spawn",
            json!({"template": "reviewer", "task": "Review", "wait": false,
                   "result": {"verdict": ["approve", "changes"], "notes": "text"}}),
        )
        .await;
    let task = sent["task"]["id"].as_str().unwrap().to_owned();
    assert!(task.starts_with(dry::PREFIX));
    let result = fixture
        .value(&ctx, "worker.result", json!({"task": task}))
        .await;
    assert_eq!(result, json!({"notes": "", "verdict": "approve"}));
    // A waited follow-up on it answers the same fields.
    let followed = fixture
        .value(
            &ctx,
            "task.followup",
            json!({"task": task, "text": "Again", "wait": true}),
        )
        .await;
    assert_eq!(followed["fields"], result);
    let waited = fixture
        .value(
            &ctx,
            "task.send",
            json!({"to": "agent", "text": "Fix", "wait": true}),
        )
        .await;
    assert_eq!(
        (waited["status"].as_str(), waited["ok"].as_bool()),
        (Some("done"), Some(true))
    );
    assert!(
        fixture
            .app
            .sessions
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );

    // A child run started in a dry run has ended as soon as it is asked.
    let run = fixture
        .value(&ctx, "flows.start", json!({"flow": "child", "inputs": {}}))
        .await;
    let outcome = fixture
        .value(&ctx, "run.wait", json!({"run": run["id"]}))
        .await;
    assert_eq!(outcome["ok"], true);
    assert!(fixture.executor.runs.started.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_dry_run_is_refused_where_the_real_run_would_be() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Real", "ready").await;
    let mut ctx = fixture.ctx();
    ctx.mode = FlowMode::DryRun;
    ctx.permissions.land = false;
    ctx.permissions.board_access = crate::config::BoardAccess::Read;
    ctx.permissions.followup = PermissionScope::Deny;
    ctx.host_commands = vec!["echo".into()];
    for (name, args, expected) in [
        ("host.run", json!({"command": "rm"}), "`host_commands: rm`"),
        (
            "host.run",
            json!({"command": "echo", "env": {"PATH": "/tmp"}}),
            "may not set PATH",
        ),
        ("worktree.land", json!({"worktree": TREE}), "`land`"),
        (
            "card.create",
            json!({"title": "New"}),
            "board_access: write",
        ),
        (
            "card.comment",
            json!({"cards": [card.key], "text": "hi"}),
            "board_access: write",
        ),
        // Linking the new worktree to cards writes the board, as live creation does.
        (
            "worktree.create",
            json!({"name": "linked", "cards": [card.key]}),
            "board_access: write",
        ),
        (
            "task.send",
            json!({"to": "other", "text": "Fix"}),
            "`followup`",
        ),
        (
            "agent.prompt",
            json!({"agent": "other", "text": "Hi"}),
            "`followup`",
        ),
    ] {
        let refused = fixture.error(&ctx, name, args).await;
        assert!(refused.contains(expected), "{name}: {refused}");
    }
    // What the real run allows, the dry run answers with a placeholder; a placeholder from
    // an earlier dry write passes the checks of the next.
    let mut ctx = fixture.ctx();
    ctx.mode = FlowMode::DryRun;
    ctx.host_commands = vec!["echo".into()];
    let ran = fixture
        .value(&ctx, "host.run", json!({"command": "echo", "args": ["hi"]}))
        .await;
    assert!(
        ran["$dry_run"]
            .as_str()
            .unwrap()
            .contains("would run echo hi")
    );
    let worker = fixture
        .value(
            &ctx,
            "worker.spawn",
            json!({"template": "reviewer", "task": "Review"}),
        )
        .await;
    let sent = fixture
        .value(
            &ctx,
            "task.send",
            json!({"to": {"$ref": "agent", "id": worker["agent"]["id"], "name": "w"}, "text": "More"}),
        )
        .await;
    assert!(sent["$dry_run"].is_string());
    let created = fixture
        .value(&ctx, "card.create", json!({"title": "New"}))
        .await;
    let commented = fixture
        .value(
            &ctx,
            "card.comment",
            json!({"cards": [created["id"]], "text": "hi"}),
        )
        .await;
    assert!(commented["$dry_run"].is_string());
    // Without cards, read-only board access is enough for a worktree.
    ctx.permissions.board_access = crate::config::BoardAccess::Read;
    let created = fixture
        .value(&ctx, "worktree.create", json!({"name": "plain"}))
        .await;
    assert!(created["$dry_run"].is_string());
}

#[tokio::test]
async fn cancelling_a_run_cancels_its_open_tasks_and_withdraws_its_decisions() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.index = 7;
    let Executed::Wait { effect, .. } = fixture
        .execute(
            &ctx,
            "ask.host",
            json!({"text": "Ship it?", "comment": "optional"}),
        )
        .await
    else {
        panic!("expected a decision wait");
    };
    let asked = effect["decision"].as_str().unwrap().to_owned();
    ctx.index = 1;
    let open = fixture
        .value(&ctx, "task.send", json!({"to": "agent", "text": "Open"}))
        .await;
    let finished = fixture
        .value(
            &ctx,
            "task.send",
            json!({"to": "agent", "text": "Finished"}),
        )
        .await;
    let finished = finished["id"].as_str().unwrap().to_owned();
    let id = finished.clone();
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| {
            tasks.update_gated(
                AGENT,
                crate::tasks::Writer::Daemon,
                &id,
                crate::tasks::Status::Done,
                Some("ok".into()),
                None,
                None,
            )
        })
        .await
        .unwrap();
    // Another sender's task stays open.
    let theirs = fixture
        .app
        .sessions
        .create_task_with(
            crate::tasks::Participant::named("host".into()),
            crate::tasks::Participant {
                name: "agent".into(),
                identity: AGENT.into(),
            },
            "Theirs".into(),
            None,
            Default::default(),
        )
        .await
        .unwrap();

    fixture.executor.cancel(&ctx).await.unwrap();
    // Repeated cleanup finds nothing left to do.
    fixture.executor.cancel(&ctx).await.unwrap();

    let status = async |id: &str| fixture.task(id).await.status;
    assert_eq!(
        status(open["id"].as_str().unwrap()).await,
        crate::tasks::Status::Canceled
    );
    assert_eq!(status(&finished).await, crate::tasks::Status::Done);
    assert_eq!(status(&theirs.id).await, crate::tasks::Status::Queued);
    let decision = fixture
        .app
        .services
        .decisions
        .get(&asked)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        decision.state,
        crate::flows::store::DecisionState::Withdrawn
    );
}

#[path = "deliver_dry_tests.rs"]
mod deliver_dry;

#[path = "child_runs_tests.rs"]
mod child_runs;
