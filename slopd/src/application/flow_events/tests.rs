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

#[test]
fn callers_are_the_host_or_the_agent_their_credential_names() {
    let mut config = crate::config::Config::default();
    config.sessions.push(crate::config::SessionCfg {
        name: "slopd".into(),
        state_id: "0123456789abcdef".into(),
        ..Default::default()
    });
    assert_eq!(caller(&config, &Cap::Root), Actor::Host);
    let agent = |name: &str| {
        Cap::Scoped(AgentCredential {
            grantor: name.into(),
            sessions: Default::default(),
            level: crate::credentials::Level::Rw,
            revoked: Default::default(),
        })
    };
    // An agent named like the daemon stays an agent, with its stable identity.
    assert_eq!(
        caller(&config, &agent("slopd")),
        Actor::Agent {
            id: "0123456789abcdef".into(),
            name: "slopd".into()
        }
    );
    assert_eq!(
        caller(&config, &agent("flow:x#1")),
        Actor::Agent {
            id: String::new(),
            name: "flow:x#1".into()
        }
    );
}
