//! `host.run` (allowlist, no shell, cwd, timeout, output cap) and `prompt` rendering.
use serde_json::json;

use crate::config::{LibraryItemCfg, LibraryItemKind};
use crate::flows::executor::host::OUTPUT_CAP;
use crate::flows::executor::tests::{Fixture, TREE};

fn script(text: &str) -> serde_json::Value {
    json!({"command": "sh", "args": ["-c", text, "flow"]})
}

#[tokio::test]
async fn only_allowlisted_programs_run() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    let refused = fixture
        .error(&ctx, "host.run", json!({"command": "echo"}))
        .await;
    assert!(refused.contains("`host_commands: echo`"), "{refused}");
    // Exact match: neither a path nor a prefix of an allowed program.
    ctx.host_commands = vec!["echo".into()];
    for command in ["/bin/echo", "ech", "echo "] {
        let refused = fixture
            .error(&ctx, "host.run", json!({"command": command}))
            .await;
        assert!(refused.contains("host_commands"), "{command}: {refused}");
    }
    let echoed = fixture
        .value(
            &ctx,
            "host.run",
            json!({"command": "echo", "args": ["a; b", "$HOME"]}),
        )
        .await;
    // Arguments reach the program as given: no shell expands them.
    assert_eq!(echoed["stdout"], "a; b $HOME\n");
    assert_eq!(
        (echoed["ok"].as_bool(), echoed["code"].as_i64()),
        (Some(true), Some(0))
    );
}

#[tokio::test]
async fn a_command_gets_its_environment_and_runs_in_the_project_or_a_worktree() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.host_commands = vec!["sh".into()];
    let mut args = script("printf '%s|%s' \"$GREETING\" \"$(pwd -P)\"");
    args["env"] = json!({"GREETING": "hello", "COUNT": 3});
    let project = fixture.value(&ctx, "host.run", args.clone()).await;
    let root = fixture.root.canonicalize().unwrap();
    assert_eq!(project["stdout"], format!("hello|{}", root.display()));
    args["cwd"] = json!(TREE);
    let tree = fixture.value(&ctx, "host.run", args.clone()).await;
    let path = fixture.tree.canonicalize().unwrap();
    assert_eq!(tree["stdout"], format!("hello|{}", path.display()));
    args["cwd"] = json!("nowhere");
    let unknown = fixture.error(&ctx, "host.run", args).await;
    assert!(unknown.contains("nowhere"), "{unknown}");
}

#[tokio::test]
async fn a_failure_or_a_timeout_is_a_value_and_output_is_capped() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.host_commands = vec!["sh".into()];
    let failed = fixture
        .value(&ctx, "host.run", script("echo oops >&2; exit 4"))
        .await;
    assert_eq!(
        (
            failed["ok"].as_bool(),
            failed["code"].as_i64(),
            failed["stderr"].as_str()
        ),
        (Some(false), Some(4), Some("oops\n"))
    );
    let mut slow = script("sleep 30");
    slow["timeout"] = json!("1s");
    let started = std::time::Instant::now();
    let timed_out = fixture.value(&ctx, "host.run", slow).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    assert_eq!(timed_out["ok"], false);
    assert!(timed_out["stderr"].as_str().unwrap().contains("timed out"));
    let chatty = fixture
        .value(
            &ctx,
            "host.run",
            script("head -c 200000 /dev/zero | tr '\\0' a"),
        )
        .await;
    assert_eq!(chatty["stdout"].as_str().unwrap().len(), OUTPUT_CAP);
    assert_eq!(chatty["ok"], true);
    let missing = fixture
        .error(
            &ctx,
            "host.run",
            json!({"command": "sh", "timeout": "later"}),
        )
        .await;
    assert!(missing.contains("timeout"), "{missing}");
}

#[tokio::test]
async fn a_prompt_renders_the_projects_library_prompt_with_its_variables() {
    let fixture = Fixture::with(&[], |config| {
        let prompt = |text: &str, project: &str| LibraryItemCfg {
            kind: LibraryItemKind::Prompt,
            project: project.into(),
            ..LibraryItemCfg::named("review-worktree").with_text(text)
        };
        config.library = vec![
            prompt(
                "Review {{ cards }} in {{project}} for {{who}} at {{n}}; {{unknown}}",
                "repo",
            ),
            LibraryItemCfg {
                name: "elsewhere-only".into(),
                ..prompt("Not here", "elsewhere")
            },
            LibraryItemCfg {
                kind: LibraryItemKind::Shell,
                ..LibraryItemCfg::named("shell-only").with_text("ls")
            },
        ];
    })
    .await;
    let ctx = fixture.ctx();
    let rendered = fixture
        .value(
            &ctx,
            "prompt",
            json!({"name": "review-worktree", "vars": {
                "cards": [{"$ref": "card", "id": "c1", "key": "SW-1"}, "SW-2"],
                "who": {"$ref": "agent", "id": "a1", "name": "agent"},
                "n": 2,
            }}),
        )
        .await;
    assert_eq!(
        rendered,
        "Review SW-1, SW-2 in repo for agent at 2; {{unknown}}"
    );
    for name in ["shell-only", "elsewhere-only", "missing"] {
        let error = fixture.error(&ctx, "prompt", json!({"name": name})).await;
        assert!(
            error.contains(&format!("no Library prompt {name}")),
            "{error}"
        );
    }
}
