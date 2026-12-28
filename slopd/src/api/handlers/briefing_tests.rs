//! Whose briefing the route answers with; `application/briefing_tests.rs` covers the choice.
use super::*;
use crate::config::{Config, ProjectCfg, SessionCfg};
use crate::shared::protocol::SESSION_HEADER;

fn app() -> App {
    let mut project = ProjectCfg::at("repo", "/tmp");
    project.instructions = "Speak plainly.".into();
    let mut worker = SessionCfg::named("worker").in_project("repo");
    worker.worker = true;
    let mut main = SessionCfg::named("main-agent").in_project("repo");
    main.worktree = "main".into();
    crate::application::test_application(Config {
        projects: vec![project],
        sessions: vec![worker, main, SessionCfg::named("loner")],
        ..Default::default()
    })
}

async fn read(app: &App, cap: Cap, session: Option<&str>) -> Result<wire::BriefingReply, u16> {
    let mut headers = HeaderMap::new();
    if let Some(session) = session {
        headers.insert(SESSION_HEADER, session.parse().unwrap());
    }
    get_briefing(State(app.clone()), Extension(cap), headers)
        .await
        .map(|reply| reply.0)
        .map_err(|error| error.0.as_u16())
}

#[tokio::test]
async fn an_agent_reads_only_its_own_briefing() {
    let app = app();
    let own = read(&app, Cap::scoped("worker"), None).await.unwrap();
    assert!(own.worker);
    assert_eq!(own.project, "Speak plainly.");
    // No worktree: the main checkout.
    assert_eq!(own.checkout, Some(wire::BriefingCheckout::default()));
    // The main checkout has two spellings and one briefing.
    let main = read(&app, Cap::scoped("main-agent"), None).await.unwrap();
    assert_eq!(main.checkout, own.checkout);
    // The session header names nobody for a scoped token.
    for named in ["loner", "host"] {
        assert_eq!(
            read(&app, Cap::scoped("worker"), Some(named))
                .await
                .unwrap(),
            own
        );
    }
    let loner = read(&app, Cap::scoped("loner"), Some("worker"))
        .await
        .unwrap();
    assert!(!loner.worker);
    assert_eq!(loner.project, "");
    assert_eq!(loner.checkout, None);
    assert!(loner.rules.iter().all(|rule| rule.id != "asking"));
}

#[tokio::test]
async fn root_reads_the_hosts_briefing_or_the_agents_it_names() {
    let app = app();
    let host = read(&app, Cap::Root, Some("host")).await.unwrap();
    assert_eq!(host.rules.len(), 5);
    assert_eq!(host.checkout, None);
    assert!(!host.worker && host.project.is_empty());
    let worker = read(&app, Cap::Root, Some("worker")).await.unwrap();
    assert!(worker.worker);
    assert_eq!(read(&app, Cap::Root, None).await, Err(400));
    assert_eq!(read(&app, Cap::Root, Some("gone")).await, Err(400));
    // A deleted agent's token no longer has a briefing.
    assert_eq!(read(&app, Cap::scoped("gone"), None).await, Err(400));
}
