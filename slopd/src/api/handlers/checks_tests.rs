use super::*;
use crate::config::{AgentPermissions, Config, ProjectCfg, ProjectScope, SessionCfg};

fn scoped(grantor: &str) -> (Cap, HeaderMap) {
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::shared::protocol::SESSION_HEADER,
        grantor.parse().unwrap(),
    );
    let cap = Cap::Scoped(crate::credentials::AgentCredential {
        grantor: grantor.into(),
        revoked: Default::default(),
    });
    (cap, headers)
}

#[tokio::test]
async fn starting_checks_needs_worktree_management_and_logs_need_a_known_run() {
    let agent = |name: &str, worktrees: ProjectScope| SessionCfg {
        name: name.into(),
        project: "own".into(),
        permissions: AgentPermissions {
            worktrees,
            ..Default::default()
        },
        ..Default::default()
    };
    let manager = crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("own", "/tmp")],
        sessions: vec![
            agent("plain", ProjectScope::Deny),
            agent("manager", ProjectScope::Project),
        ],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let start = |grantor: &str| {
        let (cap, headers) = scoped(grantor);
        Box::pin(start_checks(
            State(manager.clone()),
            Extension(cap),
            None,
            headers,
            Proto(wire::StartChecksReq {
                project: "own".into(),
                worktree: "missing".into(),
                ..Default::default()
            }),
        ))
    };
    assert_eq!(start("plain").await.unwrap_err().0, StatusCode::FORBIDDEN);
    // Admitted: the catalog has no such worktree.
    assert_eq!(
        start("manager").await.unwrap_err().0,
        StatusCode::BAD_REQUEST
    );
    let (cap, headers) = scoped("manager");
    let log = check_log(
        State(manager.clone()),
        Extension(cap),
        headers,
        Path("none".into()),
    )
    .await
    .unwrap_err();
    assert_eq!(log.0, StatusCode::NOT_FOUND);
    let (cap, headers) = scoped("manager");
    let Proto(listed) = list_checks(
        State(manager.clone()),
        Extension(cap),
        headers,
        Query(ChecksQuery {
            project: "own".into(),
            worktree: String::new(),
        }),
    )
    .await
    .unwrap();
    assert!(listed.runs.is_empty());
}
