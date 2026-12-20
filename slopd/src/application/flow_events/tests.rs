//! Actor naming for recorded authors and authenticated callers, and the event builder's
//! cause.
use super::*;
use crate::credentials::{AgentCredential, Cap};

#[test]
fn author_names_map_to_their_actors() {
    assert_eq!(actor("host", Some("ignored")), Actor::Host);
    assert_eq!(actor("slopd", None), Actor::Daemon);
    assert_eq!(
        actor("flow:deliver#r1", None),
        Actor::Run {
            flow: "deliver".into(),
            run: "r1".into()
        }
    );
    assert_eq!(
        actor("worker", Some("0123456789abcdef")),
        Actor::Agent {
            id: "0123456789abcdef".into(),
            name: "worker".into()
        }
    );
    assert_eq!(
        actor("gone", None),
        Actor::Agent {
            id: String::new(),
            name: "gone".into()
        }
    );
    // A malformed run label is an ordinary name.
    assert!(matches!(actor("flow:#r1", None), Actor::Agent { .. }));
}

#[test]
fn events_take_their_cause_from_a_run_actor() {
    let kind = EventKind::TaskRemoved { task: "t".into() };
    let by_run = event("p", actor("flow:deliver#r1", None), kind.clone());
    assert_eq!(
        by_run.cause,
        Some(Cause {
            flow: "deliver".into(),
            run: "r1".into()
        })
    );
    assert!(by_run.at_ms > 0);
    assert_eq!(event("p", Actor::Host, kind).cause, None);
}

#[tokio::test]
async fn admitted_callers_keep_their_authenticated_identity() {
    let config = crate::config::Config {
        sessions: vec![
            crate::config::SessionCfg {
                name: "slopd".into(),
                state_id: "0123456789abcdef".into(),
                ..Default::default()
            },
            crate::config::SessionCfg {
                name: "worker".into(),
                state_id: "fedcba9876543210".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let sessions = crate::session::test_manager(config);
    let agent = |name: &str| {
        Cap::Scoped(AgentCredential {
            grantor: name.into(),
            sessions: Default::default(),
            level: crate::credentials::Level::Rw,
            revoked: Default::default(),
        })
    };
    assert_eq!(admitted(&sessions, &Cap::Root, "").await, Actor::Host);
    assert_eq!(admitted(&sessions, &Cap::Root, "host").await, Actor::Host);
    // An agent named like the daemon stays an agent, with its stable identity.
    assert_eq!(
        admitted(&sessions, &agent("slopd"), "").await,
        Actor::Agent {
            id: "0123456789abcdef".into(),
            name: "slopd".into()
        }
    );
    // A scoped credential's principal wins over whatever caller label it sends.
    assert_eq!(
        admitted(&sessions, &agent("flow:x#1"), "flow:x#1").await,
        Actor::Agent {
            id: String::new(),
            name: "flow:x#1".into()
        }
    );
    // Root callers label themselves: a flow run, or a session the root token speaks for.
    assert_eq!(
        admitted(&sessions, &Cap::Root, "flow:deliver#r1").await,
        Actor::Run {
            flow: "deliver".into(),
            run: "r1".into()
        }
    );
    assert_eq!(
        admitted(&sessions, &Cap::Root, "worker").await,
        Actor::Agent {
            id: "fedcba9876543210".into(),
            name: "worker".into()
        }
    );
}
