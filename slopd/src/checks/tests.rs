//! Which checks a change needs, what counts as a check input, and the verdict on a run.
use super::runner::Ended;
use super::tree::Snapshot;
use super::*;

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|path| (*path).to_owned()).collect()
}

#[test]
fn a_check_is_needed_by_changes_under_its_paths_or_by_any_change_without_paths() {
    let web = paths(&["web/"]);
    assert!(needed(&web, &paths(&["web/src/a.ts"])));
    assert!(needed(&paths(&["./web/"]), &paths(&["web/a.ts"])));
    assert!(!needed(&web, &paths(&["slopd/src/main.rs"])));
    assert!(needed(&[], &paths(&["README.md"])));
    assert!(!needed(&[], &[]));
}

#[test]
fn manifests_and_recipes_are_check_inputs() {
    for path in [
        "justfile",
        "just/client.just",
        "slopd/Cargo.toml",
        "web/package.json",
    ] {
        assert!(inputs_changed(&paths(&[path])), "{path}");
    }
    assert!(!inputs_changed(&paths(&[
        "web/src/justfile.ts",
        "README.md"
    ])));
}

#[test]
fn a_passing_exit_fails_when_the_check_changed_head_or_tracked_files() {
    let before = Snapshot {
        contents: "one".into(),
        head: "a".into(),
        tracked: String::new(),
        tree: Some("t".into()),
    };
    let passed = judge(Ended::Exited(Some(0)), &before, Some(&before));
    assert_eq!(passed, (RunStatus::Passed, Some(0), String::new()));
    let edited = Snapshot {
        tracked: " M src/a.rs\0".into(),
        ..before.clone()
    };
    let (status, _, detail) = judge(Ended::Exited(Some(0)), &before, Some(&edited));
    assert_eq!(
        (status, detail.as_str()),
        (RunStatus::Failed, "check changed tracked files")
    );
    let moved = Snapshot {
        head: "b".into(),
        ..before.clone()
    };
    assert_eq!(
        judge(Ended::Exited(Some(0)), &before, Some(&moved)).2,
        "check moved HEAD"
    );
    assert_eq!(
        judge(Ended::Exited(Some(101)), &before, Some(&before)),
        (RunStatus::Failed, Some(101), "exit 101".into())
    );
    assert_eq!(judge(Ended::TimedOut, &before, None).0, RunStatus::TimedOut);
    assert_eq!(judge(Ended::Canceled, &before, None).0, RunStatus::Canceled);
    assert_eq!(
        judge(Ended::Exited(None), &before, Some(&before)).0,
        RunStatus::Failed
    );
}

#[test]
fn the_command_hash_names_the_command() {
    assert_eq!(command_sha("true"), command_sha("true"));
    assert_ne!(command_sha("true"), command_sha("false"));
    assert_eq!(command_sha("x").len(), 64);
}

fn passed(id: &str, check: &str, tree: &str, command: &str) -> CheckRun {
    CheckRun {
        id: id.into(),
        check: check.into(),
        tree: tree.into(),
        command_sha: command_sha(command),
        status: RunStatus::Passed,
        ..CheckRun::default()
    }
}

#[test]
fn only_a_passed_run_on_the_same_clean_tree_and_command_vouches_for_a_check() {
    let checks = vec![
        crate::config::CheckCfg {
            name: "client".into(),
            command: "just client-test".into(),
            paths: paths(&["web/"]),
            timeout_s: 60,
            network: false,
        },
        crate::config::CheckCfg {
            name: "daemon".into(),
            command: "just daemon-test".into(),
            paths: paths(&["slopd/"]),
            timeout_s: 60,
            network: false,
        },
    ];
    let changed = paths(&["web/a.ts"]);
    let state = |runs: &[CheckRun]| {
        verdicts(&checks, &changed, "tree1", runs)
            .into_iter()
            .map(|verdict| (verdict.state, verdict.run))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        state(&[passed("r1", "client", "tree1", "just client-test")]),
        [
            (CheckState::Passed, "r1".into()),
            (CheckState::NotNeeded, String::new())
        ]
    );
    // A new commit is a new tree.
    assert_eq!(
        state(&[passed("r1", "client", "tree0", "just client-test")])[0].0,
        CheckState::Missing
    );
    // A dirty run recorded no tree.
    assert_eq!(
        state(&[passed("r1", "client", "", "just client-test")])[0].0,
        CheckState::Missing
    );
    // A changed command needs a new run.
    assert_eq!(
        state(&[passed("r1", "client", "tree1", "just old")])[0].0,
        CheckState::Missing
    );
    let failed = CheckRun {
        status: RunStatus::Failed,
        ..passed("r2", "client", "tree1", "just client-test")
    };
    let verdict = &verdicts(&checks, &changed, "tree1", &[failed])[0];
    assert_eq!(
        (
            verdict.state,
            verdict.run.as_str(),
            verdict.run_status.clone()
        ),
        (CheckState::Missing, "r2", "failed".to_owned())
    );
}

#[test]
fn status_names_match_their_serde_names() {
    for status in [
        RunStatus::Queued,
        RunStatus::Running,
        RunStatus::Passed,
        RunStatus::Failed,
        RunStatus::TimedOut,
        RunStatus::Canceled,
        RunStatus::Interrupted,
    ] {
        assert_eq!(serde_json::to_value(status).unwrap(), status.as_str());
    }
}
