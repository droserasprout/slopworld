//! Check runs end to end on a real repository, with commands run unsandboxed: which checks
//! are needed, the verdicts, the tree a run vouches for, the slot, and cancellation.
use super::*;
use crate::config::{Config, SessionCfg};
use crate::test_support::run_git;
use crate::worktrees::Store as WorktreeStore;
use std::time::Instant;

const PROJECT: &str = "2222222222222222";
const TREE: &str = "1111111111111111";

struct Fixture {
    app: Application,
    path: PathBuf,
}

fn check(name: &str, command: &str, paths: &[&str]) -> CheckCfg {
    CheckCfg {
        name: name.into(),
        command: command.into(),
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
        timeout_s: 30,
        network: false,
    }
}

impl Fixture {
    /// A project with `checks` and one ready worktree `feature` that changed `web/a.txt`.
    async fn new(checks: Vec<CheckCfg>, sessions: Vec<SessionCfg>) -> Self {
        let root = crate::worktrees::tests::repo();
        let path = root.with_extension("trees").join("feature");
        std::fs::create_dir_all(&path).unwrap();
        let project = ProjectCfg {
            checks,
            ..ProjectCfg::at("repo", root.to_string_lossy().into_owned()).with_id(PROJECT)
        };
        let manager = crate::session::test_manager(Config {
            projects: vec![project],
            sessions,
            ..Default::default()
        });
        let base = run_git(&root, &["rev-parse", "HEAD"]).trim().to_owned();
        crate::worktrees::allocate(&root, &path, "feature", &base)
            .await
            .unwrap();
        manager
            .save_worktrees(&WorktreeStore {
                worktrees: vec![Worktree {
                    id: TREE.into(),
                    project_id: PROJECT.into(),
                    name: "feature".into(),
                    path: path.to_string_lossy().into_owned(),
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
        std::fs::create_dir_all(path.join("web")).unwrap();
        std::fs::write(path.join("web/a.txt"), "a").unwrap();
        run_git(&path, &["add", "web/a.txt"]);
        run_git(&path, &["commit", "-qm", "Change web"]);
        Self {
            app: Application::from_runtime(&manager),
            path,
        }
    }

    async fn start(&self, check: &str) -> Result<Started> {
        self.start_as(check, crate::flows::events::Actor::Host)
            .await
    }

    async fn start_as(&self, check: &str, actor: crate::flows::events::Actor) -> Result<Started> {
        Checks::new(&self.app)
            .start(StartRequest {
                project: "repo".into(),
                worktree: "feature".into(),
                check: check.into(),
                trigger: Trigger::Manual,
                only_worktree: None,
                actor,
            })
            .await
    }

    async fn settled(&self, id: &str) -> CheckRun {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let run = Checks::new(&self.app).get(id).await.unwrap();
            if run.status.is_terminal() {
                return run;
            }
            assert!(Instant::now() < deadline, "run {id} never ended: {run:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test]
async fn needed_checks_run_and_a_clean_pass_vouches_for_its_tree() {
    let fixture = Fixture::new(
        vec![
            check("client", "echo client ok", &["web/"]),
            check("daemon", "true", &["slopd/"]),
        ],
        Vec::new(),
    )
    .await;
    let started = fixture.start("").await.unwrap();
    assert_eq!(started.not_needed, ["daemon"]);
    assert_eq!(started.runs.len(), 1);
    assert_eq!(started.runs[0].status, RunStatus::Queued);
    let run = fixture.settled(&started.runs[0].id).await;
    assert_eq!(run.status, RunStatus::Passed, "{run:?}");
    assert_eq!(run.exit, Some(0));
    assert_eq!(
        run.head,
        run_git(&fixture.path, &["rev-parse", "HEAD"]).trim()
    );
    assert_eq!(
        run.tree,
        run_git(&fixture.path, &["rev-parse", "HEAD^{tree}"]).trim()
    );
    assert_eq!(run.tail, "client ok\n");
    assert_eq!(
        run.command_sha,
        crate::checks::command_sha("echo client ok")
    );
    let (log, _) = Checks::new(&fixture.app).log(&run.id).await.unwrap();
    assert_eq!(log, "client ok\n");
    // Naming a check runs it even when nothing it watches changed.
    let named = fixture.start("daemon").await.unwrap();
    assert_eq!(named.runs.len(), 1);
    assert!(named.not_needed.is_empty());
    let listed = Checks::new(&fixture.app)
        .list("repo", "feature")
        .await
        .unwrap();
    assert_eq!(listed.first().map(|run| run.check.as_str()), Some("daemon"));
}

#[tokio::test]
async fn a_check_that_edits_tracked_files_fails_and_a_dirty_run_vouches_for_no_tree() {
    let fixture = Fixture::new(
        vec![
            check("edit", "echo changed > web/a.txt", &[]),
            check("plain", "true", &[]),
        ],
        Vec::new(),
    )
    .await;
    let edit = fixture.start("edit").await.unwrap();
    let run = fixture.settled(&edit.runs[0].id).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.detail, "check changed tracked files");
    // The worktree is now dirty: a pass there names its HEAD but no tree.
    let plain = fixture.start("plain").await.unwrap();
    let run = fixture.settled(&plain.runs[0].id).await;
    assert_eq!(run.status, RunStatus::Passed);
    assert!(run.tree.is_empty(), "{run:?}");
    assert!(!run.head.is_empty());
}

#[tokio::test]
async fn a_check_that_rewrites_an_already_changed_file_fails() {
    let fixture = Fixture::new(
        vec![
            check("format", "echo formatted > web/a.txt", &[]),
            check("read", "cat web/a.txt", &[]),
        ],
        Vec::new(),
    )
    .await;
    std::fs::write(fixture.path.join("web/a.txt"), "dirty before").unwrap();
    let read = fixture.start("read").await.unwrap();
    let read = fixture.settled(&read.runs[0].id).await;
    assert_eq!(read.status, RunStatus::Passed, "{read:?}");
    let format = fixture.start("format").await.unwrap();
    let format = fixture.settled(&format.runs[0].id).await;
    assert_eq!(format.status, RunStatus::Failed, "{format:?}");
    assert_eq!(format.detail, "check changed tracked files");
}

#[tokio::test]
async fn the_tracked_state_covers_staged_renamed_linked_and_deleted_files() {
    let repo = crate::worktrees::tests::repo();
    std::fs::write(repo.join("old name.txt"), "content\n".repeat(20)).unwrap();
    std::fs::write(repo.join("gone.txt"), "gone").unwrap();
    std::os::unix::fs::symlink("one", repo.join("link")).unwrap();
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-qm", "Files"]);
    run_git(&repo, &["mv", "old name.txt", "new name.txt"]);
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    let relink = |target: &str| {
        std::fs::remove_file(repo.join("link")).unwrap();
        std::os::unix::fs::symlink(target, repo.join("link")).unwrap();
    };
    relink("two");
    let before = tree::snapshot(&repo).await.unwrap();
    assert_eq!(before, tree::snapshot(&repo).await.unwrap());
    relink("six");
    let relinked = tree::snapshot(&repo).await.unwrap();
    assert_ne!(before.contents, relinked.contents);
    std::fs::write(repo.join("new name.txt"), "first edit").unwrap();
    let edited = tree::snapshot(&repo).await.unwrap();
    std::fs::write(repo.join("new name.txt"), "other edit").unwrap();
    let again = tree::snapshot(&repo).await.unwrap();
    assert_eq!(edited.tracked, again.tracked);
    assert_ne!(edited.contents, again.contents);
    std::fs::remove_dir_all(repo).unwrap();
}

#[tokio::test]
async fn the_tracked_state_covers_a_file_whose_name_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let repo = crate::worktrees::tests::repo();
    let file = repo.join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
    std::fs::write(&file, "committed").unwrap();
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-qm", "A Latin-1 name"]);
    std::fs::write(&file, "first edit").unwrap();
    let edited = tree::snapshot(&repo).await.unwrap();
    std::fs::write(&file, "other edit").unwrap();
    let again = tree::snapshot(&repo).await.unwrap();
    assert_eq!(edited.tracked, again.tracked);
    assert_ne!(edited.contents, again.contents);
    std::fs::remove_dir_all(repo).unwrap();
}

#[tokio::test]
async fn one_slot_runs_checks_one_after_another_and_a_queued_run_can_be_canceled() {
    let fixture = Fixture::new(
        vec![
            check("first", "sleep 0.3", &[]),
            check("second", "sleep 0.3", &[]),
            check("third", "true", &[]),
        ],
        Vec::new(),
    )
    .await;
    let first = fixture.start("first").await.unwrap().runs.remove(0);
    let second = fixture.start("second").await.unwrap().runs.remove(0);
    let third = fixture.start("third").await.unwrap().runs.remove(0);
    assert!(Checks::new(&fixture.app).cancel(&third.id).await);
    let first = fixture.settled(&first.id).await;
    let second = fixture.settled(&second.id).await;
    assert_eq!(
        (first.status, second.status),
        (RunStatus::Passed, RunStatus::Passed)
    );
    assert!(second.started_ms >= first.ended_ms, "{first:?} {second:?}");
    let third = fixture.settled(&third.id).await;
    assert_eq!(third.status, RunStatus::Canceled);
    assert_eq!(third.detail, "canceled while queued");
    assert!(!Checks::new(&fixture.app).cancel(&third.id).await);
}

#[tokio::test]
async fn a_worktree_moves_only_when_no_check_waits_or_runs_on_it() {
    let checks = vec![check("slow", "sleep 30", &[])];
    let fixture = Fixture::new(checks, Vec::new()).await;
    let worktrees = crate::application::worktrees::Worktrees::new(&fixture.app);
    let rename = || worktrees.rename_worktree("repo".into(), TREE.into(), "renamed".into());
    let started = fixture.start("").await.unwrap();
    let refused = rename().await.unwrap_err().to_string();
    assert!(
        refused.contains("queued or running checks: slow"),
        "{refused}"
    );
    // Renaming the project would move its worktrees too.
    let projects = crate::application::projects::Projects::new(&fixture.app);
    let mut project = projects.projects().await.remove(0).config;
    project.name = "other".into();
    let refused = projects.update_project("repo", project).await.unwrap_err();
    assert!(
        refused.to_string().contains("queued or running checks"),
        "{refused:#}"
    );
    assert!(fixture.path.exists());

    Checks::new(&fixture.app).cancel(&started.runs[0].id).await;
    fixture.settled(&started.runs[0].id).await;
    let renamed = rename().await.unwrap();
    assert!(!fixture.path.exists());
    // A run queued now finds the worktree where it is.
    let again = Checks::new(&fixture.app)
        .start(StartRequest {
            project: "repo".into(),
            worktree: renamed.id,
            check: "slow".into(),
            trigger: Trigger::Manual,
            only_worktree: None,
            actor: crate::flows::events::Actor::Host,
        })
        .await
        .unwrap();
    Checks::new(&fixture.app).cancel(&again.runs[0].id).await;
    let ended = fixture.settled(&again.runs[0].id).await;
    assert_eq!(ended.status, RunStatus::Canceled, "{ended:?}");
}

#[tokio::test]
async fn a_request_dropped_while_its_run_is_queued_leaves_a_run_that_ends() {
    let fixture = Fixture::new(vec![check("quick", "true", &[])], Vec::new()).await;
    let checks = Checks::new(&fixture.app);
    {
        // Queueing cannot get past registering the run's cancel sender, and holds the store
        // from before the record is written: once the store is held, the run is between them.
        let _registering = checks.state().cancels.lock().await;
        let start = fixture.start("");
        tokio::pin!(start);
        while checks.state().store.try_lock().is_ok() {
            assert!(futures::poll!(start.as_mut()).is_pending());
            tokio::task::yield_now().await;
        }
    }
    let runs = checks.worktree_runs(PROJECT, TREE).await;
    assert_eq!(runs.len(), 1);
    let ended = fixture.settled(&runs[0].id).await;
    assert_eq!(ended.status, RunStatus::Passed, "{ended:?}");
    let worktrees = crate::application::worktrees::Worktrees::new(&fixture.app);
    worktrees
        .rename_worktree("repo".into(), TREE.into(), "renamed".into())
        .await
        .unwrap();
}

#[tokio::test]
async fn refusals_name_what_is_missing() {
    let none = Fixture::new(Vec::new(), Vec::new()).await;
    let error = none.start("").await.unwrap_err().to_string();
    assert!(error.contains("has no checks"), "{error}");
    let fixture = Fixture::new(vec![check("client", "true", &[])], Vec::new()).await;
    let error = fixture.start("other").await.unwrap_err().to_string();
    assert!(error.contains("has no check other"), "{error}");
    let confined = Checks::new(&fixture.app)
        .start(StartRequest {
            project: "repo".into(),
            worktree: "feature".into(),
            check: String::new(),
            trigger: Trigger::Manual,
            only_worktree: Some("elsewhere".into()),
            actor: crate::flows::events::Actor::Host,
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(
        confined.contains("only on the worktree it is attached to"),
        "{confined}"
    );
    let main = Checks::new(&fixture.app)
        .start(StartRequest {
            project: "repo".into(),
            worktree: "main".into(),
            check: String::new(),
            trigger: Trigger::Manual,
            only_worktree: None,
            actor: crate::flows::events::Actor::Host,
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(main.contains("checks run on worktrees"), "{main}");
}

/// The workspace events once `count` have been appended: a run's record is saved before
/// its event.
async fn flow_events(app: &Application, count: usize) -> Vec<crate::flows::events::WorkspaceEvent> {
    use crate::flows::events::EventSource;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let events = app
            .services
            .flow_events
            .workspace
            .read_after(0, 100)
            .unwrap();
        if events.len() >= count {
            return events;
        }
        assert!(Instant::now() < deadline, "only {events:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Each run's event names who queued it: here a scoped agent and a flow run, whose run is
/// also the event's cause.
#[tokio::test]
async fn a_finished_run_appends_check_finished_with_its_verdict() {
    use crate::flows::events::{Actor, Cause, EventKind};
    let fixture = Fixture::new(
        vec![check("pass", "true", &[]), check("fail", "false", &[])],
        Vec::new(),
    )
    .await;
    let agent = Actor::Agent {
        id: "3333333333333333".into(),
        name: "lead".into(),
    };
    let run = Actor::Run {
        flow: "deliver".into(),
        run: "r1".into(),
    };
    let passed = fixture
        .start_as("pass", agent.clone())
        .await
        .unwrap()
        .runs
        .remove(0);
    fixture.settled(&passed.id).await;
    let failed = fixture
        .start_as("fail", run.clone())
        .await
        .unwrap()
        .runs
        .remove(0);
    fixture.settled(&failed.id).await;
    let events = flow_events(&fixture.app, 2).await;
    assert!(events.iter().all(|event| event.project == PROJECT));
    let actors: Vec<_> = events
        .iter()
        .map(|event| (event.actor.clone(), event.cause.clone()))
        .collect();
    assert_eq!(
        actors,
        [
            (agent, None),
            (
                run,
                Some(Cause {
                    flow: "deliver".into(),
                    run: "r1".into()
                })
            )
        ]
    );
    let finished: Vec<_> = events.into_iter().map(|event| event.kind).collect();
    assert_eq!(
        finished,
        [
            EventKind::CheckFinished {
                run: passed.id,
                worktree: TREE.into(),
                check: "pass".into(),
                status: "passed".into(),
                passed: true,
            },
            EventKind::CheckFinished {
                run: failed.id,
                worktree: TREE.into(),
                check: "fail".into(),
                status: "failed".into(),
                passed: false,
            },
        ]
    );
}
