use super::super::*;
use super::*;

fn agent(state: State, state_since: u64, last_change: u64) -> Live {
    let mut live = Live::new(SessionCfg {
        name: "agent".into(),
        ..SessionCfg::default()
    });
    live.state = state;
    live.state_since = state_since;
    live.last_change = last_change;
    live
}

#[test]
fn a_turn_ends_when_a_working_agent_goes_idle() {
    let live = agent(State::Working, 1_000, 61_000);
    match SessionNotice::turn_end("agent", &live, State::Idle) {
        Some(SessionNotice::TurnEnded {
            name,
            label,
            worked_ms,
        }) => {
            assert_eq!((name.as_str(), label.as_str()), ("agent", "agent"));
            assert_eq!(worked_ms, 60_000);
        }
        other => panic!("expected a turn end, got {other:?}"),
    }
    assert!(SessionNotice::turn_end("agent", &live, State::Working).is_none());
    assert!(SessionNotice::turn_end("agent", &live, State::Down).is_none());
    let idle = agent(State::Idle, 0, 0);
    assert!(SessionNotice::turn_end("agent", &idle, State::Idle).is_none());
}

#[test]
fn host_terminals_raise_no_session_notices() {
    let mut live = agent(State::Working, 0, 60_000);
    live.role = SessionRole::HostShell;
    assert!(SessionNotice::turn_end("shell", &live, State::Idle).is_none());
    assert!(SessionNotice::bell("shell", &live).is_none());
}

#[test]
fn notices_use_the_label_when_one_is_set() {
    let mut live = agent(State::Working, 0, 0);
    live.cfg.label = Some("  Reviewer ".into());
    assert!(matches!(
        SessionNotice::bell("agent", &live),
        Some(SessionNotice::NeedsInput { label, .. }) if label == "Reviewer"
    ));
}

#[test]
fn durations_read_at_a_glance() {
    assert_eq!(duration(40_999), "40s");
    assert_eq!(duration(130_000), "2m 10s");
    assert_eq!(duration(3_900_000), "1h 5m");
}
