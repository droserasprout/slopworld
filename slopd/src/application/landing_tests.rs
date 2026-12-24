//! Landing end to end on a real repository: readiness blockers, the fast-forward, the
//! board record, cleanup, and a rerun after a crash.
use super::*;
use crate::application::boards::{Editor, ReviewHead, WorktreeTarget};
use crate::config::{Config, ProjectCfg, SessionCfg};
use crate::shared::wire::{BoardEdit, ProjectBoard};
use crate::test_support::run_git;
use crate::worktrees::Store;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
        Self::with(sessions, Vec::new(), crate::config::LandPolicy::default()).await
    }

    /// [`Fixture::new`] with project checks and a land policy.
    async fn with(
        sessions: Vec<SessionCfg>,
        checks: Vec<crate::config::CheckCfg>,
        land: crate::config::LandPolicy,
    ) -> Self {
        let root = crate::worktrees::tests::repo();
        let trees = root.with_extension("trees");
        let path = trees.join("feature");
        std::fs::create_dir_all(&path).unwrap();
        let project = ProjectCfg {
            worktree_root: trees.to_string_lossy().into_owned(),
            checks,
            land,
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
            actor: crate::application::flow_events::actor("host", None),
            worktrees: vec![WorktreeTarget {
                id: TREE.into(),
                name: "feature".into(),
                path: self.path.to_string_lossy().into_owned(),
                head: ReviewHead::Known(head.into()),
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
        self.land_skipping(lander, options, "").await
    }

    async fn land_skipping(
        &self,
        lander: Lander,
        options: LandOptions,
        reason: &str,
    ) -> LandReport {
        let options = LandOptions {
            skip_checks: !reason.is_empty(),
            ..options
        };
        let request = LandRequest {
            skip_checks_reason: reason.into(),
            ..request(lander, options)
        };
        Landing::new(&self.app)
            .land(request, || async { Ok(()) })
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

fn request(lander: Lander, options: LandOptions) -> LandRequest {
    LandRequest {
        expected_head: None,
        project: "repo".into(),
        selector: "feature".into(),
        lander,
        options,
        skip_checks_reason: String::new(),
    }
}

/// An admission that `revoked` turns down, as a revoked credential or permission would.
fn admission(
    revoked: &Arc<AtomicBool>,
) -> impl Fn() -> futures::future::BoxFuture<'static, Result<()>> + Send + Sync + 'static {
    let revoked = Arc::clone(revoked);
    move || {
        let revoked = Arc::clone(&revoked);
        Box::pin(async move {
            ensure!(!revoked.load(Ordering::SeqCst), "Landing is denied.");
            Ok(())
        })
    }
}

fn host() -> Lander {
    Lander {
        name: crate::tasks::HOST.into(),
        root: true,
        cap: crate::credentials::Cap::Root,
        actor: crate::flows::events::Actor::Host,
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
        actor: crate::flows::events::Actor::Agent {
            id: format!("{name}-id"),
            name: name.into(),
        },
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
    assert_landing_events(&fixture, &tip);
}

/// Flow events of a land by the host: the lander lands, comments, moves the card and
/// removes the worktree.
fn assert_landing_events(fixture: &Fixture, tip: &str) {
    use crate::flows::events::{Actor, EventKind, EventSource};
    let journal = &fixture.app.services.flow_events;
    let workspace: Vec<_> = journal
        .workspace
        .read_after(0, 10)
        .unwrap()
        .into_iter()
        .map(|event| (event.actor, event.kind))
        .collect();
    assert_eq!(
        workspace,
        [
            (
                Actor::Host,
                EventKind::WorktreeLanded {
                    worktree: TREE.into(),
                    target: "refs/heads/master".into(),
                    tip: tip.into()
                }
            ),
            (
                Actor::Host,
                EventKind::WorktreeRemoved {
                    worktree: TREE.into(),
                    name: "feature".into()
                }
            ),
        ]
    );
    let board: Vec<_> = journal
        .board
        .read_after(0, 10)
        .unwrap()
        .into_iter()
        .map(|event| (event.actor, event.kind.name()))
        .collect();
    assert_eq!(
        board.get(board.len() - 2..),
        Some(&[(Actor::Host, "card.commented"), (Actor::Host, "card.moved")][..])
    );
}

/// The lander's actor is the one admitted with the request: a session that takes over the
/// lander's name while the land runs never inherits its events or board edits.
#[tokio::test]
async fn a_name_reused_during_the_land_keeps_the_admitted_lander() {
    use crate::flows::events::{Actor, EventSource};
    let mut first = lead("deny");
    first.state_id = "3333333333333333".into();
    let fixture = Fixture::new(vec![first]).await;
    fixture.card(2).await;
    let (reached, release) = pause(&fixture.manager.landing_record_pause);
    let reuse = async {
        reached.notified().await;
        fixture.manager.config_authority.write().await.sessions[0].state_id =
            "4444444444444444".into();
        release.notify_one();
    };
    let lander = Actor::Agent {
        id: "3333333333333333".into(),
        name: "lead".into(),
    };
    let land = fixture.land(
        Lander {
            actor: lander.clone(),
            ..agent("lead")
        },
        LandOptions::default(),
    );
    let (report, ()) = within_seconds(async { tokio::join!(land, reuse) }).await;
    assert!(report.landed, "{report:?}");
    let journal = &fixture.app.services.flow_events;
    let workspace = journal.workspace.read_after(0, 10).unwrap();
    assert_eq!(workspace.len(), 2, "{workspace:?}");
    assert!(workspace.iter().all(|event| event.actor == lander));
    let board = journal.board.read_after(0, 20).unwrap();
    let recorded: Vec<_> = board[board.len() - 2..]
        .iter()
        .map(|event| (&event.actor, event.kind.name()))
        .collect();
    assert_eq!(
        recorded,
        [(&lander, "card.commented"), (&lander, "card.moved")]
    );
}

/// `worktree.landed` is appended with the receipt, under the worktree mutation guard: a
/// removal that arrives while the land is paused between them appends after it.
#[tokio::test]
async fn a_removal_during_the_landed_record_appends_after_it() {
    use crate::flows::events::{Actor, EventSource};
    let fixture = Fixture::new(Vec::new()).await;
    let (reached, release) = pause(&fixture.manager.landing_record_pause);
    let kept = LandOptions {
        keep_worktree: true,
        ..Default::default()
    };
    let remove = async {
        reached.notified().await;
        let worktrees = crate::application::worktrees::Worktrees::new(&fixture.app);
        let removal = worktrees.remove_worktree("repo".into(), TREE.into(), Actor::Host);
        let resume = async {
            // The removal is waiting on the guard the paused land holds.
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert!(fixture.path.exists());
            release.notify_one();
        };
        tokio::join!(removal, resume).0
    };
    let (report, removed) = within_seconds(Box::pin(async {
        tokio::join!(fixture.land(host(), kept), remove)
    }))
    .await;
    assert!(report.landed, "{report:?}");
    removed.unwrap();
    let names: Vec<_> = fixture
        .app
        .services
        .flow_events
        .workspace
        .read_after(0, 10)
        .unwrap()
        .into_iter()
        .map(|event| event.kind.name())
        .collect();
    assert_eq!(names, ["worktree.landed", "worktree.removed"]);
}

#[tokio::test]
async fn a_land_whose_admission_ends_before_its_merge_changes_nothing() {
    let fixture = Fixture::new(Vec::new()).await;
    let before = fixture.main_head();
    let landing = Landing::new(&fixture.app);

    // Revoked while the land waits for its turn.
    let revoked = Arc::new(AtomicBool::new(false));
    let turn = fixture.app.workspace.worktrees.landing.lock().await;
    let queued = landing.land(request(host(), LandOptions::default()), admission(&revoked));
    let revoke = async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        revoked.store(true, Ordering::SeqCst);
        drop(turn);
    };
    let (refused, ()) = within_seconds(Box::pin(async { tokio::join!(queued, revoke) })).await;
    assert!(refused.unwrap_err().to_string().contains("denied"));
    assert_eq!(fixture.main_head(), before);

    // Revoked after the last Git reads before the merge.
    let revoked = Arc::new(AtomicBool::new(false));
    let (reached, release) = pause(&fixture.manager.landing_merge_pause);
    let checked = landing.land(request(host(), LandOptions::default()), admission(&revoked));
    let revoke = async {
        reached.notified().await;
        revoked.store(true, Ordering::SeqCst);
        release.notify_one();
    };
    let (refused, ()) = within_seconds(Box::pin(async { tokio::join!(checked, revoke) })).await;
    assert!(refused.unwrap_err().to_string().contains("denied"));
    assert_eq!(fixture.main_head(), before);
    assert!(fixture.path.exists());
}

/// The admission is the last thing before the merge: no Git read follows it, so the
/// worktree's HEAD moving right after it is not looked at, and the checked tip lands.
#[tokio::test]
async fn nothing_reads_git_between_the_last_admission_and_the_merge() {
    let fixture = Fixture::new(Vec::new()).await;
    let checked = run_git(&fixture.path, &["rev-parse", "HEAD"]);
    let (asked, path) = (Arc::new(AtomicUsize::new(0)), fixture.path.clone());
    let admit = move || {
        let last = asked.fetch_add(1, Ordering::SeqCst) == 1;
        let path = path.clone();
        async move {
            if last {
                run_git(&path, &["commit", "--allow-empty", "-qm", "Afterwards"]);
            }
            Ok(())
        }
    };
    let kept = LandOptions {
        keep_worktree: true,
        ..Default::default()
    };
    let landing = Landing::new(&fixture.app);
    let report = landing.land(request(host(), kept), admit).await.unwrap();
    assert!(report.landed, "{report:?}");
    assert_eq!(fixture.main_head(), checked.trim());
    assert_ne!(run_git(&fixture.path, &["rev-parse", "HEAD"]), checked);
}

#[tokio::test]
async fn ignored_files_are_deleted_only_once_the_removal_claimed_the_worktree() {
    let fixture = Fixture::new(Vec::new()).await;
    std::fs::write(fixture.path.join(".gitignore"), ".env\n").unwrap();
    run_git(&fixture.path, &["add", ".gitignore"]);
    run_git(&fixture.path, &["commit", "-qm", "Ignore .env"]);
    let ignored = fixture.path.join(".env");
    std::fs::write(&ignored, "SECRET=1").unwrap();
    let (reached, release) = pause(&fixture.manager.worktree_removal_pause);
    let claimed = async {
        reached.notified().await;
        let phase = fixture.manager.worktree_records().worktrees[0].phase;
        let kept = ignored.exists();
        release.notify_one();
        (phase, kept)
    };
    let (report, (phase, kept)) = within_seconds(Box::pin(async {
        tokio::join!(fixture.land(host(), LandOptions::default()), claimed)
    }))
    .await;
    assert_eq!(phase, WorktreePhase::Removing);
    assert!(kept, "swept before the claim");
    assert_eq!(step(&report, "sweep").state, StepState::Ok, "{report:?}");
    assert_eq!(step(&report, "remove").state, StepState::Ok, "{report:?}");
    assert!(!fixture.path.exists());
}

#[tokio::test]
async fn a_worktree_cannot_be_renamed_while_a_rebase_or_land_works_in_it() {
    use crate::flows::events::Actor;
    let fixture = Fixture::new(Vec::new()).await;
    let worktrees = crate::application::worktrees::Worktrees::new(&fixture.app);
    let rename = || worktrees.rename_worktree("repo".into(), TREE.into(), "renamed".into());
    let busy = async |reached: Arc<tokio::sync::Notify>, release: Arc<tokio::sync::Notify>| {
        reached.notified().await;
        let refused = rename().await;
        release.notify_one();
        refused.unwrap_err().to_string()
    };

    let (reached, release) = pause(&fixture.manager.worktree_rebase_pause);
    let rebase = worktrees.rebase_worktree(
        PROJECT.into(),
        "feature".into(),
        "master".into(),
        Actor::Host,
    );
    let (rebased, refused) = within_seconds(Box::pin(async {
        tokio::join!(rebase, busy(reached, release))
    }))
    .await;
    assert!(refused.contains("being landed or rebased"), "{refused}");
    assert!(rebased.unwrap().ok);

    let (reached, release) = pause(&fixture.manager.landing_merge_pause);
    let kept = LandOptions {
        keep_worktree: true,
        ..Default::default()
    };
    let (report, refused) = within_seconds(Box::pin(async {
        tokio::join!(fixture.land(host(), kept), busy(reached, release))
    }))
    .await;
    assert!(refused.contains("being landed or rebased"), "{refused}");
    assert!(report.landed, "{report:?}");

    // Nothing works in it any more.
    assert_eq!(rename().await.unwrap().name, "renamed");
}

type PauseSlot = std::sync::Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>;

fn pause(slot: &PauseSlot) -> (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
    let (reached, release) = (Arc::default(), Arc::<tokio::sync::Notify>::default());
    *slot.lock().unwrap() = Some((Arc::clone(&reached), Arc::clone(&release)));
    (reached, release)
}

async fn within_seconds<T>(work: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(std::time::Duration::from_secs(20), work)
        .await
        .unwrap()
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
async fn a_worktree_reset_to_a_newer_target_cannot_bypass_review_or_land() {
    let fixture = Fixture::new(Vec::new()).await;
    fixture.card(2).await;
    fixture
        .edit(
            BoardEdit {
                action: "add-check".into(),
                board: PROJECT.into(),
                card: "SW-1".into(),
                text: "Finish the feature".into(),
                ..Default::default()
            },
            "",
        )
        .await;
    std::fs::write(fixture.root.join("other.txt"), "x").unwrap();
    run_git(&fixture.root, &["add", "other.txt"]);
    run_git(&fixture.root, &["commit", "-qm", "Elsewhere"]);
    run_git(&fixture.path, &["reset", "-q", "--hard", "master"]);
    let report = fixture.land(agent("lead"), LandOptions::default()).await;
    assert_eq!(codes(&report), ["nothing_to_land", "checklist_open"]);
    assert!(!report.landed);
    assert!(fixture.path.exists());
    let board = fixture.board().await;
    assert_eq!(board.columns[2].cards[0].key, "SW-1");
    assert!(
        board
            .columns
            .iter()
            .find(|c| c.role == "done")
            .unwrap()
            .cards
            .is_empty()
    );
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
    // The earlier land merged and recorded the fast-forward, then stopped before
    // moving the card or cleaning up.
    let landing = Landing::new(&fixture.app);
    let selected = landing.select("repo", "feature").await.unwrap();
    let mut log = GitLog::default();
    let readiness = landing.observe(&selected, &host(), &mut log).await.unwrap();
    let mut report = LandReport::default();
    let admit = || async { Ok(()) };
    let merged = landing
        .merge(&mut report, &mut log, &readiness, &selected, &admit)
        .await;
    assert_eq!(merged.unwrap(), Some(true));
    // Even a real fast-forward alone doesn't prove that land completed its commit.
    assert_eq!(
        codes(&fixture.land(host(), dry()).await),
        ["nothing_to_land"]
    );
    landing
        .record_fast_forward(&selected, &readiness.git, &host())
        .await
        .unwrap();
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

#[tokio::test]
async fn failure_to_record_a_completed_fast_forward_keeps_the_card_and_checkout() {
    let fixture = Fixture::new(Vec::new()).await;
    fixture.card(2).await;
    let fault = crate::paths::fail_writes(
        &fixture
            .manager
            .cfg_path()
            .parent()
            .unwrap()
            .join(format!("data/worktrees/{TREE}.toml")),
    );
    let report = fixture.land(host(), LandOptions::default()).await;
    assert!(report.landed, "{report:?}");
    assert_eq!(step(&report, "fast_forward").state, StepState::Ok);
    assert_eq!(step(&report, "record").state, StepState::Failed);
    assert_eq!(fixture.main_head(), report.to);
    assert!(fixture.path.exists());
    assert_eq!(fixture.board().await.columns[2].cards[0].key, "SW-1");
    drop(fault);
    assert_eq!(
        codes(&fixture.land(host(), dry()).await),
        ["nothing_to_land"]
    );
}

fn client_check() -> crate::config::CheckCfg {
    crate::config::CheckCfg {
        name: "client".into(),
        command: "just client-test".into(),
        paths: Vec::new(),
        timeout_s: 60,
        network: false,
    }
}

impl Fixture {
    /// A passed run of `client` recorded for `tree` (empty: a dirty run).
    async fn passed_run(&self, id: &str, tree: &str) {
        crate::application::checks::Checks::new(&self.app)
            .record(crate::checks::CheckRun {
                id: id.into(),
                project_id: PROJECT.into(),
                worktree_id: TREE.into(),
                check: "client".into(),
                command_sha: crate::checks::command_sha("just client-test"),
                status: crate::checks::RunStatus::Passed,
                tree: tree.into(),
                queued_ms: crate::clock::unix_ms(),
                ..Default::default()
            })
            .await;
    }

    fn tree(&self) -> String {
        run_git(&self.path, &["rev-parse", "HEAD^{tree}"])
            .trim()
            .to_owned()
    }
}

fn dry() -> LandOptions {
    LandOptions {
        dry_run: true,
        ..Default::default()
    }
}

#[tokio::test]
async fn land_needs_a_passed_check_on_the_exact_clean_tree() {
    let fixture = Fixture::with(Vec::new(), vec![client_check()], Default::default()).await;
    let report = fixture.land(host(), dry()).await;
    assert_eq!(codes(&report), ["checks"]);
    assert!(report.blockers[0].message.contains("client"), "{report:?}");
    assert_eq!(report.checks[0].state, crate::checks::CheckState::Missing);

    // A dirty run recorded no tree, so it vouches for nothing.
    fixture.passed_run("dirty", "").await;
    assert_eq!(codes(&fixture.land(host(), dry()).await), ["checks"]);

    fixture.passed_run("clean", &fixture.tree()).await;
    let report = fixture.land(host(), dry()).await;
    assert!(report.blockers.is_empty(), "{report:?}");
    assert_eq!(report.checks[0].state, crate::checks::CheckState::Passed);
    assert_eq!(report.checks[0].run, "clean");

    // A new commit is a new tree: the earlier pass no longer counts.
    fixture.commit("more.txt", "More");
    assert_eq!(codes(&fixture.land(host(), dry()).await), ["checks"]);
    fixture.passed_run("again", &fixture.tree()).await;
    fixture.card(2).await;
    let landed = fixture.land(host(), LandOptions::default()).await;
    assert!(landed.landed, "{landed:?}");
    let card = fixture.board().await;
    let comments = &card
        .columns
        .iter()
        .flat_map(|c| &c.cards)
        .next()
        .unwrap()
        .comments;
    assert!(
        comments[0]
            .text
            .contains("Checks passed: client (run again)."),
        "{comments:?}"
    );
}

#[tokio::test]
async fn only_root_skips_missing_checks_and_the_reason_is_recorded() {
    let fixture = Fixture::with(vec![lead("deny")], vec![client_check()], Default::default()).await;
    let agent_view = fixture.land(agent("lead"), dry()).await;
    assert!(!agent_view.blockers[0].overridable);
    fixture.card(2).await;
    let report = fixture
        .land_skipping(host(), LandOptions::default(), "CI is down")
        .await;
    assert!(report.landed, "{report:?}");
    let board = fixture.board().await;
    let comments = &board
        .columns
        .iter()
        .flat_map(|c| &c.cards)
        .next()
        .unwrap()
        .comments;
    assert!(
        comments[0].text.contains("Skipped checks: CI is down."),
        "{comments:?}"
    );
}

#[tokio::test]
async fn projects_that_require_no_checks_or_signatures_land_without_them() {
    let fixture = Fixture::with(
        Vec::new(),
        vec![client_check()],
        crate::config::LandPolicy {
            require_checks: false,
            require_signed: true,
        },
    )
    .await;
    let report = fixture.land(host(), dry()).await;
    assert!(report.checks.is_empty());
    // The fixture's commits carry no signature header.
    assert_eq!(codes(&report), ["unsigned"]);
    assert!(!report.blockers[0].overridable);
    assert!(
        report.blockers[0].message.contains("no signature"),
        "{report:?}"
    );
}
