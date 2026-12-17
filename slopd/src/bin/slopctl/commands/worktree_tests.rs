use super::*;
use crate::tests::http_fixture::serve;

#[test]
fn create_posts_explicit_values_and_empty_defaults_to_the_selected_project() {
    for supplied in [false, true] {
        let (endpoint, server) = serve(
            "200 OK",
            r#"{"id":"tree","name":"feature","branch":"topic","path":"/tmp/tree"}"#,
        );
        let result = run(
            &endpoint,
            "agent",
            supplied,
            WorktreeArgs::Create {
                project: "my/repo & café".into(),
                name: supplied.then(|| "feature name".into()),
                base: supplied.then(|| "origin/main".into()),
                path: supplied.then(|| "/tmp/existing checkout".into()),
            },
        );
        let request = server.join().unwrap().unwrap();
        result.unwrap();
        assert!(
            request.starts_with(
                "POST /api/worktrees?project=my%2Frepo%20%26%20caf%C3%A9 HTTP/1.1\r\n"
            ),
            "{request}"
        );
        let headers = request.to_lowercase();
        assert!(headers.contains("x-slop-session: agent\r\n"));
        assert!(headers.contains("x-slop-token: secret\r\n"));
        let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(
            body,
            json!({"project": "my/repo & café",
            "name": if supplied { "feature name" } else { "" },
            "base": if supplied { "origin/main" } else { "" },
            "path": if supplied { "/tmp/existing checkout" } else { "" }})
        );
    }
}

#[test]
fn human_rows_include_checkout_errors_and_attached_sessions() {
    let row = json!({"id": "tree", "name": "feature", "branch": "topic", "path": "/tmp/tree",
        "error": "checkout missing", "attachments": ["coder", false, "reviewer"]});
    let expected =
        "tree  feature  topic\n  /tmp/tree\n  checkout missing\n  attached: coder, reviewer\n";
    assert_eq!(render_worktrees(&row), expected);
    assert_eq!(
        render_worktrees(
            &json!({"worktrees": [row, {"id": "bare", "error": "", "attachments": []}]}),
        ),
        format!("{expected}bare    \n  \n")
    );
    assert_eq!(render_worktrees(&json!({"worktrees": []})), "");
}

#[test]
fn list_and_remove_use_project_scoped_routes_without_request_bodies() {
    for removed in [false, true] {
        let (endpoint, server) = serve(
            "200 OK",
            if removed {
                r#"{"ok":true}"#
            } else {
                r#"{"worktrees":[]}"#
            },
        );
        let args = if removed {
            WorktreeArgs::Remove {
                project: "my/repo".into(),
                targets: vec!["tree/one".into()],
                options: RemoveOptions::default(),
            }
        } else {
            WorktreeArgs::List {
                project: "my/repo".into(),
            }
        };
        let result = run(&endpoint, "host", false, args);
        let request = server.join().unwrap().unwrap();
        result.unwrap();
        let route = if removed {
            "DELETE /api/worktrees/tree%2Fone"
        } else {
            "GET /api/worktrees"
        };
        assert!(
            request.starts_with(&format!("{route}?project=my%2Frepo HTTP/1.1\r\n")),
            "{request}"
        );
        assert_eq!(request.split_once("\r\n\r\n").unwrap().1, "");
    }
}

#[test]
fn create_preserves_daemon_refusal_instead_of_printing_success() {
    let (endpoint, server) = serve(
        "403 Forbidden",
        r#"{"error":"worktree permission required"}"#,
    );
    let result = run(
        &endpoint,
        "agent",
        false,
        WorktreeArgs::Create {
            project: "repo".into(),
            name: None,
            base: None,
            path: None,
        },
    );
    server.join().unwrap().unwrap();
    assert_eq!(result.unwrap_err(), "worktree permission required");
}

#[test]
fn mutation_rows_show_the_initial_branch_and_detached_checkouts_stay_blank() {
    let created = json!({"id": "tree", "name": "feature", "initial_branch": "feature",
        "path": "/tmp/tree", "managed": true});
    assert_eq!(
        render_worktrees(&created),
        "tree  feature  feature\n  /tmp/tree\n"
    );
    let moved = json!({"id": "tree", "name": "feature", "initial_branch": "feature",
        "branch": "topic", "head": "abc123", "path": "/tmp/tree"});
    assert_eq!(
        render_worktrees(&moved),
        "tree  feature  topic\n  /tmp/tree\n"
    );
    let detached = json!({"id": "tree", "name": "feature", "initial_branch": "feature",
        "head": "abc123", "path": "/tmp/tree"});
    assert_eq!(
        render_worktrees(&detached),
        "tree  feature  \n  /tmp/tree\n"
    );
}

#[test]
fn create_rejects_relative_checkout_paths() {
    use crate::cli::parse_command;
    let parse = |path: &str| {
        parse_command(&[
            "worktree".into(),
            "create".into(),
            "--project".into(),
            "repo".into(),
            "--path".into(),
            path.into(),
        ])
    };
    for path in ["./checkout", "checkout", "../x"] {
        let error = parse(path).unwrap_err();
        assert!(error.contains("absolute path"), "{path}: {error}");
    }
    for path in ["/srv/checkout", "~/checkout", "$HOME/checkout"] {
        parse(path).unwrap();
    }
}

#[test]
fn removal_summary_names_what_was_kept() {
    let all = RemoveOptions {
        delete_files: true,
        delete_branch: true,
        force: false,
    };
    assert_eq!(
        render_removed(&["one", "two"], RemoveOptions::default()),
        "Removed one.\nRemoved two.\nBranches and external checkout files retained.\n"
    );
    assert_eq!(
        render_removed(
            &["one"],
            RemoveOptions {
                delete_branch: false,
                ..all
            }
        ),
        "Removed one.\nBranches retained.\n"
    );
    assert_eq!(render_removed(&["one"], all), "Removed one.\n");
    assert_eq!(render_removed(&[], RemoveOptions::default()), "");
}

#[test]
fn remove_sends_names_and_requested_options_to_the_daemon() {
    let (endpoint, server) = serve("200 OK", r#"{"ok":true}"#);
    let result = run(
        &endpoint,
        "host",
        false,
        WorktreeArgs::Remove {
            project: "repo".into(),
            targets: vec!["feature name".into()],
            options: RemoveOptions {
                delete_files: true,
                delete_branch: true,
                force: true,
            },
        },
    );
    let request = server.join().unwrap().unwrap();
    result.unwrap();
    assert!(
        request.starts_with(
            "DELETE /api/worktrees/feature%20name?project=repo&delete_files=true&delete_branch=true&force=true HTTP/1.1\r\n"
        ),
        "{request}"
    );
}

#[test]
fn globs_expand_to_matching_names_and_every_target_is_attempted() {
    use crate::tests::http_fixture::serve_sequence;
    let listing = r#"{"worktrees":[{"id":"main","name":"main"},
        {"id":"a1","name":"agent-one"},{"id":"a2","name":"agent-two"},{"id":"k1","name":"keep"}]}"#;
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", listing.into()),
        ("400 Bad Request", r#"{"error":"dirty"}"#.into()),
        ("200 OK", r#"{"ok":true}"#.into()),
        (
            "400 Bad Request",
            r#"{"error":"no removable worktree gone"}"#.into(),
        ),
    ]);
    let error = run(
        &endpoint,
        "host",
        false,
        WorktreeArgs::Remove {
            project: "repo".into(),
            // The literal repeats a glob match by ID; it is removed once.
            targets: vec!["agent-*".into(), "a2".into(), "gone".into()],
            options: RemoveOptions::default(),
        },
    )
    .unwrap_err();
    let requests = server.join().unwrap().unwrap();
    for route in [
        "GET /api/worktrees?project=repo ",
        "DELETE /api/worktrees/a1?project=repo ",
        "DELETE /api/worktrees/a2?project=repo ",
        "DELETE /api/worktrees/gone?project=repo ",
    ] {
        assert_eq!(requests.matches(route).count(), 1, "{route}: {requests}");
    }
    assert!(!requests.contains("/api/worktrees/k1"), "{requests}");
    assert!(!requests.contains("/api/worktrees/main"), "{requests}");
    assert_eq!(
        error,
        "2 of 3 worktrees were not removed:\n  agent-one: dirty\n  gone: no removable worktree gone"
    );
}

#[test]
fn a_worktree_named_by_name_id_and_glob_is_removed_once() {
    use crate::tests::http_fixture::serve_sequence;
    let listing = r#"{"worktrees":[{"id":"main","name":"main"},
        {"id":"a1","name":"hunt-a"},{"id":"b2","name":"hunt-b"}]}"#;
    for (targets, deletes) in [
        // Name, then a glob matching it: one DELETE by the typed name.
        (vec!["hunt-a", "hunt-*"], vec!["hunt-a", "b2"]),
        // Name and ID of one worktree.
        (vec!["hunt-a", "a1"], vec!["hunt-a"]),
        // An ID typed after a glob that matched it.
        (vec!["hunt-*", "b2"], vec!["a1", "b2"]),
    ] {
        let mut responses = vec![("200 OK", listing.to_string())];
        responses.extend(
            deletes
                .iter()
                .map(|_| ("200 OK", r#"{"ok":true}"#.to_string())),
        );
        let (endpoint, server) = serve_sequence(responses);
        run(
            &endpoint,
            "host",
            false,
            WorktreeArgs::Remove {
                project: "repo".into(),
                targets: targets.iter().map(|&target| target.into()).collect(),
                options: RemoveOptions::default(),
            },
        )
        .unwrap();
        let requests = server.join().unwrap().unwrap();
        assert_eq!(
            requests.matches("DELETE ").count(),
            deletes.len(),
            "{targets:?}: {requests}"
        );
        for selector in deletes {
            let route = format!("DELETE /api/worktrees/{selector}?project=repo ");
            assert_eq!(requests.matches(&route).count(), 1, "{route}: {requests}");
        }
    }
}

#[test]
fn a_glob_without_matches_removes_nothing() {
    let (endpoint, server) = serve("200 OK", r#"{"worktrees":[{"id":"main","name":"main"}]}"#);
    let error = run(
        &endpoint,
        "host",
        false,
        WorktreeArgs::Remove {
            project: "repo".into(),
            targets: vec!["*".into()],
            options: RemoveOptions::default(),
        },
    )
    .unwrap_err();
    server.join().unwrap().unwrap();
    assert_eq!(error, "no worktree in project repo matches *");
}

#[test]
fn literal_targets_settle_only_on_one_listed_worktree() {
    let row = |id: &str, name: &str| RemovalTarget {
        selector: id.into(),
        label: name.into(),
    };
    let listed = [
        row("a1", "hunt-a"),
        row("b2", "a1"),
        row("c3", "twin"),
        row("d4", "twin"),
    ];
    assert_eq!(listed_id(&listed, "hunt-a"), Some("a1"));
    assert_eq!(listed_id(&listed, "c3"), Some("c3"));
    // One worktree's ID and another's name, two names, or nothing: the daemon decides.
    for target in ["a1", "twin", "main", "gone"] {
        assert_eq!(listed_id(&listed, target), None, "{target}");
    }
}

#[test]
fn land_posts_its_options_and_fails_on_any_blocker() {
    let (endpoint, server) = serve(
        "200 OK",
        r#"{"landed":false,"target":"main","from":"aaaaaaa1","to":"bbbbbbb2",
            "commits":[{"sha":"bbbbbbb2","subject":"Add it","signed":true}],
            "blockers":[{"code":"checklist_open","message":"SW-1 has 1 unchecked item: docs","overridable":true}],
            "steps":[{"name":"check","state":"refused","detail":"1 blocker"}]}"#,
    );
    let error = run(
        &endpoint,
        "lead",
        false,
        WorktreeArgs::Land {
            project: "repo".into(),
            target: "feature x".into(),
            options: LandOptions {
                dry_run: true,
                stop_sessions: true,
                ..Default::default()
            },
        },
    )
    .unwrap_err();
    assert_eq!(error, "feature x was not landed");
    let request = server.join().unwrap().unwrap();
    assert!(
        request.starts_with("POST /api/worktrees/feature%20x/land HTTP/1.1\r\n"),
        "{request}"
    );
    let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["project"], "repo");
    assert_eq!(body["dry_run"], true);
    assert_eq!(body["force_checklist"], false);
    assert_eq!(body["stop_sessions"], true);
    assert_eq!(body["skip_checks_reason"], "");
}

#[test]
fn land_reports_name_commits_blockers_and_the_git_calls_of_failed_steps() {
    let report = json!({"landed": true, "target": "main", "from": "aaaaaaa111", "to": "bbbbbbb222",
        "commits": [{"sha": "bbbbbbb222", "subject": "Add it", "signed": true}],
        "blockers": [],
        "steps": [
            {"name": "fast_forward", "state": "ok", "detail": "main: aaaaaaa..bbbbbbb (1 commit)"},
            {"name": "remove", "state": "failed", "detail": "attached",
             "calls": [{"cwd": "/w", "argv": ["git", "clean", "-fdX"], "exit": 1, "stderr_tail": "no"}]}]});
    let text = render_land(&report, false);
    assert!(
        text.starts_with("main → bbbbbbb  (aaaaaaa..bbbbbbb)\n  bbbbbbb  Add it  signed\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "remove       failed   attached\n  $ git clean -fdX  (in /w, exit 1)\n    no\n"
        ),
        "{text}"
    );
    assert!(text.ends_with("Landed on main.\n"), "{text}");
    let blocked = render_land(
        &json!({"blockers": [{"code": "review_moved", "message": "moved", "overridable": true},
            {"code": "dirty", "message": "files", "overridable": false},
            {"code": "attached", "message": "worker", "overridable": true}],
            "checks": [{"name": "client", "state": "passed", "run": "r1"},
                {"name": "daemon", "state": "missing", "run": "r2", "run_status": "failed"},
                {"name": "docs", "state": "missing"}, {"name": "web", "state": "not_needed"}]}),
        true,
    );
    assert!(
        blocked.starts_with(
            "Checks: client passed (run r1), daemon failed (run r2), docs never ran, web not needed\n"
        ),
        "{blocked}"
    );
    assert!(
        blocked.contains(
            "  review_moved: moved (--force-review)\n  dirty: files\n  attached: worker (--stop-sessions)\n"
        ),
        "{blocked}"
    );
}
