//! `agent.*` as a run: the project's agents, those attached to a worktree, the
//! permissions acting on them needs, and acting only on the agent authorized.
use serde_json::json;

use crate::config::PermissionScope;
use crate::flows::events::Actor;
use crate::flows::executor::tests::{AGENT, Fixture, STRANGER, TREE, agent_ref};

#[tokio::test]
async fn a_run_reads_its_projects_agents_and_its_owner_only() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    let agent = fixture
        .value(&ctx, "agent.get", json!({"name": "agent"}))
        .await;
    assert_eq!(
        agent,
        json!({"$type": "Agent", "id": AGENT, "name": "agent", "template": null})
    );
    let outside = fixture
        .error(&ctx, "agent.get", json!({"name": "stranger"}))
        .await;
    assert!(
        outside.contains("no agent stranger in this project"),
        "{outside}"
    );
    ctx.owner = Actor::Agent {
        id: STRANGER.into(),
        name: "stranger".into(),
    };
    assert_eq!(
        fixture
            .value(&ctx, "agent.get", json!({"name": "stranger"}))
            .await["id"],
        STRANGER
    );
}

#[tokio::test]
async fn agents_attached_to_a_worktree_are_listed() {
    let fixture = Fixture::with(&[], |config| {
        config.sessions[1].worktree = TREE.into();
    })
    .await;
    let ctx = fixture.ctx();
    let attached = fixture
        .value(&ctx, "agent.attached", json!({"worktree": TREE}))
        .await;
    let names: Vec<&str> = attached
        .as_array()
        .unwrap()
        .iter()
        .map(|agent| agent["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["other"]);
}

#[tokio::test]
async fn prompting_and_stopping_need_their_scopes() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.permissions.followup = PermissionScope::Deny;
    ctx.permissions.lifecycle = PermissionScope::Deny;
    let prompt = fixture
        .error(
            &ctx,
            "agent.prompt",
            json!({"agent": agent_ref("other", ""), "text": "hi"}),
        )
        .await;
    assert!(prompt.contains("`followup`"), "{prompt}");
    let stop = fixture
        .error(&ctx, "agent.stop", json!({"agent": "other"}))
        .await;
    assert!(stop.contains("`lifecycle`"), "{stop}");
    // Allowed, a prompt still needs a live agent: this one never started.
    ctx.permissions.followup = PermissionScope::ProjectAgents;
    let offline = fixture
        .error(
            &ctx,
            "agent.prompt",
            json!({"agent": "other", "text": "hi"}),
        )
        .await;
    assert!(offline.contains("not running"), "{offline}");
}

#[tokio::test]
async fn prompting_and_stopping_act_on_the_authorized_agent_not_its_name() {
    let fixture = Fixture::new(&[]).await;
    let session = |name: &str, identity: &str| {
        crate::config::SessionCfg::named(name)
            .in_project("repo")
            .with_state_id(identity)
    };
    // `other` is live; the run authorized an earlier agent of that name, since replaced.
    let cfg = fixture.app.sessions.session_cfg("other").await.unwrap();
    let mut input = fixture.manager.agent_input_fixture(cfg).await;
    let earlier = session("other", "replaced-agent");

    let prompted = super::prompt_authorized(&fixture.app, &earlier, "hi")
        .await
        .unwrap_err();
    assert!(
        prompted.to_string().contains("was replaced"),
        "{prompted:#}"
    );
    assert!(input.try_recv().is_err(), "the replacement got the prompt");

    let stopped = fixture
        .app
        .sessions
        .stop_identity(&earlier.name, &earlier.state_id)
        .await
        .unwrap_err();
    assert!(stopped.to_string().contains("was replaced"), "{stopped:#}");
    assert!(
        fixture.manager.live_config_fixture("other").await.is_some(),
        "the replacement was stopped"
    );
}
