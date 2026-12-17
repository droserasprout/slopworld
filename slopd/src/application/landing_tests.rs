//! Landing end to end on a real repository: readiness blockers, the fast-forward, the
//! board record, cleanup, and a rerun after a crash.
use super::*;
use crate::application::boards::{Editor, WorktreeTarget};
use crate::config::{Config, ProjectCfg, SessionCfg};
use crate::shared::wire::{BoardEdit, ProjectBoard};
use crate::test_support::run_git;
use crate::worktrees::Store;
use std::sync::Arc;

const PROJECT: &str = "2222222222222222";
const TREE: &str = "1111111111111111";

struct Fixture {
    manager: Arc<crate::session::SessionRuntime>,
    app: Application,
    root: PathBuf,
    trees: PathBuf,
    path: PathBuf,
}

impl Fixture {
    /// A project at a fresh repository and one managed worktree `feature` with a commit.
    async fn new(sessions: Vec<SessionCfg>) -> Self {
        let root = crate::worktrees::tests::repo();
        let trees = root.with_extension("trees");
        let path = trees.join("feature");
        std::fs::create_dir_all(&path).unwrap();
        let project = ProjectCfg {
            worktree_root: trees.to_string_lossy().into_owned(),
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
            .save_worktrees(&Store {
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
        let app = Application::from_runtime(&manager);
        let fixture = Self {
            manager,
            app,
            root,
            trees,
            path,
        };
        fixture.commit("feature.txt", "Add the feature");
        fixture
    }

    fn commit(&self, file: &str, subject: &str) -> String {
        std::fs::write(self.path.join(file), subject).unwrap();
        run_git(&self.path, &["add", file]);
        run_git(&self.path, &["commit", "-qm", subject]);
        run_git(&self.path, &["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    }

    fn projects(&self) -> Vec<(String, String)> {
        vec![(PROJECT.into(), "repo".into())]
    }

    async fn edit(&self, edit: BoardEdit, head: &str) -> crate::shared::wire::BoardCatalog {
        let editor = Editor {
            author: "host".into(),
            worktrees: vec![WorktreeTarget {
                id: TREE.into(),
                name: "feature".into(),
                path: self.path.to_string_lossy().into_owned(),
                head: head.into(),
            }],
        };
        self.app
            .services
            .boards
            .run(self.projects(), Some((edit, editor)))
            .await
            .unwrap()
    }

    /// The project's board with one card, SW-1, linked to the worktree in `column`.
    async fn card(&self, column: usize) -> ProjectBoard {
        self.edit(
            BoardEdit {
                action: "enable-board".into(),
                board: PROJECT.into(),
                text: "repo".into(),
                prefix: "SW".into(),
                ..Default::default()
            },
            "",
        )
        .await;
        let board = self.board().await;
        self.edit(
            BoardEdit {
                action: "add-card".into(),
                board: PROJECT.into(),
                column: board.columns[column].id.clone(),
                text: "Feature".into(),
                ..Default::default()
            },
            "",
        )
        .await;
        self.edit(
            BoardEdit {
                action: "link".into(),
                board: PROJECT.into(),
                card: "SW-1".into(),
                kind: "worktree".into(),
                text: "feature".into(),
                ..Default::default()
            },
            run_git(&self.path, &["rev-parse", "HEAD"]).trim(),
        )
        .await;
        self.board().await
    }

    async fn board(&self) -> ProjectBoard {
        self.app
            .services
            .boards
            .read(self.projects(), crate::application::boards::Read::default())
            .await
            .unwrap()
            .boards
            .remove(0)
    }

    async fn land(&self, lander: Lander, options: LandOptions) -> LandReport {
        Landing::new(&self.app)
            .land(
                LandRequest {
                    project: "repo".into(),
                    selector: "feature".into(),
                    lander,
                    options,
                },
                || async { Ok(()) },
            )
            .await
            .unwrap()
    }

    fn main_head(&self) -> String {
        run_git(&self.root, &["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.trees));
        drop(std::fs::remove_dir_all(&self.root));
    }
}

fn host() -> Lander {
    Lander {
        name: crate::tasks::HOST.into(),
        root: true,
        cap: crate::credentials::Cap::Root,
    }
}

fn agent(name: &str) -> Lander {
    Lander {
        name: name.into(),
        root: false,
        cap: crate::credentials::Cap::Scoped(crate::credentials::AgentCredential {
            grantor: name.into(),
            sessions: Default::default(),
            level: crate::credentials::Level::Rw,
            revoked: Default::default(),
        }),
    }
}

fn codes(report: &LandReport) -> Vec<&str> {
    report.blockers.iter().map(|b| b.code).collect()
}

fn step<'a>(report: &'a LandReport, name: &str) -> &'a Step {
    report
        .steps
        .iter()
        .find(|step| step.name == name)
        .unwrap_or_else(|| panic!("no {name} step in {:?}", report.steps))
}

#[tokio::test]
async fn a_ready_worktree_lands_records_the_card_and_is_removed_with_its_branch() {
    let fixture = Fixture::new(Vec::new()).await;
    let tip = fixture.commit("more.txt", "Second step");
    fixture.card(2).await;
    let old = fixture.main_head();

    let dry = fixture
        .land(
            host(),
            LandOptions {
                dry_run: true,
                ..Default::default()
            },
        )
        .await;
    assert!(!dry.landed && dry.blockers.is_empty(), "{dry:?}");
    assert_eq!(dry.commits.len(), 2);
    assert_eq!(step(&dry, "fast_forward").state, StepState::Planned);
    assert_eq!(fixture.main_head(), old, "a dry run changes nothing");

    let report = fixture.land(host(), LandOptions::default()).await;
    assert!(report.landed, "{report:?}");
    assert_eq!(
        (report.from.as_str(), report.to.as_str()),
        (old.as_str(), tip.as_str())
    );
    assert_eq!(fixture.main_head(), tip);
    for name in ["check", "fast_forward", "board", "sweep", "remove"] {
        assert_eq!(step(&report, name).state, StepState::Ok, "{report:?}");
    }
    assert!(
        step(&report, "fast_forward")
            .calls
            .iter()
            .any(|c| c.argv.contains(&"merge".into()))
    );
    assert!(!fixture.path.exists());
    assert!(fixture.manager.worktree_records().worktrees.is_empty());
    let branches = run_git(&fixture.root, &["branch", "--list", "feature"]);
    assert!(
        branches.trim().is_empty(),
        "the branch survived: {branches}"
    );
    let board = fixture.board().await;
    let done = board.columns.iter().find(|c| c.role == "done").unwrap();
    let card = &done.cards[0];
    assert_eq!(card.key, "SW-1");
    let card = fixture
        .app
        .services
        .boards
        .read(
            fixture.projects(),
            crate::application::boards::Read {
                cards: vec!["SW-1".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .boards[0]
        .columns
        .iter()
        .flat_map(|c| &c.cards)
        .next()
        .cloned()
        .unwrap();
    assert!(
        card.comments[0].text.starts_with(&format!(
            "Landed {}..{} on master (2 commits)",
            old.get(..7).unwrap(),
            tip.get(..7).unwrap()
        )),
        "{:?}",
        card.comments
    );
}

#[tokio::test]
async fn any_dirty_or_untracked_file_in_the_checkout_refuses_the_land() {
    let fixture = Fixture::new(Vec::new()).await;
    std::fs::write(fixture.root.join("scratch.txt"), "mine").unwrap();
    let old = fixture.main_head();
    let report = fixture.land(host(), LandOptions::default()).await;
    assert!(!report.landed);
    assert_eq!(codes(&report), ["target_dirty"]);
    assert!(report.blockers[0].message.contains("scratch.txt"));
    assert_eq!(step(&report, "check").state, StepState::Refused);
    assert_eq!(fixture.main_head(), old);
    assert!(fixture.path.exists());
}

#[tokio::test]
async fn blockers_are_all_listed_and_only_root_overrides_the_checklist() {
    let fixture = Fixture::new(Vec::new()).await;
    fixture.card(2).await;
    fixture
        .edit(
            BoardEdit {
                action: "add-check".into(),
                board: PROJECT.into(),
                card: "SW-1".into(),
                text: "Write the docs".into(),
                ..Default::default()
            },
            "",
        )
        .await;
    std::fs::write(fixture.path.join("feature.txt"), "uncommitted").unwrap();
    let report = fixture.land(agent("lead"), LandOptions::default()).await;
    assert_eq!(codes(&report), ["dirty", "checklist_open"]);
    assert!(
        report.blockers.iter().all(|b| !b.overridable),
        "agents get no overrides"
    );
    run_git(&fixture.path, &["checkout", "--", "feature.txt"]);

    let refused = fixture.land(host(), LandOptions::default()).await;
    assert_eq!(codes(&refused), ["checklist_open"]);
    assert!(refused.blockers[0].overridable);
    assert!(refused.blockers[0].message.contains("Write the docs"));
    let forced = fixture
        .land(
            host(),
            LandOptions {
                force_checklist: true,
                ..Default::default()
            },
        )
        .await;
    assert!(forced.landed, "{forced:?}");
}

#[tokio::test]
async fn a_branch_that_moved_since_review_is_refused_until_reviewed_again() {
    let fixture = Fixture::new(Vec::new()).await;
    // Linked while in review: pinned at the first commit.
    let board = fixture.card(3).await;
    assert_eq!(board.columns[3].role, "review");
    fixture.commit("late.txt", "After review");
    let report = fixture.land(host(), LandOptions::default()).await;
    assert_eq!(codes(&report), ["review_moved"]);
    assert!(
        report.blockers[0].message.contains("1 new commit"),
        "{report:?}"
    );
    // Back to in progress and into review again pins the new head.
    let head = run_git(&fixture.path, &["rev-parse", "HEAD"]);
    for column in [2, 3] {
        fixture
            .edit(
                BoardEdit {
                    action: "move-card".into(),
                    board: PROJECT.into(),
                    card: "SW-1".into(),
                    column: board.columns[column].id.clone(),
                    ..Default::default()
                },
                head.trim(),
            )
            .await;
    }
    let report = fixture.land(host(), LandOptions::default()).await;
    assert!(report.landed, "{report:?}");
}

#[tokio::test]
async fn attached_sessions_and_unfinished_tasks_block_and_an_agent_cannot_land_its_own_checkout() {
    let mut worker = SessionCfg::named("worker");
    worker.project = "repo".into();
    worker.worktree = TREE.into();
    let fixture = Fixture::new(vec![worker]).await;
    fixture.card(2).await;
    let task = fixture
        .manager
        .task_store()
        .create_task("lead".into(), "worker".into(), "Build it".into())
        .await
        .unwrap();
    fixture
        .edit(
            BoardEdit {
                action: "link".into(),
                board: PROJECT.into(),
                card: "SW-1".into(),
                kind: "task".into(),
                text: task.id.clone(),
                ..Default::default()
            },
            "",
        )
        .await;
    let report = fixture.land(host(), LandOptions::default()).await;
    assert_eq!(codes(&report), ["task_running", "attached"]);
    assert!(report.blockers[1].message.contains("worker"));
    let own = fixture.land(agent("worker"), LandOptions::default()).await;
    assert!(
        own.blockers
            .iter()
            .any(|b| b.message.contains("cannot land its own checkout")),
        "{own:?}"
    );
    // Keeping the worktree needs no detached sessions, but the task still blocks.
    let kept = fixture
        .land(
            host(),
            LandOptions {
                keep_worktree: true,
                ..Default::default()
            },
        )
        .await;
    assert_eq!(codes(&kept), ["task_running"]);
}

fn attached_worker() -> SessionCfg {
    let mut worker = SessionCfg::named("worker");
    worker.project = "repo".into();
    worker.worktree = TREE.into();
    worker
}

/// An agent with the Land permission and the given lifecycle scope.
fn lead(lifecycle: &str) -> SessionCfg {
    let mut lead = SessionCfg::named("lead");
    lead.project = "repo".into();
    lead.permissions.land = true;
    lead.permissions.lifecycle = serde_json::from_value(serde_json::json!(lifecycle)).unwrap();
    lead
}

fn stopping() -> LandOptions {
    LandOptions {
        stop_sessions: true,
        ..Default::default()
    }
}

#[tokio::test]
async fn stop_sessions_stops_idle_attached_sessions_lands_and_keeps_the_worktree() {
    let fixture = Fixture::new(vec![attached_worker()]).await;
    let refused = fixture.land(host(), LandOptions::default()).await;
    assert_eq!(codes(&refused), ["attached"]);
    assert!(refused.blockers[0].overridable, "{refused:?}");
    assert!(refused.blockers[0].message.contains("--stop-sessions"));

    let planned = fixture
        .land(
            host(),
            LandOptions {
                dry_run: true,
                stop_sessions: true,
                ..Default::default()
            },
        )
        .await;
    assert_eq!(step(&planned, "stop_sessions").state, StepState::Planned);
    assert_eq!(step(&planned, "remove").state, StepState::Skipped);

    let report = fixture.land(host(), stopping()).await;
    assert!(report.landed, "{report:?}");
    assert_eq!(step(&report, "stop_sessions").state, StepState::Ok);
    assert_eq!(step(&report, "stop_sessions").detail, "worker: stopped");
    // Stopped sessions stay attached, so the worktree and its branch are kept.
    let remove = step(&report, "remove");
    assert_eq!(remove.state, StepState::Skipped);
    assert!(
        remove.detail.contains("worker still attached"),
        "{remove:?}"
    );
    assert!(fixture.path.exists());
    assert_eq!(
        run_git(&fixture.root, &["rev-parse", "HEAD"]).trim(),
        report.to
    );
}

#[tokio::test]
async fn stop_sessions_never_stops_a_busy_session_or_one_the_lander_may_not_stop() {
    // A session with an unfinished task is not stoppable, even for root.
    let busy = Fixture::new(vec![attached_worker()]).await;
    busy.manager
        .task_store()
        .create_task("lead".into(), "worker".into(), "Build it".into())
        .await
        .unwrap();
    let report = busy.land(host(), stopping()).await;
    assert_eq!(codes(&report), ["task_running", "attached"]);
    assert!(!report.blockers[1].overridable);
    assert!(!report.landed);
    assert_eq!(step(&report, "check").state, StepState::Refused);

    // An agent lander needs lifecycle access to every attached session.
    let fixture = Fixture::new(vec![attached_worker(), lead("deny")]).await;
    let report = fixture.land(agent("lead"), stopping()).await;
    assert_eq!(codes(&report), ["attached"]);
    assert!(!report.blockers[0].overridable);
    assert!(!report.landed);

    let fixture = Fixture::new(vec![attached_worker(), lead("project_agents")]).await;
    let report = fixture.land(agent("lead"), stopping()).await;
    assert!(report.landed, "{report:?}");
    assert_eq!(step(&report, "stop_sessions").detail, "worker: stopped");
}

#[tokio::test]
async fn a_worktree_with_nothing_new_is_not_landed_or_removed() {
    let fixture = Fixture::new(Vec::new()).await;
    run_git(&fixture.path, &["reset", "-q", "--hard", "HEAD~1"]);
    let report = fixture.land(host(), LandOptions::default()).await;
    assert_eq!(codes(&report), ["nothing_to_land"]);
    assert!(fixture.path.exists());
}

#[tokio::test]
async fn a_branch_behind_its_target_must_be_rebased_first() {
    let fixture = Fixture::new(Vec::new()).await;
    std::fs::write(fixture.root.join("other.txt"), "x").unwrap();
    run_git(&fixture.root, &["add", "other.txt"]);
    run_git(&fixture.root, &["commit", "-qm", "Elsewhere"]);
    let report = fixture.land(host(), LandOptions::default()).await;
    assert_eq!(codes(&report), ["not_fast_forward"]);
    assert!(
        report.blockers[0]
            .message
            .contains("Rebase onto master first")
    );
}

#[tokio::test]
async fn a_rerun_after_a_crash_past_the_fast_forward_finishes_board_and_cleanup() {
    let fixture = Fixture::new(Vec::new()).await;
    fixture.card(2).await;
    std::fs::write(fixture.path.join(".gitignore"), "target/\n").unwrap();
    run_git(&fixture.path, &["add", ".gitignore"]);
    run_git(&fixture.path, &["commit", "-qm", "Ignore target"]);
    std::fs::create_dir(fixture.path.join("target")).unwrap();
    std::fs::write(fixture.path.join("target/out"), "build").unwrap();
    // The earlier land merged and stopped.
    run_git(&fixture.root, &["merge", "--ff-only", "-q", "feature"]);
    let report = fixture.land(host(), LandOptions::default()).await;
    assert!(report.landed, "{report:?}");
    assert_eq!(step(&report, "fast_forward").state, StepState::Skipped);
    assert_eq!(step(&report, "board").state, StepState::Ok);
    assert_eq!(step(&report, "sweep").state, StepState::Ok);
    assert_eq!(step(&report, "remove").state, StepState::Ok, "{report:?}");
    assert!(!fixture.path.exists());
    let board = fixture.board().await;
    let done = board.columns.iter().find(|c| c.role == "done").unwrap();
    assert_eq!(done.cards.len(), 1);
}
