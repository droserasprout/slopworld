//! The finish gate end to end on a real repository with unsandboxed check runs: the gated
//! finish, each way a round settles, skipping, and canceling a round.
use super::*;
use crate::config::{CheckCfg, Config, FinishGate, ProjectCfg, SessionCfg};
use crate::tasks::Participant;
use crate::test_support::run_git;
use crate::worktrees::WorktreePhase;
use std::path::PathBuf;
use std::sync::Arc;

const PROJECT: &str = "2222222222222222";
const TREE: &str = "1111111111111111";
const STATE: &str = "3333333333333333";

struct Fixture {
    _manager: Arc<crate::session::SessionRuntime>,
    app: Application,
    root: PathBuf,
    trees: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.root));
        drop(std::fs::remove_dir_all(&self.trees));
    }
}

impl Fixture {
    /// A project gated with `retries` and one check running `command`, and a worker
    /// session in its worktree `feature`, which has a commit.
    async fn new(command: &str, retries: u32, enabled: bool, worktree: &str) -> Self {
        let root = crate::worktrees::tests::repo();
        let trees = root.with_extension("trees");
        let path = trees.join("feature");
        std::fs::create_dir_all(&path).unwrap();
        let project = ProjectCfg {
            worktree_root: trees.to_string_lossy().into_owned(),
            checks: vec![CheckCfg {
                name: "client".into(),
                command: command.into(),
                paths: Vec::new(),
                timeout_s: 60,
                network: false,
            }],
            finish_gate: FinishGate { enabled, retries },
            ..ProjectCfg::at("repo", root.to_string_lossy().into_owned()).with_id(PROJECT)
        };
        let mut worker = SessionCfg::named("worker");
        worker.project = "repo".into();
        worker.worktree = worktree.into();
        worker.state_id = STATE.into();
        worker.worker = true;
        let manager = crate::session::test_manager(Config {
            projects: vec![project],
            sessions: vec![worker],
            ..Default::default()
        });
        crate::worktrees::tests::ready_feature(&manager, &root, &path, PROJECT, TREE).await;
        std::fs::write(path.join("feature.txt"), "feature").unwrap();
        run_git(&path, &["add", "feature.txt"]);
        run_git(&path, &["commit", "-qm", "Add the feature"]);
        let app = Application::from_runtime(&manager);
        Self {
            _manager: manager,
            app,
            root,
            trees,
        }
    }

    async fn task(&self) -> Task {
        self.worker_task(false).await
    }

    async fn worker_task(&self, raw: bool) -> Task {
        self.app
            .sessions
            .task_store()
            .run(move |tasks| {
                tasks.create_with(
                    Participant::named("host".into()),
                    worker(),
                    "Build it".into(),
                    Some(crate::tasks::WorkerTask {
                        session: "worker".into(),
                        parent: "host".into(),
                        durable: true,
                    }),
                    crate::tasks::TaskOptions {
                        raw,
                        ..Default::default()
                    },
                )
            })
            .await
            .unwrap()
    }

    async fn finish(&self, id: &str, skip: Option<&str>) -> Option<Task> {
        FinishGates::new(&self.app)
            .finish(
                &worker(),
                id,
                Some("Built it.".into()),
                skip.map(Into::into),
                None,
            )
            .await
            .unwrap()
    }

    async fn get(&self, id: &str) -> Task {
        self.app
            .sessions
            .task_store()
            .task_any_async(id)
            .await
            .unwrap()
            .unwrap()
    }

    /// The data directory of the task records.
    fn data(&self) -> PathBuf {
        self._manager.cfg_path().parent().unwrap().join("data")
    }

    fn record(&self, id: &str) -> PathBuf {
        self.data().join("tasks").join(format!("{id}.toml"))
    }

    /// `task` failed because its round could not be recorded: the reason is on disk, and
    /// the round's one run ended without a verdict.
    async fn assert_unrecorded(&self, task: &Task) {
        let saved = crate::tasks::Tasks::load_records(&self.data())
            .unwrap()
            .get_any(&task.id)
            .unwrap();
        assert_eq!(saved.status, Status::Failed);
        let note = saved.note.unwrap();
        assert!(
            note.starts_with("Built it.\n\nChecks did not run: injected persistence failure"),
            "{note}"
        );
        let gate = saved.gate.unwrap();
        assert!(gate.runs.is_empty(), "{gate:?}");
        assert!(gate.reason.contains("injected persistence failure"));
        let checks = Checks::new(&self.app);
        for _ in 0..1_200 {
            let runs = checks.worktree_runs(PROJECT, TREE).await;
            assert_eq!(runs.len(), 1);
            if runs[0].status.is_terminal() {
                assert_eq!(runs[0].status, RunStatus::Canceled);
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the round's run was not canceled");
    }

    /// Waits for the write that `fail_next_write` fails, then skips the pause before the
    /// next attempt.
    async fn write_failed(&self, id: &str) {
        let record = self.record(id);
        for _ in 0..1_200 {
            if !crate::paths::next_write_fails(&record) {
                tokio::time::sleep(Duration::from_millis(50)).await;
                tokio::time::pause();
                tokio::time::advance(super::super::one_shot::RETRY).await;
                tokio::time::resume();
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("task {id} was not written");
    }

    /// The task once it leaves `checking`.
    async fn settled(&self, id: &str) -> Task {
        for _ in 0..1_200 {
            let task = self.get(id).await;
            if task.status != Status::Checking {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("task {id} is still checking");
    }
}

fn worker() -> Participant {
    Participant {
        name: "worker".into(),
        identity: STATE.into(),
    }
}

#[tokio::test]
async fn passed_checks_settle_the_finish_with_the_result_and_the_verdict() {
    let fixture = Fixture::new("true", 2, true, TREE).await;
    let task = fixture.task().await;
    let checking = fixture.finish(&task.id, None).await.unwrap();
    assert_eq!(checking.status, Status::Checking);
    let gate = checking.gate.as_ref().unwrap();
    assert_eq!(gate.runs.len(), 1);
    assert_eq!(gate.project_id, PROJECT);
    assert_eq!(gate.worktree_id, TREE);
    let done = fixture.settled(&task.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.note);
    let note = done.note.unwrap();
    assert!(
        note.starts_with("Built it.\n\nChecks passed: client ("),
        "{note}"
    );
    let run = &checking.gate.unwrap().runs[0];
    let run = Checks::new(&fixture.app).get(run).await.unwrap();
    assert_eq!(run.trigger, Trigger::Finish);
}

#[tokio::test]
async fn failure_to_start_checks_fails_the_finish() {
    let fixture = Fixture::new("true", 2, true, TREE).await;
    let mut trees = fixture.app.workspace.configuration.records.worktrees();
    trees.worktrees[0].phase = WorktreePhase::Relocating;
    trees.worktrees[0].relocation = Some(crate::worktrees::RelocationIntent {
        source: trees.worktrees[0].path.clone(),
        destination: fixture.trees.join("moved").to_string_lossy().into_owned(),
    });
    fixture._manager.save_worktrees(&trees).await.unwrap();
    let task = fixture.task().await;
    let failed = fixture.finish(&task.id, None).await.unwrap();
    assert_eq!(failed.status, Status::Failed);
    let note = failed.note.unwrap();
    assert!(
        note.starts_with("Built it.\n\nChecks did not run:"),
        "{note}"
    );
    assert!(note.contains("relocating"), "{note}");
}

#[tokio::test]
async fn rearm_checks_the_recorded_worktree_after_the_recipient_disappears() {
    // Simulate a restart with a checking task and no session of its recipient.
    let fixture = Fixture::new("exit 1", 2, true, TREE).await;
    let task = fixture
        .app
        .sessions
        .task_store()
        .run(|tasks| {
            let recipient = Participant {
                name: "departed".into(),
                identity: "4444444444444444".into(),
            };
            let task = tasks.create_owned(
                Participant::named("host".into()),
                Participant {
                    name: recipient.name.clone(),
                    identity: recipient.identity.clone(),
                },
                "Build it".into(),
                Some(crate::tasks::WorkerTask {
                    session: recipient.name.clone(),
                    parent: "host".into(),
                    durable: false,
                }),
            )?;
            tasks.update_gated(
                &recipient.identity,
                &recipient.name,
                &task.id,
                Status::Checking,
                None,
                Some(Gate {
                    project_id: PROJECT.into(),
                    worktree_id: TREE.into(),
                    attempts: 1,
                    worker_exited: true,
                    finish_note: "Built it.".into(),
                    ..Default::default()
                }),
                None,
            )
        })
        .await
        .unwrap();
    FinishGates::new(&fixture.app).rearm().await;
    let failed = fixture.settled(&task.id).await;
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(failed.gate.unwrap().attempts, 1);
    assert!(
        failed
            .note
            .unwrap()
            .contains("Worker exited; checks failed: client exit 1.")
    );
    let runs = Checks::new(&fixture.app).worktree_runs(PROJECT, TREE).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, RunStatus::Failed);
}

#[tokio::test]
async fn raw_worker_turn_uses_the_failed_check_round() {
    let fixture = Fixture::new("exit 3", 0, true, TREE).await;
    let task = fixture.worker_task(true).await;
    for event in ["UserPromptSubmit", "Stop"] {
        Configuration::new(&fixture.app)
            .session_request(crate::application::worker_turn::handle(
                &fixture.app,
                worker(),
                crate::shared::wire::WorkerTurnReq {
                    task: task.id.clone(),
                    turn: "turn".into(),
                    event: event.into(),
                    message: "Built it.".into(),
                    ..Default::default()
                },
            ))
            .await
            .unwrap();
    }
    let done = fixture.settled(&task.id).await;
    assert!(done.note.unwrap().starts_with("Built it.\n\nChecks failed"));
    assert!(!done.gate.unwrap().passed);
}

#[tokio::test]
async fn failed_checks_without_retries_settle_done_with_the_output() {
    let fixture = Fixture::new("printf '\\033[31mboom\\033[0m\\n'; exit 3", 0, true, TREE).await;
    let task = fixture.task().await;
    fixture.finish(&task.id, None).await.unwrap();
    let done = fixture.settled(&task.id).await;
    assert_eq!(done.status, Status::Done);
    let note = done.note.unwrap();
    assert!(
        note.starts_with("Built it.\n\nChecks failed after 1 rounds: client exit 3."),
        "{note}"
    );
    // The escape sequences are gone; the output stays.
    assert!(
        note.ends_with("--- client (end of output) ---\nboom"),
        "{note}"
    );
}

#[tokio::test]
async fn a_failure_the_worker_cannot_receive_fails_the_task() {
    // The worker is configured but not running, so the round cannot go back to it.
    let fixture = Fixture::new("exit 1", 2, true, TREE).await;
    let task = fixture.task().await;
    fixture.finish(&task.id, None).await.unwrap();
    let mut failed = fixture.get(&task.id).await;
    for _ in 0..1_200 {
        if failed.status == Status::Failed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        failed = fixture.get(&task.id).await;
    }
    assert_eq!(failed.status, Status::Failed, "{:?}", failed.note);
    let gate = failed.gate.clone().unwrap();
    assert_eq!(gate.attempts, 1);
    // The gate failed this finish, so its record keeps why.
    assert!(
        gate.reason
            .starts_with("Checks failed and could not reach the worker:"),
        "{gate:?}"
    );
    let retried = failed
        .history
        .iter()
        .find(|update| update.status == Status::Working)
        .and_then(|update| update.note.clone())
        .unwrap();
    assert_eq!(retried, "Checks failed (attempt 1 of 2): client exit 1.");
    assert!(
        failed
            .note
            .unwrap()
            .starts_with("Checks failed and could not reach the worker:")
    );
}

/// The caller's connection closes right after the task became `checking`.
#[tokio::test]
async fn a_dropped_finish_still_runs_and_settles_its_round() {
    let fixture = Fixture::new("true", 2, true, TREE).await;
    let task = fixture.task().await;
    let (reached, release) = crate::test_support::pause(&fixture._manager.finish_round_pause);
    let gates = FinishGates::new(&fixture.app);
    let request = worker();
    let finish = gates.finish(&request, &task.id, None, None, None);
    tokio::select! {
        answered = finish => panic!("the finish ended before its round: {answered:?}"),
        () = reached.notified() => {}
    }
    assert_eq!(fixture.get(&task.id).await.status, Status::Checking);
    release.notify_one();
    let done = fixture.settled(&task.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.note);
    assert!(done.gate.unwrap().passed);
}

#[tokio::test]
async fn a_restart_delivers_the_failure_an_earlier_daemon_had_not() {
    // The worker is not running, so the delivery ends in the task's failure.
    let fixture = Fixture::new("exit 1", 2, true, TREE).await;
    let task = fixture.task().await;
    let id = task.id.clone();
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| {
            let gate = Gate {
                attempts: 1,
                hand_back: "Checks failed.".into(),
                ..Gate::default()
            };
            tasks.update_gated(
                STATE,
                "worker",
                &id,
                Status::Working,
                None,
                Some(gate),
                None,
            )
        })
        .await
        .unwrap();
    FinishGates::new(&fixture.app).rearm().await;
    let mut failed = fixture.get(&task.id).await;
    for _ in 0..1_200 {
        if failed.status == Status::Failed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        failed = fixture.get(&task.id).await;
    }
    assert_eq!(failed.status, Status::Failed, "{:?}", failed.note);
    let gate = failed.gate.unwrap();
    assert!(gate.reason.contains("could not reach the worker"));
    assert_eq!((gate.attempts, gate.hand_back.as_str()), (1, ""));
}

/// The delivery of an older finish's failure gives up late: the task it would fail is on a
/// newer finish, whose own first failure is pending.
#[tokio::test]
async fn a_late_undeliverable_failure_leaves_the_next_finish_alone() {
    let fixture = Fixture::new("exit 1", 2, true, TREE).await;
    let task = fixture.task().await;
    let failed = |round: &str| Gate {
        round: round.into(),
        attempts: 1,
        hand_back: format!("{round} failed."),
        ..Gate::default()
    };
    let mut older = task.clone();
    older.status = Status::Working;
    older.gate = Some(failed("round-1"));
    let (id, newer) = (task.id.clone(), failed("round-2"));
    let gate = Some(newer.clone());
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| {
            tasks.update_gated(STATE, "worker", &id, Status::Working, None, gate, None)
        })
        .await
        .unwrap();
    // The worker is not running.
    deliver_failure(&fixture.app, &older).await;
    let kept = fixture.get(&task.id).await;
    assert_eq!(kept.status, Status::Working, "{:?}", kept.note);
    assert_eq!(kept.gate, Some(newer));
}

#[tokio::test]
async fn runs_that_cannot_be_recorded_are_canceled_and_fail_the_finish() {
    let fixture = Fixture::new("sleep 30", 2, true, TREE).await;
    let task = fixture.task().await;
    let (reached, release) = crate::test_support::pause(&fixture._manager.finish_round_pause);
    // The task is `checking` on disk; the next write names its runs.
    let fault = async {
        reached.notified().await;
        crate::paths::fail_next_write(&fixture.record(&task.id));
        release.notify_one();
    };
    let (finished, ()) = tokio::join!(fixture.finish(&task.id, None), fault);
    let finished = finished.unwrap();
    assert_eq!(finished.status, Status::Failed);
    fixture.assert_unrecorded(&finished).await;
}

/// The same after a restart, where the task still names the runs of the stopped daemon.
#[tokio::test]
async fn a_restarted_round_that_cannot_be_recorded_fails_the_finish() {
    let fixture = Fixture::new("sleep 30", 2, true, TREE).await;
    let task = fixture.task().await;
    let id = task.id.clone();
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| {
            let gate = Gate {
                project_id: PROJECT.into(),
                worktree_id: TREE.into(),
                finish_note: "Built it.".into(),
                ..Gate::default()
            };
            let gate = Some(gate);
            tasks.update_gated(STATE, "worker", &id, Status::Checking, None, gate, None)?;
            tasks.set_gate_runs(&id, vec!["stopped".into()])
        })
        .await
        .unwrap();
    crate::paths::fail_next_write(&fixture.record(&task.id));
    FinishGates::new(&fixture.app).rearm().await;
    fixture
        .assert_unrecorded(&fixture.get(&task.id).await)
        .await;
}

#[tokio::test]
async fn a_worker_that_exited_while_checking_fails_on_failed_checks() {
    let fixture = Fixture::new("sleep 0.3; exit 1", 2, true, TREE).await;
    let task = fixture.task().await;
    fixture.finish(&task.id, None).await.unwrap();
    let id = task.id.clone();
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| tasks.fail_worker(&id, STATE, "exited".into()))
        .await
        .unwrap();
    let failed = fixture.settled(&task.id).await;
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(
        failed.gate.clone().unwrap().reason,
        "Worker exited; checks failed: client exit 1."
    );
    assert!(
        failed
            .note
            .unwrap()
            .contains("Worker exited; checks failed: client exit 1.")
    );
}

#[tokio::test]
async fn skipped_and_ungated_finishes_settle_at_once() {
    let fixture = Fixture::new("exit 1", 2, true, TREE).await;
    let task = fixture.task().await;
    let done = fixture.finish(&task.id, Some("docs only")).await.unwrap();
    assert_eq!(done.status, Status::Done);
    assert_eq!(
        done.note.as_deref(),
        Some("Built it.\n\nChecks skipped: docs only.")
    );
    assert_eq!(done.gate.unwrap().skipped, "docs only");
    // A revised result of a settled task is not gated again.
    assert!(fixture.finish(&task.id, None).await.is_none());

    // The original checkout has nothing to check.
    for worktree in ["", "main"] {
        let fixture = Fixture::new("exit 1", 2, true, worktree).await;
        let task = fixture.task().await;
        let done = fixture.finish(&task.id, None).await.unwrap();
        assert_eq!(done.status, Status::Done);
        assert_eq!(
            done.note.as_deref(),
            Some("Built it.\n\nChecks skipped: no worktree.")
        );
    }

    let fixture = Fixture::new("exit 1", 2, false, TREE).await;
    let task = fixture.task().await;
    assert!(fixture.finish(&task.id, None).await.is_none());
}

#[tokio::test]
async fn canceling_a_checking_task_cancels_its_runs() {
    let fixture = Fixture::new("sleep 30", 2, true, TREE).await;
    let task = fixture.task().await;
    let checking = fixture.finish(&task.id, None).await.unwrap();
    let ids = vec![task.id.clone()];
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| tasks.cancel_many("host", "host", &ids, true))
        .await
        .unwrap();
    let checks = Checks::new(&fixture.app);
    let run = &checking.gate.unwrap().runs[0];
    for _ in 0..1_200 {
        if checks.get(run).await.unwrap().status.is_terminal() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(checks.get(run).await.unwrap().status, RunStatus::Canceled);
    assert_eq!(fixture.get(&task.id).await.status, Status::Canceled);
}

#[tokio::test]
async fn a_followup_to_a_checking_task_stops_its_checks_and_an_undelivered_one_restarts_them() {
    let fixture = Fixture::new("sleep 1", 2, true, TREE).await;
    let task = fixture.task().await;
    let checking = fixture.finish(&task.id, None).await.unwrap();
    let store = || fixture.app.sessions.task_store();
    let id = task.id.clone();
    let reopened = store()
        .run(move |tasks| tasks.reopen_for_followup(&id, STATE, "host"))
        .await
        .unwrap()
        .unwrap();
    let checks = Checks::new(&fixture.app);
    let run = &checking.gate.unwrap().runs[0];
    for _ in 0..1_200 {
        if checks.get(run).await.unwrap().status.is_terminal() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Whether the run was canceled or had passed already, it settles nothing.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(fixture.get(&task.id).await.status, Status::Queued);

    // Nothing watches the round any more, so the restored task needs a new one.
    super::super::worker_tasks::undo_reopen(&fixture.app, &task.id, reopened).await;
    assert_eq!(fixture.get(&task.id).await.status, Status::Checking);
    let done = fixture.settled(&task.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.note);
    assert!(
        done.note
            .unwrap()
            .starts_with("Built it.\n\nChecks passed:")
    );
    assert_eq!(checks.worktree_runs(PROJECT, TREE).await.len(), 2);
}

/// The delivery fails at once, so the ended round's watcher still holds its runs when the
/// task is back in `checking`.
#[tokio::test]
async fn an_ended_round_settles_nothing_once_its_task_is_checking_again() {
    let fixture = Fixture::new("sleep 3", 0, true, TREE).await;
    let task = fixture.task().await;
    let old = fixture.finish(&task.id, None).await.unwrap().gate.unwrap();
    let id = task.id.clone();
    let reopened = fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| tasks.reopen_for_followup(&id, STATE, "host"))
        .await
        .unwrap()
        .unwrap();
    super::super::worker_tasks::undo_reopen(&fixture.app, &task.id, reopened).await;
    let passed = GateSettle::Passed("Checks passed: client.".into());
    let late = settle_round(&fixture.app, &task.id, &old.round, &old.runs, passed).await;
    assert!(late.unwrap().is_none());
    assert_eq!(fixture.get(&task.id).await.status, Status::Checking);

    // With no retries, a canceled run read as a failure would end the task without a pass.
    let done = fixture.settled(&task.id).await;
    assert!(done.gate.unwrap().passed, "{:?}", done.note);
    let runs = Checks::new(&fixture.app).worktree_runs(PROJECT, TREE).await;
    let ended = runs.iter().find(|run| run.id == old.runs[0]).unwrap();
    assert_eq!((runs.len(), ended.status), (2, RunStatus::Canceled));
}

/// A round whose checks are still starting when a follow-up reopens its task, and the
/// worker finishes again: the older round records no runs on the newer finish.
#[tokio::test]
async fn a_round_that_starts_late_leaves_the_next_finish_alone() {
    let fixture = Fixture::new("sleep 30", 2, true, TREE).await;
    let task = fixture.task().await;
    let on = |round: &str| Gate {
        round: round.into(),
        project_id: PROJECT.into(),
        worktree_id: TREE.into(),
        ..Gate::default()
    };
    let (id, first, next) = (task.id.clone(), on("round-1"), on("round-2"));
    let older = fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| {
            let mut finish = |gate| {
                let status = Status::Checking;
                tasks.update_gated(STATE, "worker", &id, status, None, Some(gate), None)
            };
            let older = finish(first)?;
            tasks.reopen_for_followup(&id, STATE, "host")?;
            tasks.update_gated(
                STATE,
                "worker",
                &id,
                Status::Checking,
                None,
                Some(next),
                None,
            )?;
            Ok(older)
        })
        .await
        .unwrap();
    FinishGates::new(&fixture.app).restart(older).await;
    let kept = fixture.get(&task.id).await;
    assert_eq!(kept.status, Status::Checking);
    assert_eq!(kept.gate, Some(on("round-2")));
}

#[test]
fn failure_output_keeps_the_last_lines_within_the_byte_limit() {
    let tail: String = (0..200).map(|line| format!("line {line}\n")).collect();
    let run = CheckRun {
        check: "client".into(),
        tail,
        ..CheckRun::default()
    };
    let text = failure_output(&[&run]);
    assert!(text.starts_with("\n\n--- client (end of output) ---\nline 120\n"));
    assert!(text.ends_with("line 199"));
    let wide = CheckRun {
        tail: "é".repeat(FAILURE_BYTES),
        ..run.clone()
    };
    let text = failure_output(&[&wide, &run]);
    assert!(text.len() <= FAILURE_BYTES + 200, "{}", text.len());
    assert_eq!(printable("a\u{1b}[1;31mb\u{1b}[0m\r\u{7}c"), "abc");
}

#[tokio::test]
async fn a_held_task_is_gated_with_the_project_gate_off_and_records_the_pass() {
    let fixture = Fixture::new("true", 1, false, TREE).await;
    let plain = fixture.task().await;
    // The project's gate is off: an ordinary task is not gated.
    assert!(fixture.finish(&plain.id, None).await.is_none());
    let held = fixture
        .app
        .sessions
        .task_store()
        .run(|tasks| {
            tasks.create_with(
                Participant::named("host".into()),
                worker(),
                "Build it".into(),
                None,
                crate::tasks::TaskOptions {
                    result: Vec::new(),
                    hold_gate: true,
                    ..Default::default()
                },
            )
        })
        .await
        .unwrap();
    let checking = fixture.finish(&held.id, None).await.unwrap();
    assert_eq!(checking.status, Status::Checking);
    let done = fixture.settled(&held.id).await;
    assert_eq!(done.status, Status::Done);
    assert!(done.gate.unwrap().passed);
}

#[tokio::test]
async fn checks_still_failing_after_the_retries_settle_done_without_a_pass() {
    let fixture = Fixture::new("false", 0, true, TREE).await;
    let task = fixture.task().await;
    fixture.finish(&task.id, None).await.unwrap();
    let done = fixture.settled(&task.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.note);
    assert!(!done.gate.unwrap().passed);
    // A skipped gate never counts as a pass.
    let skipped = fixture.task().await;
    let done = fixture.finish(&skipped.id, Some("docs")).await.unwrap();
    assert!(!done.gate.unwrap().passed);
}

/// The disk is full when the round's checks end, and has space again later.
#[tokio::test]
async fn a_verdict_that_cannot_be_saved_is_saved_later() {
    let gate = tempfile::tempdir().unwrap();
    let go = gate.path().join("go");
    let wait = format!("until [ -e '{}' ]; do sleep 0.05; done", go.display());
    let fixture = Fixture::new(&wait, 2, true, TREE).await;
    let task = fixture.task().await;
    let checking = fixture.finish(&task.id, None).await.unwrap();
    assert_eq!(checking.status, Status::Checking);
    // The round's runs are recorded: the next write is its verdict.
    crate::paths::fail_next_write(&fixture.record(&task.id));
    std::fs::write(&go, "").unwrap();
    fixture.write_failed(&task.id).await;
    let done = fixture.settled(&task.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.note);
    assert!(done.gate.unwrap().passed);
}

/// The same for a round that ends without a watcher: its checks did not start.
#[tokio::test]
async fn a_round_without_runs_whose_verdict_cannot_be_saved_settles_later() {
    let fixture = Fixture::new("true", 2, true, TREE).await;
    let task = fixture.task().await;
    let (reached, release) = crate::test_support::pause(&fixture._manager.finish_round_pause);
    let fault = async {
        reached.notified().await;
        // Without its checkout the check cannot start.
        std::fs::remove_dir_all(fixture.trees.join("feature")).unwrap();
        crate::paths::fail_next_write(&fixture.record(&task.id));
        release.notify_one();
    };
    let (finished, ()) = tokio::join!(fixture.finish(&task.id, None), fault);
    assert_eq!(finished.unwrap().status, Status::Checking);
    fixture.write_failed(&task.id).await;
    let failed = fixture.settled(&task.id).await;
    assert_eq!(failed.status, Status::Failed, "{:?}", failed.note);
    assert!(
        failed
            .gate
            .unwrap()
            .reason
            .starts_with("Checks did not run:")
    );
}

#[tokio::test]
async fn an_undeliverable_failure_that_cannot_be_saved_is_saved_later() {
    let fixture = Fixture::new("exit 1", 2, true, TREE).await;
    let task = fixture.task().await;
    let id = task.id.clone();
    let owed = fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| {
            let gate = Gate {
                round: "round-1".into(),
                attempts: 1,
                hand_back: "Checks failed.".into(),
                ..Gate::default()
            };
            let gate = Some(gate);
            tasks.update_gated(STATE, "worker", &id, Status::Working, None, gate, None)
        })
        .await
        .unwrap();
    crate::paths::fail_next_write(&fixture.record(&task.id));
    // The worker is not running.
    tokio::join!(
        deliver_failure(&fixture.app, &owed),
        fixture.write_failed(&task.id)
    );
    let failed = fixture.get(&task.id).await;
    assert_eq!(failed.status, Status::Failed, "{:?}", failed.note);
    assert_eq!(failed.gate.unwrap().hand_back, "");
}
