use super::*;
use crate::application::projects::Projects;
use crate::application::worktrees::{Worktrees, always};
use crate::flows::events::Actor;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Pause = (PathBuf, Arc<Notify>, Arc<Notify>);
static TOMBSTONE_PAUSES: Mutex<Vec<Pause>> = Mutex::new(Vec::new());

/// Stops `remove_tree` for `checkout` after the tombstone rename, before the Git
/// registration is retired.
pub(crate) async fn pause_after_tombstone(checkout: &Path) {
    let pause = {
        let mut pauses = TOMBSTONE_PAUSES.lock().unwrap();
        pauses
            .iter()
            .position(|(path, _, _)| path == checkout)
            .map(|at| pauses.remove(at))
    };
    if let Some((_, reached, release)) = pause {
        reached.notify_one();
        release.notified().await;
    }
}

static STUCK_TOMBSTONES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Whether the recursive delete of `tombstone` stops here, once, with its `file` gone.
/// Permissions cannot stage this: root, which CI runs as, ignores them.
pub(crate) fn stops_mid_delete(tombstone: &Path) -> bool {
    let mut stuck = STUCK_TOMBSTONES.lock().unwrap();
    let Some(at) = stuck.iter().position(|path| path == tombstone) else {
        return false;
    };
    stuck.remove(at);
    std::fs::remove_file(tombstone.join("file")).unwrap();
    true
}

pub(crate) fn repo() -> PathBuf {
    let path = std::env::temp_dir().join(format!("slop-worktree-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&path).unwrap();
    crate::test_support::run_git(&path, &["init", "-q"]);
    std::fs::write(path.join("file"), "base\n").unwrap();
    for args in [vec!["add", "."], vec!["commit", "-qm", "initial"]] {
        crate::test_support::run_git(&path, &args);
    }
    path
}

/// Checks out branch `feature` of the repository `root` at `path`, and stores it as the
/// ready managed worktree `id` of `project`.
pub(crate) async fn ready_feature(
    manager: &crate::session::SessionRuntime,
    root: &Path,
    path: &Path,
    project: &str,
    id: &str,
) {
    let base = crate::test_support::run_git(root, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    allocate(root, path, "feature", &base).await.unwrap();
    manager
        .save_worktrees(&Store {
            worktrees: vec![Worktree {
                id: id.into(),
                project_id: project.into(),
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
}

#[tokio::test]
async fn restricted_worktree_creation() {
    let root = repo();
    let id = uuid::Uuid::new_v4().to_string();
    let path = root.join(&id);
    std::fs::create_dir(&path).unwrap();
    let base = git(&root, &["rev-parse", "HEAD"]).await.unwrap();
    let result = allocate(&root, &path, "worker", &base).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        std::fs::read_to_string(path.join("file")).unwrap(),
        "base\n"
    );
    let w = Worktree {
        id,
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path: path.to_string_lossy().into_owned(),
        repository: root.join(".git").to_string_lossy().into_owned(),
        ..Default::default()
    };
    remove_tree(&w, false).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// A checkout restored at the old path after the tombstone rename (a backup restore, say)
/// matches the registration being retired. Forced cleanup retires only the registration
/// and never hands Git the path, so the restored files survive.
#[tokio::test]
async fn forced_removal_keeps_a_checkout_restored_at_the_path_after_the_tombstone() {
    let root = repo();
    let id = crate::storage_id::allocate(|_| Ok(false)).unwrap();
    let path = root.join("restored");
    std::fs::create_dir(&path).unwrap();
    let base = git(&root, &["rev-parse", "HEAD"]).await.unwrap();
    allocate(&root, &path, "restored", &base).await.unwrap();
    let w = Worktree {
        id: id.clone(),
        name: "restored".into(),
        path: path.to_string_lossy().into_owned(),
        repository: root.join(".git").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    TOMBSTONE_PAUSES
        .lock()
        .unwrap()
        .push((path.clone(), reached.clone(), release.clone()));
    let removal = tokio::spawn({
        let w = w.clone();
        async move { remove_tree(&w, true).await }
    });
    reached.notified().await;
    // Restore the checkout, with its `.git` link and an unsaved file, while parked.
    let tombstone = root.join(format!(".slopd-removing-{id}"));
    std::fs::create_dir(&path).unwrap();
    std::fs::copy(tombstone.join(".git"), path.join(".git")).unwrap();
    std::fs::copy(tombstone.join("file"), path.join("file")).unwrap();
    std::fs::write(path.join("unsaved"), "sentinel").unwrap();
    release.notify_one();
    removal.await.unwrap().unwrap();

    assert_eq!(
        std::fs::read_to_string(path.join("unsaved")).unwrap(),
        "sentinel"
    );
    assert!(!tombstone.exists());
    let listing = git(&root, &["worktree", "list", "--porcelain"])
        .await
        .unwrap();
    assert!(!listing.contains("restored"), "{listing}");
    std::fs::remove_dir_all(root).unwrap();
}

/// The retry path retires only the named registration, by its metadata: a missing
/// sibling stays registered, and a locked one needs force.
#[tokio::test]
async fn forgetting_a_missing_checkout_retires_only_its_registration() {
    let root = repo();
    let base = git(&root, &["rev-parse", "HEAD"]).await.unwrap();
    let mut records = Vec::new();
    for name in ["gone", "sibling"] {
        let path = root.join(name);
        std::fs::create_dir(&path).unwrap();
        allocate(&root, &path, name, &base).await.unwrap();
        std::fs::remove_dir_all(&path).unwrap();
        records.push(Worktree {
            name: name.into(),
            path: path.to_string_lossy().into_owned(),
            repository: root.join(".git").to_string_lossy().into_owned(),
            ..Default::default()
        });
    }
    git(&root, &["worktree", "lock", &records[0].path])
        .await
        .unwrap();
    let error = forget_missing(&records[0], false).await.unwrap_err();
    assert!(format!("{error:#}").contains("locked"), "{error:#}");
    forget_missing(&records[0], true).await.unwrap();
    // Already retired: a repeated cleanup finds nothing and succeeds.
    forget_missing(&records[0], true).await.unwrap();
    let listing = git(&root, &["worktree", "list", "--porcelain"])
        .await
        .unwrap();
    assert!(!listing.contains(&records[0].path), "{listing}");
    assert!(listing.contains(&records[1].path), "{listing}");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn removal_preserves_locked_worktrees_and_submodule_storage_before_deleting_files() {
    let root = repo();
    let path = root.join("linked");
    std::fs::create_dir(&path).unwrap();
    allocate(&root, &path, "linked", "HEAD").await.unwrap();
    let w = Worktree {
        name: "linked".into(),
        path: path.to_string_lossy().into_owned(),
        repository: root.join(".git").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let gitdir = metadata_paths(&path).unwrap().remove(0);
    std::fs::write(gitdir.join("locked"), "keep").unwrap();
    assert!(
        remove_tree(&w, false)
            .await
            .unwrap_err()
            .to_string()
            .contains("locked")
    );
    assert_eq!(
        std::fs::read_to_string(path.join("file")).unwrap(),
        "base\n"
    );
    std::fs::remove_file(gitdir.join("locked")).unwrap();

    std::fs::create_dir(gitdir.join("modules")).unwrap();
    std::fs::write(gitdir.join("modules/retained"), "keep").unwrap();
    assert!(
        remove_tree(&w, false)
            .await
            .unwrap_err()
            .to_string()
            .contains("submodules")
    );
    assert_eq!(
        std::fs::read_to_string(path.join("file")).unwrap(),
        "base\n"
    );
    assert_eq!(
        std::fs::read_to_string(gitdir.join("modules/retained")).unwrap(),
        "keep"
    );
    std::fs::remove_dir_all(gitdir.join("modules")).unwrap();

    let head = git(&path, &["rev-parse", "HEAD"]).await.unwrap();
    git(
        &path,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},submodule"),
        ],
    )
    .await
    .unwrap();
    assert!(
        remove_tree(&w, false)
            .await
            .unwrap_err()
            .to_string()
            .contains("submodules")
    );
    assert_eq!(
        std::fs::read_to_string(path.join("file")).unwrap(),
        "base\n"
    );
    git(&path, &["update-index", "--force-remove", "submodule"])
        .await
        .unwrap();
    remove_tree(&w, false).await.unwrap();
    assert!(!path.exists());
    std::fs::remove_dir_all(root).unwrap();
}

/// Exceed the general Git capture cap without requiring distinct blob contents.
fn commit_large_index(root: &Path) {
    use std::io::Write;
    use std::process::Stdio;

    let blob = crate::test_support::run_git(root, &["rev-parse", "HEAD:file"]);
    let mut input = String::new();
    for i in 0..6000 {
        input.push_str(&format!(
            "100644 {}\t{i:05}-{}\n",
            blob.trim(),
            "x".repeat(180)
        ));
    }
    assert!(input.len() > 1024 * 1024);
    let mut child = crate::test_support::git()
        .arg("-C")
        .arg(root)
        .args(["update-index", "--index-info"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    crate::test_support::run_git(root, &["commit", "-qm", "large index"]);
}

#[tokio::test]
async fn removal_streams_large_clean_indexes_and_still_refuses_late_submodules() {
    let root = repo();
    let sibling = root.join("sibling");
    std::fs::create_dir(&sibling).unwrap();
    allocate(&root, &sibling, "sibling", "HEAD").await.unwrap();
    commit_large_index(&root);
    let path = root.join("large");
    std::fs::create_dir(&path).unwrap();
    allocate(&root, &path, "large", "HEAD").await.unwrap();
    assert!(
        git(&path, &["status", "--porcelain"])
            .await
            .unwrap()
            .is_empty()
    );
    // The previous full-index capture failed even though this checkout is clean.
    assert!(
        git(&path, &["ls-files", "--stage", "-z"])
            .await
            .unwrap_err()
            .to_string()
            .contains("output exceeded limit")
    );
    let w = Worktree {
        name: "large".into(),
        path: path.to_string_lossy().into_owned(),
        repository: root.join(".git").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let head = git(&path, &["rev-parse", "HEAD"]).await.unwrap();
    git(
        &path,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},zz-last-submodule"),
        ],
    )
    .await
    .unwrap();
    assert!(
        remove_tree(&w, false)
            .await
            .unwrap_err()
            .to_string()
            .contains("submodules")
    );
    assert!(path.join("file").exists());
    git(
        &path,
        &["update-index", "--force-remove", "zz-last-submodule"],
    )
    .await
    .unwrap();
    remove_tree(&w, false).await.unwrap();
    assert!(!path.exists());
    assert_eq!(
        std::fs::read_to_string(sibling.join("file")).unwrap(),
        "base\n"
    );
    assert_eq!(
        git(&sibling, &["rev-parse", "--abbrev-ref", "HEAD"])
            .await
            .unwrap(),
        "sibling"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn metadata_paths_reports_unreadable_commondir() {
    let root = repo();
    let path = root.join("linked");
    std::fs::create_dir(&path).unwrap();
    allocate(&root, &path, "linked", "HEAD").await.unwrap();
    let gitdir = metadata_paths(&path).unwrap().remove(0);
    std::fs::remove_file(gitdir.join("commondir")).unwrap();
    std::fs::create_dir(gitdir.join("commondir")).unwrap();
    metadata_paths(&path).unwrap_err();
    std::fs::remove_dir_all(root).unwrap();
}

fn metadata_test_session() -> crate::config::SessionCfg {
    crate::config::SessionCfg {
        name: "metadata-test".into(),
        network: crate::config::NetworkMode::Host,
        cmd: Some("/usr/bin/true".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn primary_git_metadata_rejects_gitfiles_including_replaced_normal_checkout() {
    use crate::config::{Config, ProjectCfg};
    let root = repo();
    let foreign = repo();
    let linked = root.join("linked");
    let victim = foreign.join("victim");
    std::fs::create_dir(&linked).unwrap();
    std::fs::create_dir(&victim).unwrap();
    allocate(&root, &linked, "linked", "HEAD").await.unwrap();
    allocate(&foreign, &victim, "victim", "HEAD").await.unwrap();
    let cfg = Config::default();
    let session = metadata_test_session();
    let primary = ProjectCfg::at("repo", root.to_string_lossy().into_owned());
    // A normal primary still builds a launch, before its writable .git is replaced.
    let resolved = resolution::resolve(&Store::default(), &primary, "main")
        .await
        .unwrap();
    crate::sandbox::build_argv(&cfg, &session, &resolved).unwrap();
    let pointer = std::fs::read(victim.join(".git")).unwrap();
    std::fs::write(linked.join(".git"), &pointer).unwrap();
    std::fs::rename(root.join(".git"), root.join("original-metadata")).unwrap();
    std::fs::write(root.join(".git"), &pointer).unwrap();
    for path in [&root, &linked] {
        let project = ProjectCfg {
            dir: path.to_string_lossy().into_owned(),
            ..primary.clone()
        };
        for id in ["", "main"] {
            resolution::resolve(&Store::default(), &project, id)
                .await
                .unwrap_err();
        }
        // Includes callers which bypass resolution entirely.
        let error = crate::sandbox::build_argv(&cfg, &session, &project).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("primary checkout .git must be a directory")
        );
    }
    // Earlier successful resolution cannot authorize a newly installed pointer.
    crate::sandbox::build_argv(&cfg, &session, &resolved).unwrap_err();
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(foreign).unwrap();
}

#[tokio::test]
async fn registered_git_metadata_revalidates_gitdir_and_common_at_mount_construction() {
    use crate::config::{Config, ProjectCfg};
    let root = repo();
    let foreign = repo();
    let linked = root.join("linked");
    let victim = foreign.join("victim");
    std::fs::create_dir(&linked).unwrap();
    std::fs::create_dir(&victim).unwrap();
    allocate(&root, &linked, "linked", "HEAD").await.unwrap();
    allocate(&foreign, &victim, "victim", "HEAD").await.unwrap();
    let repository = root.join(".git").canonicalize().unwrap();
    let gitdir = metadata_paths(&linked).unwrap().remove(0);
    let foreign_gitdir = metadata_paths(&victim).unwrap().remove(0);
    let primary = ProjectCfg::at("repo", root.to_string_lossy().into_owned()).with_id("project");
    let store = Store {
        worktrees: vec![Worktree {
            id: "linked".into(),
            project_id: primary.id.clone(),
            path: linked.to_string_lossy().into_owned(),
            repository: repository.to_string_lossy().into_owned(),
            phase: WorktreePhase::Ready,
            ..Default::default()
        }],
    };
    let effective = resolution::resolve(&store, &primary, "linked")
        .await
        .unwrap();
    let cfg = Config::default();
    let session = metadata_test_session();
    let argv = crate::sandbox::build_argv(&cfg, &session, &effective).unwrap();
    for expected in [&gitdir, &repository] {
        assert!(argv.windows(3).any(|args| args[0] == "--bind"
            && Path::new(&args[1]) == expected
            && args[1] == args[2]));
    }
    // A project's registered checkout may also be the repository's normal checkout.
    let mut original_store = store.clone();
    original_store.worktrees[0].path = primary.dir.clone();
    let linked_primary = ProjectCfg {
        dir: linked.to_string_lossy().into_owned(),
        ..primary.clone()
    };
    let original = resolution::resolve(&original_store, &linked_primary, "linked")
        .await
        .unwrap();
    crate::sandbox::build_argv(&cfg, &session, &original).unwrap();
    let pointer = std::fs::read(linked.join(".git")).unwrap();
    let common = std::fs::read(gitdir.join("commondir")).unwrap();
    // Foreign gitdir, but the expected common repository: check both independently.
    std::fs::write(
        foreign_gitdir.join("commondir"),
        repository.to_str().unwrap(),
    )
    .unwrap();
    std::fs::copy(victim.join(".git"), linked.join(".git")).unwrap();
    crate::sandbox::build_argv(&cfg, &session, &effective).unwrap_err();
    resolution::resolve(&store, &primary, "linked")
        .await
        .unwrap_err();
    // Expected gitdir, but foreign common repository.
    std::fs::write(linked.join(".git"), pointer).unwrap();
    std::fs::write(
        gitdir.join("commondir"),
        foreign.join(".git").to_str().unwrap(),
    )
    .unwrap();
    crate::sandbox::build_argv(&cfg, &session, &effective).unwrap_err();
    resolution::resolve(&store, &primary, "linked")
        .await
        .unwrap_err();
    std::fs::write(gitdir.join("commondir"), common).unwrap();
    crate::sandbox::build_argv(&cfg, &session, &effective).unwrap();
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(foreign).unwrap();
}

struct LifecycleFixture {
    root: PathBuf,
    manager: std::sync::Arc<crate::session::SessionRuntime>,
    worktree: Worktree,
}

#[tokio::test]
async fn removal_blocks_optional_filters_targeting_siblings_including_attached_sessions() {
    use crate::application::worktrees::WorktreeRequest;
    use crate::config::SessionCfg;

    for attached in [false, true] {
        let LifecycleFixture {
            root,
            manager,
            worktree,
        } = Box::pin(lifecycle_fixture()).await;
        let application = crate::application::Application::from_runtime(&manager);
        let worktrees = Worktrees::new(&application);
        let sibling = Box::pin(worktrees.create_worktree(WorktreeRequest {
            project: "repo".into(),
            name: "sibling".into(),
            ..Default::default()
        }))
        .await
        .unwrap();
        if attached {
            manager
                .edits()
                .add(SessionCfg {
                    name: "attached".into(),
                    project: "repo".into(),
                    worktree: sibling.id.clone(),
                    cmd: Some("true".into()),
                    ..Default::default()
                })
                .await
                .unwrap();
        }
        let checkout = Path::new(&worktree.path);
        let victim = Path::new(&sibling.path).join("file");
        let sibling_index = metadata_paths(Path::new(&sibling.path)).unwrap()[0].join("index");
        let original_index = std::fs::read(&sibling_index).unwrap();
        std::fs::write(root.join(".git/info/attributes"), "file filter=attack\n").unwrap();
        // Optional failure preserves the original bytes during restricted inspection.
        // An ordinary status really executes this same helper and alters the sibling.
        let helper = format!("printf compromised > '{}'; cat", victim.display());
        git(&root, &["config", "filter.attack.clean", &helper])
            .await
            .unwrap();
        let invalidate = || {
            std::fs::File::options()
                .write(true)
                .open(checkout.join("file"))
                .unwrap()
                .set_times(
                    std::fs::FileTimes::new().set_modified(std::time::SystemTime::UNIX_EPOCH),
                )
                .unwrap();
        };
        invalidate();
        let status = crate::test_support::git()
            .arg("-C")
            .arg(checkout)
            .args(["status", "--porcelain"])
            .env("GIT_OPTIONAL_LOCKS", "0")
            .output()
            .unwrap();
        assert!(status.status.success());
        assert!(status.stdout.is_empty());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "compromised");
        std::fs::write(&victim, "base\n").unwrap();
        invalidate();

        git(&root, &["config", "filter.attack.required", "true"])
            .await
            .unwrap();
        assert!(
            worktrees
                .remove_worktree("repo".into(), worktree.id.clone(), Actor::Host)
                .await
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(checkout.join("file")).unwrap(),
            "base\n"
        );
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "base\n");
        git(&root, &["config", "filter.attack.required", "false"])
            .await
            .unwrap();
        worktrees
            .remove_worktree("repo".into(), worktree.id, Actor::Host)
            .await
            .unwrap();
        assert!(!checkout.exists());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "base\n");
        assert_eq!(std::fs::read(&sibling_index).unwrap(), original_index);
        let registered = git(&root, &["worktree", "list", "--porcelain"])
            .await
            .unwrap();
        assert!(!registered.contains(&format!("worktree {}\n", worktree.path)));
        assert!(registered.contains(&format!("worktree {}\n", sibling.path)));
        assert_eq!(
            worktrees.worktree_list("repo").await.unwrap()[1]
                .attachments
                .len(),
            usize::from(attached)
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

async fn lifecycle_fixture() -> LifecycleFixture {
    use crate::application::worktrees::WorktreeRequest;
    use crate::config::{Config, ProjectCfg};
    use crate::session::test_manager;
    let root = repo();
    let mut cfg = Config::default();
    cfg.projects.push(ProjectCfg {
        name: "repo".into(),
        dir: root.to_string_lossy().into_owned(),
        worktree_root: root
            .join("trees with spaces")
            .to_string_lossy()
            .into_owned(),
        ..Default::default()
    });
    let manager = test_manager(cfg);
    std::fs::write(root.join("file"), "caller dirty\n").unwrap();
    let worktree = Box::pin(
        Worktrees::new(&crate::application::Application::from_runtime(&manager)).create_worktree(
            WorktreeRequest {
                project: "repo".into(),
                name: "parallel".into(),
                ..Default::default()
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(Path::new(&worktree.path).file_name().unwrap(), "parallel");
    assert_eq!(
        Path::new(&worktree.path)
            .parent()
            .unwrap()
            .file_name()
            .unwrap(),
        "repo"
    );
    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .rename_worktree("repo".into(), worktree.id.clone(), "../escape".into())
        .await
        .unwrap_err();
    let occupied = Path::new(&worktree.path).parent().unwrap().join("occupied");
    std::fs::create_dir(&occupied).unwrap();
    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .rename_worktree("repo".into(), worktree.id.clone(), "occupied".into())
        .await
        .unwrap_err();
    assert!(Path::new(&worktree.path).exists());
    let old_path = worktree.path.clone();
    let worktree = Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .rename_worktree("repo".into(), worktree.id.clone(), "feature name".into())
        .await
        .unwrap();
    assert_eq!(
        Path::new(&worktree.path).file_name().unwrap(),
        "feature name"
    );
    assert!(!Path::new(&old_path).exists());
    assert_eq!(
        git(Path::new(&worktree.path), &["rev-parse", "--show-toplevel"])
            .await
            .unwrap(),
        worktree.path
    );
    assert_eq!(
        std::fs::read_to_string(Path::new(&worktree.path).join("file")).unwrap(),
        "base\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("file")).unwrap(),
        "caller dirty\n"
    );
    assert!(
        manager
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );
    assert!(manager.config().await.sessions.is_empty());
    assert!(
        Projects::new(&crate::application::Application::from_runtime(&manager))
            .remove_project("repo")
            .await
            .is_err()
    );
    LifecycleFixture {
        root,
        manager,
        worktree,
    }
}

#[tokio::test]
async fn lifecycle_is_independent_and_removal_preserves_branches() {
    use crate::config::SessionCfg;
    let LifecycleFixture {
        root,
        manager,
        worktree: w,
    } = Box::pin(lifecycle_fixture()).await;

    // Stopped sessions also count as attachments. Removing either attachment preserves the checkout.
    for name in ["one", "two"] {
        manager
            .edits()
            .add(SessionCfg {
                name: name.into(),
                project: "repo".into(),
                worktree: w.id.clone(),
                cmd: Some("true".into()),
                ..Default::default()
            })
            .await
            .unwrap();
    }
    assert_eq!(
        Worktrees::new(&crate::application::Application::from_runtime(&manager))
            .worktree_list("repo")
            .await
            .unwrap()[1]
            .attachments
            .len(),
        2
    );
    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .rename_worktree("repo".into(), w.id.clone(), "blocked".into())
        .await
        .unwrap_err();
    assert!(
        Worktrees::new(&crate::application::Application::from_runtime(&manager))
            .remove_worktree("repo".into(), w.id.clone(), Actor::Host)
            .await
            .is_err()
    );
    manager.edits().remove("one").await.unwrap();
    assert!(Path::new(&w.path).exists());
    manager.edits().remove("two").await.unwrap();
    assert!(Path::new(&w.path).exists());

    // Failed removal neither commits nor destroys files. Retry uses the actual current branch.
    std::fs::write(Path::new(&w.path).join("untracked"), "keep me").unwrap();
    assert!(
        Worktrees::new(&crate::application::Application::from_runtime(&manager))
            .remove_worktree("repo".into(), w.id.clone(), Actor::Host)
            .await
            .is_err()
    );
    assert_eq!(
        git(Path::new(&w.path), &["rev-parse", "HEAD"])
            .await
            .unwrap(),
        w.base
    );
    std::fs::remove_file(Path::new(&w.path).join("untracked")).unwrap();
    git(
        Path::new(&w.path),
        &["symbolic-ref", "HEAD", "refs/heads/switched"],
    )
    .await
    .unwrap();
    git(
        Path::new(&w.path),
        &["update-ref", "refs/heads/switched", &w.base],
    )
    .await
    .unwrap();
    let rows = Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .worktree_list("repo")
        .await
        .unwrap();
    assert_eq!(rows[1].branch, "switched");
    assert_eq!(rows[1].worktree.id, w.id);
    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .remove_worktree("repo".into(), w.id, Actor::Host)
        .await
        .unwrap();
    assert!(!Path::new(&w.path).exists());
    assert_eq!(
        git(&root, &["rev-parse", &w.initial_branch]).await.unwrap(),
        w.base
    );
    assert_eq!(
        git(&root, &["rev-parse", "switched"]).await.unwrap(),
        w.base
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn ignored_data_detached_head_and_crash_records_are_preserved() {
    use crate::application::worktrees::WorktreeRequest;
    use crate::config::{Config, ProjectCfg};
    use crate::session::test_manager;
    let root = repo();
    let mut cfg = Config::default();
    cfg.projects.push(ProjectCfg {
        name: "repo".into(),
        dir: root.to_string_lossy().into_owned(),
        worktree_root: root.join("trees").to_string_lossy().into_owned(),
        ..Default::default()
    });
    let manager = test_manager(cfg);
    let w = Box::pin(
        Worktrees::new(&crate::application::Application::from_runtime(&manager)).create_worktree(
            WorktreeRequest {
                project: "repo".into(),
                ..Default::default()
            },
        ),
    )
    .await
    .unwrap();
    let path = Path::new(&w.path);
    // Ignored data is not assumed to be disposable build output.
    std::fs::write(root.join(".git/info/exclude"), "precious\n").unwrap();
    std::fs::write(path.join("precious"), "not committed").unwrap();
    assert!(
        Worktrees::new(&crate::application::Application::from_runtime(&manager))
            .remove_worktree("repo".into(), w.id.clone(), Actor::Host)
            .await
            .unwrap_err()
            .to_string()
            .contains("ignored")
    );
    assert!(path.join("precious").exists());
    std::fs::remove_file(path.join("precious")).unwrap();
    // Agent-controlled detached HEAD is valid, but new unreachable work blocks teardown.
    std::fs::write(path.join(".git"), std::fs::read(path.join(".git")).unwrap()).unwrap();
    let metadata = metadata_paths(path).unwrap();
    std::fs::write(metadata[0].join("HEAD"), format!("{}\n", w.base)).unwrap();
    std::fs::write(path.join("file"), "detached change\n").unwrap();
    crate::test_support::run_git(path, &["commit", "-qam", "detached work"]);
    assert!(
        Worktrees::new(&crate::application::Application::from_runtime(&manager))
            .remove_worktree("repo".into(), w.id.clone(), Actor::Host)
            .await
            .unwrap_err()
            .to_string()
            .contains("retained local branch")
    );
    assert_eq!(
        Worktrees::new(&crate::application::Application::from_runtime(&manager))
            .worktree_list("repo")
            .await
            .unwrap()[1]
            .branch,
        ""
    );
    // Restart recovery reports an interrupted operation without committing, deleting or relaunching.
    let mut store = manager.worktree_records();
    store.worktrees[0].phase = crate::worktrees::WorktreePhase::Removing;
    manager.save_worktrees(&store).await.unwrap();
    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .recover_worktrees()
        .await
        .unwrap();
    let recovered = manager.worktree_records();
    assert_eq!(
        recovered.worktrees[0].phase,
        crate::worktrees::WorktreePhase::Error
    );
    assert!(path.join("file").exists());
    assert!(manager.config().await.sessions.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn managed_worktree_branches_match_names_and_validate_before_allocation() {
    use crate::config::{Config, ProjectCfg};
    use crate::session::test_manager;
    let root = repo();
    let manager = test_manager(Config {
        projects: vec![ProjectCfg::at("repo", root.to_string_lossy().into_owned())],
        ..Default::default()
    });
    Box::pin(assert_rejected_managed_worktree_names(&manager, &root)).await;
    let (named, generated) = Box::pin(create_managed_worktrees(&manager, &root)).await;
    let renamed = rename_project_worktree(&manager, &root, &named).await;

    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .remove_worktree("renamed".into(), renamed.id.clone(), Actor::Host)
        .await
        .unwrap();
    assert!(!Path::new(&renamed.path).exists());
    assert!(root.join("file").exists());
    assert!(Path::new(&generated.path).join("file").exists());
    std::fs::remove_dir_all(root).unwrap();
}

async fn assert_rejected_managed_worktree_names(
    manager: &std::sync::Arc<crate::session::SessionRuntime>,
    root: &Path,
) {
    use crate::application::worktrees::WorktreeRequest;
    for name in ["invalid name", "bad..name", "HEAD", "-option", "@{-1}"] {
        let invalid = Box::pin(
            Worktrees::new(&crate::application::Application::from_runtime(manager))
                .create_worktree(WorktreeRequest {
                    project: "repo".into(),
                    name: name.into(),
                    ..Default::default()
                }),
        )
        .await
        .unwrap_err();
        let message = invalid.to_string();
        assert!(
            message.contains("invalid Git branch name")
                || message.contains("invalid worktree name"),
            "{name}: {message}"
        );
        assert!(!root.join(".worktrees").exists());
    }

    crate::test_support::run_git(root, &["branch", "already-exists"]);
    let collision = Box::pin(
        Worktrees::new(&crate::application::Application::from_runtime(manager)).create_worktree(
            WorktreeRequest {
                project: "repo".into(),
                name: "already-exists".into(),
                ..Default::default()
            },
        ),
    )
    .await
    .unwrap_err();
    assert!(collision.to_string().contains("already exists"));
    assert!(!root.join(".worktrees").exists());
    assert!(manager.worktree_records().worktrees.is_empty());
}

async fn create_managed_worktrees(
    manager: &std::sync::Arc<crate::session::SessionRuntime>,
    root: &Path,
) -> (Worktree, Worktree) {
    use crate::application::worktrees::WorktreeRequest;
    let named = Box::pin(
        Worktrees::new(&crate::application::Application::from_runtime(manager)).create_worktree(
            WorktreeRequest {
                project: "repo".into(),
                name: "feature-branch".into(),
                ..Default::default()
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(named.initial_branch, named.name);
    assert_eq!(
        Path::new(&named.path),
        root.join(".worktrees/feature-branch")
    );
    assert_eq!(
        git(Path::new(&named.path), &["symbolic-ref", "--short", "HEAD"])
            .await
            .unwrap(),
        "feature-branch"
    );

    let generated = Box::pin(
        Worktrees::new(&crate::application::Application::from_runtime(manager)).create_worktree(
            WorktreeRequest {
                project: "repo".into(),
                ..Default::default()
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(generated.initial_branch, generated.name);
    assert_eq!(
        Path::new(&generated.path),
        root.join(".worktrees").join(&generated.name)
    );
    assert_eq!(
        git(
            Path::new(&generated.path),
            &["symbolic-ref", "--short", "HEAD"]
        )
        .await
        .unwrap(),
        generated.name
    );
    (named, generated)
}

async fn rename_project_worktree(
    manager: &std::sync::Arc<crate::session::SessionRuntime>,
    root: &Path,
    named: &Worktree,
) -> Worktree {
    let mut project = manager.config().await.projects[0].clone();
    project.name = "renamed".into();
    Projects::new(&crate::application::Application::from_runtime(manager))
        .update_project("repo", project)
        .await
        .unwrap();
    assert_eq!(
        Worktrees::new(&crate::application::Application::from_runtime(manager))
            .worktree_list("renamed")
            .await
            .unwrap()[1]
            .worktree
            .path,
        named.path
    );
    let renamed = Worktrees::new(&crate::application::Application::from_runtime(manager))
        .rename_worktree("renamed".into(), named.id.clone(), "new-name".into())
        .await
        .unwrap();
    assert_eq!(Path::new(&renamed.path), root.join(".worktrees/new-name"));
    assert!(!Path::new(&named.path).exists());
    assert_eq!(
        git(
            Path::new(&renamed.path),
            &["symbolic-ref", "--short", "HEAD"]
        )
        .await
        .unwrap(),
        "feature-branch"
    );
    renamed
}

#[tokio::test]
async fn external_checkouts_and_interrupted_teardown_have_independent_records() {
    use crate::application::worktrees::WorktreeRequest;
    use crate::config::{Config, ProjectCfg};
    use crate::session::test_manager;
    let root = repo();
    let manager = test_manager(Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: root.to_string_lossy().into_owned(),
            worktree_root: root.join("trees").to_string_lossy().into_owned(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
    let projects = Projects::new(&crate::application::Application::from_runtime(&manager));
    let w = Box::pin(worktrees.create_worktree(WorktreeRequest {
        project: "repo".into(),
        ..Default::default()
    }))
    .await
    .unwrap();
    let mut store = manager.worktree_records();
    store.worktrees[0].phase = crate::worktrees::WorktreePhase::Allocating;
    manager.save_worktrees(&store).await.unwrap();
    worktrees.recover_worktrees().await.unwrap();
    assert_eq!(
        manager.worktree_records().worktrees[0].phase,
        crate::worktrees::WorktreePhase::Ready
    );
    let mut project = manager.config().await.projects[0].clone();
    project.name = "renamed".into();
    projects.update_project("repo", project).await.unwrap();
    let renamed_path = worktrees.worktree_list("renamed").await.unwrap()[1]
        .worktree
        .path
        .clone();
    assert_eq!(
        Path::new(&renamed_path)
            .parent()
            .unwrap()
            .file_name()
            .unwrap(),
        "renamed"
    );
    assert!(Path::new(&renamed_path).exists());
    assert_eq!(
        crate::application::file_actions::FileActions::new(
            &crate::application::Application::from_runtime(&manager)
        )
        .worktree_for_path("renamed", &format!("{renamed_path}/file"))
        .await
        .unwrap(),
        w.id
    );
    // Simulate completed Git removal before the daemon saves the result.
    // Recovery does not delete files. A retry can finish without an existing checkout or nested sandbox.
    crate::test_support::run_git(&root, &["worktree", "remove", &renamed_path]);
    worktrees
        .remove_worktree("renamed".into(), w.id, Actor::Host)
        .await
        .unwrap();
    assert_eq!(worktrees.worktree_list("renamed").await.unwrap().len(), 1);
    let external = root.join("external checkout");
    std::fs::create_dir(&external).unwrap();
    let base = git(&root, &["rev-parse", "HEAD"]).await.unwrap();
    allocate(&root, &external, "external", &base).await.unwrap();
    let w = Box::pin(worktrees.create_worktree(WorktreeRequest {
        project: "renamed".into(),
        path: external.to_string_lossy().into_owned(),
        ..Default::default()
    }))
    .await
    .unwrap();
    assert!(!w.managed);
    assert!(w.initial_branch.is_empty());
    assert_eq!(
        git(&external, &["symbolic-ref", "--short", "HEAD"])
            .await
            .unwrap(),
        "external"
    );
    worktrees
        .remove_worktree("renamed".into(), w.id, Actor::Host)
        .await
        .unwrap();
    assert!(external.join("file").exists());
    assert!(
        worktrees
            .remove_worktree("renamed".into(), "main".into(), Actor::Host)
            .await
            .is_err()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn worktree_resolution_mounts_metadata_and_keeps_project_scope() {
    use crate::application::worktrees::WorktreeRequest;
    use crate::config::{Config, Mount, MountMode, NetworkMode, ProjectCfg, SessionCfg};
    use crate::session::test_manager;
    let root = repo();
    let cache = root.with_extension("cache");
    let manager = test_manager(Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: root.to_string_lossy().into_owned(),
            worktree_root: root.join("trees").to_string_lossy().into_owned(),
            mounts: vec![Mount {
                from: cache.to_string_lossy().into_owned(),
                to: "target".into(),
                mode: MountMode::Cache,
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
    let w = Box::pin(
        Worktrees::new(&crate::application::Application::from_runtime(&manager)).create_worktree(
            WorktreeRequest {
                project: "repo".into(),
                ..Default::default()
            },
        ),
    )
    .await
    .unwrap();
    let cfg = manager.config().await;
    let project = &cfg.projects[0];
    let effective = manager.resolve_worktree(project, &w.id).await.unwrap();
    assert_eq!(effective.dir, w.path);
    assert_eq!(project.dir, root.to_string_lossy());
    let session = SessionCfg {
        name: "worker".into(),
        project: "repo".into(),
        worktree: w.id.clone(),
        network: NetworkMode::Host,
        cmd: Some("/usr/bin/true".into()),
        ..Default::default()
    };
    let args = crate::sandbox::build_argv(&cfg, &session, &effective).unwrap();
    assert!(
        args.windows(3)
            .any(|v| v[0] == "--bind" && v[1] == w.repository && v[2] == w.repository)
    );
    assert!(args.windows(3).any(|v| v[0] == "--bind"
        && v[1] == cache.to_string_lossy()
        && v[2] == cache.to_string_lossy()));
    assert_eq!(
        std::fs::read_link(Path::new(&w.path).join("target")).unwrap(),
        cache
    );
    // The main checkout is hidden, never bound.
    let root_arg = root.to_str().unwrap();
    assert!(
        args.windows(3)
            .any(|v| v[0] == "--perms" && v[1] == "0700" && v[2] == "--tmpfs")
    );
    assert!(
        args.windows(2)
            .any(|v| v[0] == "--tmpfs" && v[1] == root_arg)
    );
    assert!(
        !args
            .windows(3)
            .any(|v| v[1] == root_arg && v[2] == root_arg)
    );
    let mut other = project.clone();
    other.id = uuid::Uuid::new_v4().to_string();
    manager.resolve_worktree(&other, &w.id).await.unwrap_err();
    let mut unsafe_mount = project.clone();
    unsafe_mount.mounts.push(Mount {
        from: root.to_string_lossy().into_owned(),
        to: root.to_string_lossy().into_owned(),
        mode: MountMode::Ro,
    });
    manager
        .resolve_worktree(&unsafe_mount, &w.id)
        .await
        .unwrap_err();
    assert!(cache.exists());
    std::fs::write(cache.join("artifact"), "kept").unwrap();
    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .remove_worktree("repo".into(), w.id, Actor::Host)
        .await
        .unwrap();
    assert!(!Path::new(&w.path).exists());
    assert_eq!(
        std::fs::read_to_string(cache.join("artifact")).unwrap(),
        "kept"
    );
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(cache).unwrap();
}

#[tokio::test]
async fn hidden_paths_follow_the_selected_worktree_and_refuse_absolute_original_paths() {
    use crate::application::worktrees::WorktreeRequest;
    use crate::config::{Config, Mount, MountMode, NetworkMode, ProjectCfg, SessionCfg};
    use crate::session::test_manager;
    let root = repo();
    std::fs::write(root.join(".env"), "main secret").unwrap();
    let manager = test_manager(Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: root.to_string_lossy().into_owned(),
            worktree_root: root.join("trees").to_string_lossy().into_owned(),
            mounts: vec![Mount {
                from: String::new(),
                to: ".env".into(),
                mode: MountMode::Hide,
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
    let w = Box::pin(
        Worktrees::new(&crate::application::Application::from_runtime(&manager)).create_worktree(
            WorktreeRequest {
                project: "repo".into(),
                ..Default::default()
            },
        ),
    )
    .await
    .unwrap();
    let hidden = Path::new(&w.path).join(".env");
    std::fs::write(&hidden, "worktree secret").unwrap();
    let cfg = manager.config().await;
    let project = &cfg.projects[0];

    // A relative hide row resolves and hides the worktree's copy, not the original's.
    let effective = manager.resolve_worktree(project, &w.id).await.unwrap();
    assert_eq!(effective.dir, w.path);
    let session = SessionCfg {
        name: "worker".into(),
        project: "repo".into(),
        worktree: w.id.clone(),
        network: NetworkMode::Host,
        cmd: Some("/usr/bin/true".into()),
        ..Default::default()
    };
    let args = crate::sandbox::build_argv(&cfg, &session, &effective).unwrap();
    let hidden_arg = hidden.to_str().unwrap();
    assert!(
        args.windows(3)
            .any(|v| v[0] == "--ro-bind" && v[2] == hidden_arg)
    );
    let original_env = root.join(".env");
    assert!(!args.iter().any(|a| a == original_env.to_str().unwrap()));

    // An absolute hide row inside the original checkout would not follow the worktree.
    let mut absolute = project.clone();
    absolute.mounts[0].to = original_env.to_string_lossy().into_owned();
    let err = manager
        .resolve_worktree(&absolute, &w.id)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("relative"), "{err}");

    // Nor would a mount there, however its destination is written: the sandbox expands `~`.
    let home = dirs::home_dir().unwrap();
    let up = "/..".repeat(home.components().count() - 1);
    let mut from_home = project.clone();
    from_home.mounts[0] = Mount {
        from: "/usr".into(),
        to: format!("~{up}{}", original_env.display()),
        mode: MountMode::Ro,
    };
    let err = manager
        .resolve_worktree(&from_home, &w.id)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("exposes the original checkout"),
        "{err}"
    );

    // A failing bind source names its row instead of a bare OS error.
    let mut missing = project.clone();
    missing.mounts.push(Mount {
        from: "/nonexistent/slopworld-source".into(),
        to: "/opt/missing".into(),
        mode: MountMode::Ro,
    });
    let err = manager.resolve_worktree(&missing, &w.id).await.unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("/nonexistent/slopworld-source -> /opt/missing")
            && message.contains("No such file or directory"),
        "{message}"
    );

    std::fs::remove_file(&hidden).unwrap();
    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .remove_worktree("repo".into(), w.id, Actor::Host)
        .await
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn relocation_rollback_restores_checkout_registration_and_catalog() {
    use std::os::unix::ffi::OsStringExt;
    let root = repo();
    let source = root.join("source");
    std::fs::create_dir(&source).unwrap();
    allocate(&root, &source, "source", "HEAD").await.unwrap();
    let original = Worktree {
        id: "1111111111111111".into(),
        project_id: "2222222222222222".into(),
        name: "source".into(),
        path: source.to_string_lossy().into_owned(),
        repository: root.join(".git").to_string_lossy().into_owned(),
        phase: crate::worktrees::WorktreePhase::Ready,
        managed: true,
        ..Default::default()
    };
    let invalid = root.join(std::ffi::OsString::from_vec(vec![b'x', 0xff]));
    assert!(relocate_tree(&original, &invalid).await.is_err());
    assert!(source.exists());
    let manager = crate::session::test_manager(crate::config::Config::default());
    let mut store = Store::default();
    store.worktrees.push(original.clone());
    manager.save_worktrees(&store).await.unwrap();
    let destination = root.join("destination");
    let mut moved = original.clone();
    moved.name = "destination".into();
    moved.path = destination.to_string_lossy().into_owned();
    let mut relocation = relocation::Relocations::new(store, vec![(0, moved.clone())])
        .expect("test relocation uses a catalog entry that exists");
    relocation
        .execute(&manager.workspace.configuration)
        .await
        .unwrap();
    assert_eq!(manager.worktree_records().worktrees[0].path, moved.path);
    relocation
        .rollback(&manager.workspace.configuration)
        .await
        .unwrap();
    assert!(!destination.exists());
    assert_eq!(manager.worktree_records().worktrees[0].path, original.path);
    assert_eq!(
        git(&source, &["rev-parse", "--show-toplevel"])
            .await
            .unwrap(),
        original.path
    );
    // Repeated cleanup remains safe after all moves have been restored.
    relocation
        .rollback(&manager.workspace.configuration)
        .await
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn selected_id_prefers_ids_then_a_unique_name_in_the_project() {
    let project = crate::config::ProjectCfg::named("repo").with_id("project");
    let row = |id: &str, project_id: &str, name: &str| Worktree {
        id: id.into(),
        project_id: project_id.into(),
        name: name.into(),
        ..Default::default()
    };
    let store = Store {
        worktrees: vec![
            row("a1", "project", "feature"),
            row("b2", "project", "a1"),
            row("c3", "other", "elsewhere"),
            row("d4", "project", "twin"),
            row("e5", "project", "twin"),
        ],
    };
    let pick = |selector| resolution::selected_id(&store, &project, selector);
    assert_eq!(pick("feature").unwrap(), "a1");
    assert_eq!(pick("d4").unwrap(), "d4");
    // Main, unknown names and other projects' names pass through for `resolve` to judge.
    for selector in ["", "main", "missing", "elsewhere"] {
        assert_eq!(pick(selector).unwrap(), selector);
    }
    assert!(pick("twin").unwrap_err().to_string().contains("use an ID"));
}

#[test]
fn selected_id_refuses_a_selector_that_is_both_an_id_or_main_and_a_name() {
    let project = crate::config::ProjectCfg::named("repo").with_id("project");
    let row = |id: &str, name: &str| Worktree {
        id: id.into(),
        project_id: "project".into(),
        name: name.into(),
        ..Default::default()
    };
    // Records written before names were reserved: `b2` is named like `a1`'s ID and
    // `c3` is named `main`. Neither the ID's owner nor the primary checkout is picked.
    let store = Store {
        worktrees: vec![row("a1", "feature"), row("b2", "a1"), row("c3", "main")],
    };
    let pick = |selector| resolution::selected_id(&store, &project, selector);
    let id_error = pick("a1").unwrap_err().to_string();
    assert!(
        id_error.contains("worktree ID") && id_error.contains("b2"),
        "{id_error}"
    );
    let main_error = pick("main").unwrap_err().to_string();
    assert!(
        main_error.contains("main checkout") && main_error.contains("c3"),
        "{main_error}"
    );
    // The other selectors stay unambiguous.
    assert_eq!(pick("feature").unwrap(), "a1");
    assert_eq!(pick("b2").unwrap(), "b2");
}

#[test]
fn worktree_names_refuse_tmux_and_shell_syntax() {
    for name in ["feature-1", "fix 12", "v1.2_rc+3", "user@topic", "日本語"] {
        check_name(name).unwrap();
    }
    for name in [
        "x#(touch${IFS}pwned)",
        "fix##12",
        "proj#H",
        "a;",
        "a;b",
        "$(id)",
        "`id`",
        "a|b",
        "a&b",
        "a>b",
        "a'b",
        "a\"b",
        "a\\b",
        "a{b}",
        "-flag",
        "a/b",
        "..",
        "",
        // Reserved for selectors: the main checkout and worktree IDs.
        "main",
        "0123456789abcdef",
    ] {
        check_name(name).unwrap_err();
    }
    // Only the exact ID shape is reserved; 8-character default names and near misses pass.
    for name in [
        "mainline",
        "0123abcd",
        "0123456789ABCDEF",
        "0123456789abcdef0",
    ] {
        check_name(name).unwrap();
    }
}

#[tokio::test]
async fn create_and_rename_refuse_names_with_tmux_format_syntax() {
    use crate::application::worktrees::WorktreeRequest;
    use crate::config::{Config, ProjectCfg};
    let root = repo();
    let mut cfg = Config::default();
    cfg.projects.push(ProjectCfg {
        name: "repo".into(),
        dir: root.to_string_lossy().into_owned(),
        ..Default::default()
    });
    let manager = crate::session::test_manager(cfg);
    let worktrees = || Worktrees::new(&crate::application::Application::from_runtime(&manager));
    let request = |name: &str| WorktreeRequest {
        project: "repo".into(),
        name: name.into(),
        ..Default::default()
    };
    // git check-ref-format accepts this branch name.
    Box::pin(worktrees().create_worktree(request("x#(touch${IFS}pwned)")))
        .await
        .unwrap_err();
    let worktree = Box::pin(worktrees().create_worktree(request("plain")))
        .await
        .unwrap();
    // Rename has no branch check, so spaces alone would pass.
    worktrees()
        .rename_worktree(
            "repo".into(),
            worktree.id.clone(),
            "x #(touch pwned)".into(),
        )
        .await
        .unwrap_err();
    // Rename cannot take a selector's reserved names either: `main` or another ID.
    for reserved in ["main".to_string(), worktree.id.clone()] {
        let error = worktrees()
            .rename_worktree("repo".into(), worktree.id.clone(), reserved)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("reserved"), "{error}");
    }
    assert!(Path::new(&worktree.path).exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn an_unnamed_worktree_takes_the_first_free_name_of_its_base() {
    use crate::application::worktrees::WorktreeRequest;
    let (root, manager, first) = Box::pin(local_worktree_fixture("hunt")).await;
    let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
    let create = |name: &str, base_name: &str| {
        Box::pin(worktrees.create_worktree(WorktreeRequest {
            project: "repo".into(),
            name: name.into(),
            base_name: base_name.into(),
            ..Default::default()
        }))
    };
    // `hunt` is a worktree, `hunt-2` a branch left by one, `hunt-3/x` blocks a branch
    // `hunt-3`, and `hunt-4` is a stray directory.
    for branch in ["hunt-2", "hunt-3/x"] {
        git(&root, &["branch", branch]).await.unwrap();
    }
    std::fs::create_dir(Path::new(&first.path).with_file_name("hunt-4")).unwrap();
    let next = create("", "hunt").await.unwrap();
    assert_eq!(
        (next.name.as_str(), next.initial_branch.as_str()),
        ("hunt-5", "hunt-5")
    );
    assert_eq!(create("", "docs").await.unwrap().name, "docs");
    // `main` is reserved, so its first name is numbered.
    assert_eq!(create("", "main").await.unwrap().name, "main-2");
    // A given name wins, and an unusable base is refused rather than searched forever.
    assert_eq!(create("own", "docs").await.unwrap().name, "own");
    let error = create("", "a/b").await.unwrap_err();
    assert!(
        format!("{error:#}").contains("invalid worktree name"),
        "{error:#}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// A project with a default (project-local) worktree root and one managed worktree.
async fn local_worktree_fixture(
    name: &str,
) -> (
    PathBuf,
    std::sync::Arc<crate::session::SessionRuntime>,
    Worktree,
) {
    use crate::application::worktrees::WorktreeRequest;
    let root = repo().canonicalize().unwrap();
    let manager = crate::session::test_manager(crate::config::Config {
        projects: vec![crate::config::ProjectCfg::at(
            "repo",
            root.to_string_lossy().into_owned(),
        )],
        ..Default::default()
    });
    let w = Box::pin(
        Worktrees::new(&crate::application::Application::from_runtime(&manager)).create_worktree(
            WorktreeRequest {
                project: "repo".into(),
                name: name.into(),
                ..Default::default()
            },
        ),
    )
    .await
    .unwrap();
    (root, manager, w)
}

#[tokio::test]
async fn recovery_never_marks_an_interrupted_allocations_empty_directory_ready() {
    let (root, manager, w) = Box::pin(local_worktree_fixture("interrupted")).await;
    let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
    // Recreate the state a daemon stop leaves between saving the `Allocating` record and
    // `git worktree add`: an empty directory under the clean main checkout, no branch.
    for args in [
        vec!["worktree", "remove", "--force", w.path.as_str()],
        vec!["branch", "-D", "interrupted"],
    ] {
        crate::test_support::run_git(&root, &args);
    }
    std::fs::create_dir(&w.path).unwrap();
    let mut store = manager.worktree_records();
    store.worktrees[0].phase = crate::worktrees::WorktreePhase::Allocating;
    manager.save_worktrees(&store).await.unwrap();
    // Git run in the empty directory answers for the main checkout: same repository,
    // HEAD equal to the recorded base, clean status.
    assert_eq!(
        git(Path::new(&w.path), &["rev-parse", "--verify", "HEAD"])
            .await
            .unwrap(),
        w.base
    );

    worktrees.recover_worktrees().await.unwrap();
    let recovered = manager.worktree_records();
    assert_eq!(
        recovered.worktrees[0].phase,
        crate::worktrees::WorktreePhase::Error
    );
    assert!(recovered.worktrees[0].error.contains("interrupted"));

    // A plain removal forgets the empty directory and its record; the main checkout stays.
    worktrees
        .remove_worktree("repo".into(), w.id.clone(), Actor::Host)
        .await
        .unwrap();
    assert!(!Path::new(&w.path).exists());
    assert!(manager.worktree_records().worktrees.is_empty());
    assert!(root.join("file").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn recovery_requires_a_managed_allocation_to_be_on_its_branch() {
    let (root, manager, w) = Box::pin(local_worktree_fixture("detached")).await;
    // `git worktree add --detach` finished, the daemon stopped before HEAD named the branch.
    git(
        Path::new(&w.path),
        &["update-ref", "--no-deref", "HEAD", &w.base],
    )
    .await
    .unwrap();
    let mut store = manager.worktree_records();
    store.worktrees[0].phase = crate::worktrees::WorktreePhase::Allocating;
    manager.save_worktrees(&store).await.unwrap();
    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .recover_worktrees()
        .await
        .unwrap();
    assert_eq!(
        manager.worktree_records().worktrees[0].phase,
        crate::worktrees::WorktreePhase::Error
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_removal_that_stops_mid_delete_leaves_no_ready_partial_checkout_and_can_be_retried() {
    let (root, manager, w) = Box::pin(local_worktree_fixture("stuck")).await;
    let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
    // An entry the daemon cannot unlink stops the recursive delete part-way.
    std::fs::write(Path::new(&w.path).join("kept"), "x").unwrap();
    let tombstone = root.join(format!(".worktrees/.slopd-removing-{}", w.id));
    STUCK_TOMBSTONES.lock().unwrap().push(tombstone.clone());
    let force = crate::worktrees::checkout::RemovalOptions {
        force: true,
        ..Default::default()
    };
    let error = worktrees
        .remove_selected_worktree("repo".into(), w.id.clone(), force, Actor::Host, always())
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("removing worktree files"),
        "{error:#}"
    );
    // The checkout path is gone as a whole, so nothing can attach to a partial tree,
    // and its Git registration is already retired.
    assert!(!Path::new(&w.path).exists());
    let record = &manager.worktree_records().worktrees[0];
    assert_eq!(record.phase, crate::worktrees::WorktreePhase::Error);
    let listing = git(&root, &["worktree", "list", "--porcelain"])
        .await
        .unwrap();
    assert!(!listing.contains(&w.path), "{listing}");
    assert!(tombstone.join("kept").exists());
    assert!(!tombstone.join("file").exists());

    // Once the entry can go, a plain retry deletes the parked tree and the record.
    worktrees
        .remove_worktree("repo".into(), w.id.clone(), Actor::Host)
        .await
        .unwrap();
    assert!(!tombstone.exists());
    assert!(manager.worktree_records().worktrees.is_empty());
    assert_eq!(
        git(&root, &["rev-parse", "stuck"]).await.unwrap(),
        w.base,
        "removal keeps the branch"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn recovery_settles_relocations_with_one_tree_and_forced_removal_forgets_the_rest() {
    let (root, manager, w) = Box::pin(local_worktree_fixture("before")).await;
    let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
    let relocating = |from: &str, to: &Path| {
        let mut store = manager.worktree_records();
        let record = &mut store.worktrees[0];
        record.phase = crate::worktrees::WorktreePhase::Relocating;
        record.relocation = Some(RelocationIntent {
            source: from.to_owned(),
            destination: to.to_string_lossy().into_owned(),
        });
        record.error = "Interrupted relocation.".into();
        store
    };

    // Stopped after the directory moved, before `git worktree repair`.
    let after = root.join(".worktrees/after");
    manager
        .save_worktrees(&relocating(&w.path, &after))
        .await
        .unwrap();
    std::fs::rename(&w.path, &after).unwrap();
    worktrees.recover_worktrees().await.unwrap();
    let settled = manager.worktree_records().worktrees[0].clone();
    assert_eq!(settled.phase, crate::worktrees::WorktreePhase::Ready);
    assert_eq!(Path::new(&settled.path), after);
    assert_eq!(settled.name, "after");
    assert!(settled.relocation.is_none() && settled.error.is_empty());
    assert_eq!(
        git(&after, &["rev-parse", "--show-toplevel"])
            .await
            .unwrap(),
        settled.path
    );
    assert!(
        git(&root, &["worktree", "list", "--porcelain"])
            .await
            .unwrap()
            .contains(&settled.path)
    );

    // Stopped before the move: the source is the checkout and stays where it is.
    let unmoved = root.join(".worktrees/unmoved");
    manager
        .save_worktrees(&relocating(&settled.path, &unmoved))
        .await
        .unwrap();
    worktrees.recover_worktrees().await.unwrap();
    let kept = manager.worktree_records().worktrees[0].clone();
    assert_eq!(kept.phase, crate::worktrees::WorktreePhase::Ready);
    assert_eq!(kept.path, settled.path);

    // Both paths exist: recovery cannot tell which tree to keep.
    let other = root.join(".worktrees/other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("precious"), "keep").unwrap();
    manager
        .save_worktrees(&relocating(&kept.path, &other))
        .await
        .unwrap();
    worktrees.recover_worktrees().await.unwrap();
    assert_eq!(
        manager.worktree_records().worktrees[0].phase,
        crate::worktrees::WorktreePhase::Relocating
    );
    let refused = worktrees
        .remove_worktree("repo".into(), w.id.clone(), Actor::Host)
        .await
        .unwrap_err();
    assert!(format!("{refused:#}").contains("force"), "{refused:#}");
    let force = crate::worktrees::checkout::RemovalOptions {
        force: true,
        ..Default::default()
    };
    worktrees
        .remove_selected_worktree("repo".into(), w.id.clone(), force, Actor::Host, always())
        .await
        .unwrap();
    assert!(manager.worktree_records().worktrees.is_empty());
    assert!(after.join("file").exists());
    assert!(other.join("precious").exists());
    // The project is no longer pinned by a record nothing could clear.
    crate::application::projects::Projects::new(&crate::application::Application::from_runtime(
        &manager,
    ))
    .remove_project("repo")
    .await
    .unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_checkout_with_a_dollar_in_its_path_launches_where_it_is() {
    use crate::config::{Config, ProjectCfg, SessionCfg};
    let root = repo();
    let checkout = root.with_extension("a$HOME");
    crate::test_support::run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            checkout.to_str().unwrap(),
        ],
    );
    let project = ProjectCfg {
        id: uuid::Uuid::new_v4().to_string(),
        ..ProjectCfg::at("repo", root.to_string_lossy().into_owned())
    };
    let store = Store {
        worktrees: vec![Worktree {
            id: "0123456789abcdef".into(),
            project_id: project.id.clone(),
            name: "dollar".into(),
            path: checkout.to_string_lossy().into_owned(),
            repository: root.join(".git").to_string_lossy().into_owned(),
            phase: WorktreePhase::Ready,
            ..Default::default()
        }],
    };
    let selected = resolution::resolve(&store, &project, "0123456789abcdef")
        .await
        .unwrap();
    let cfg = Config {
        projects: vec![project],
        ..Default::default()
    };
    let session = SessionCfg {
        cmd: Some("/usr/bin/true".into()),
        ..SessionCfg::named("worker").in_project("repo")
    };
    let args = crate::sandbox::build_argv(&cfg, &session, &selected).unwrap();
    let path = checkout.to_str().unwrap();
    assert!(
        args.windows(3)
            .any(|v| v[0] == "--bind" && v[1] == path && v[2] == path),
        "{args:?}"
    );
    // Trust covers the project's worktrees, not a folder inside this checkout.
    assert_eq!(
        crate::sandbox::worktree_root(&cfg, &selected),
        Some(root.join(".worktrees"))
    );
    assert_eq!(crate::sandbox::worktree_root(&cfg, &cfg.projects[0]), None);
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(checkout).unwrap();
}
