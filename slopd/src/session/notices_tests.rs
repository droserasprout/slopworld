use super::super::*;
use super::*;

fn agent(state: State, worked_ms: u64) -> Live {
    let mut live = Live::new(SessionCfg {
        name: "agent".into(),
        ..SessionCfg::default()
    });
    live.state = state;
    let now = tokio::time::Instant::now();
    live.working_since = (state == State::Working).then_some(now);
    live.activity_at = Some(now + Duration::from_millis(worked_ms));
    live
}

#[test]
fn a_turn_ends_when_a_working_agent_goes_idle() {
    let live = agent(State::Working, 60_000);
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
    let idle = agent(State::Idle, 0);
    assert!(SessionNotice::turn_end("agent", &idle, State::Idle).is_none());
}

/// The wall clock runs on while the host is suspended, and can be set; neither is work.
#[test]
fn a_turn_does_not_count_wall_time_the_daemon_did_not_run() {
    let mut live = agent(State::Working, 5_000);
    live.state_since = 1_000;
    live.last_change = 1_000 + 8 * 3_600_000;
    assert_eq!(live.worked(), Duration::from_secs(5));
}

#[tokio::test]
async fn a_turn_restored_after_a_daemon_restart_keeps_the_time_it_already_took() {
    let mut live = agent(State::Down, 0);
    let two_minutes_ago = crate::clock::unix_ms() - 120_000;
    live.restore_state(State::Working, two_minutes_ago, Duration::ZERO);
    assert!(
        live.worked() >= Duration::from_secs(120),
        "{:?}",
        live.worked()
    );
    live.restore_state(State::Idle, 1, Duration::ZERO);
    assert_eq!(live.worked(), Duration::ZERO);

    // The host slept for most of it.
    live.restore_state(State::Working, two_minutes_ago, Duration::from_secs(115));
    assert!(
        live.worked() < Duration::from_secs(30),
        "{:?}",
        live.worked()
    );
    // Earlier sleep, longer than the turn.
    live.restore_state(State::Working, two_minutes_ago, Duration::from_secs(9_000));
    assert_eq!(live.worked(), Duration::ZERO);
}

#[test]
fn only_workers_the_user_spawned_report_turn_ends() {
    let mut worker = agent(State::Working, 60_000);
    worker.role = SessionRole::Agent(AgentLifetime::Temporary);
    worker.cfg.worker = true;

    worker.cfg.parent_id = crate::tasks::HOST.into();
    assert!(SessionNotice::turn_end("w", &worker, State::Idle).is_some());

    worker.cfg.parent_id = "parent-state-id".into();
    assert!(SessionNotice::turn_end("w", &worker, State::Idle).is_none());
    // A blocked worker still needs the user: its parent cannot answer a prompt.
    assert!(SessionNotice::bell("w", &worker, 1).is_some());
}

#[test]
fn host_terminals_raise_no_session_notices() {
    let mut live = agent(State::Working, 60_000);
    live.role = SessionRole::HostShell;
    assert!(SessionNotice::turn_end("shell", &live, State::Idle).is_none());
    assert!(SessionNotice::bell("shell", &live, 1).is_none());
}

#[test]
fn notices_use_the_label_when_one_is_set() {
    let mut live = agent(State::Working, 0);
    live.cfg.label = Some("  Reviewer ".into());
    assert!(matches!(
        SessionNotice::bell("agent", &live, 1),
        Some(SessionNotice::NeedsInput { label, .. }) if label == "Reviewer"
    ));
}

#[test]
fn durations_read_at_a_glance() {
    assert_eq!(duration(40_999), "40s");
    assert_eq!(duration(130_000), "2m 10s");
    assert_eq!(duration(3_900_000), "1h 5m");
}

#[test]
fn a_died_notice_quotes_the_last_output_lines_without_styles_or_the_tmux_dead_line() {
    let screen: Vec<String> = [
        "\u{1b}[1mStarting\u{1b}[0m",
        "",
        "first",
        "\u{1b}[31mError: API key expired\u{1b}[0m",
        "  see https://example.invalid/help  ",
        "",
        "Pane is dead (status 1, Fri Dec 11 19:00:28 2026)",
    ]
    .map(String::from)
    .into();
    assert_eq!(
        died_body("exit status 1, signal ", Some(&screen)),
        "Exit status 1 · first · Error: API key expired · see https://example.invalid/help"
    );
    assert_eq!(
        died_body("exit status , signal 9", None),
        "Killed by signal 9"
    );
    assert_eq!(
        died_body("pane disappeared; exit status unknown", Some(&[])),
        "pane disappeared; exit status unknown"
    );
}

#[test]
fn a_died_notice_keeps_the_end_of_long_output() {
    let screen = vec!["x".repeat(500), "the reason".into()];
    let body = died_body("exit status 2, signal ", Some(&screen));
    assert!(body.starts_with("Exit status 2 · …x"));
    assert!(body.ends_with("x · the reason"));
    assert_eq!(
        body.chars().count(),
        "Exit status 2 · ".chars().count() + DIED_TAIL_CHARS
    );
}
