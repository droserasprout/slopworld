use super::*;
use std::time::Duration;

#[test]
fn duration_observations_keep_their_requested_units() {
    let duration = Duration::from_micros(1_234_567);
    assert_eq!(duration_ms(duration), 1_234);
    assert_eq!(duration_us(duration), 1_234_567);
    assert_eq!(duration_ms(Duration::ZERO), 0);
    assert_eq!(duration_us(Duration::ZERO), 0);
}

#[test]
fn duration_observations_saturate_before_wire_integer_overflow() {
    assert_eq!(duration_ms(Duration::MAX), u64::MAX);
    assert_eq!(duration_us(Duration::MAX), u64::MAX);
    assert_eq!(duration_ms(Duration::from_millis(u64::MAX)), u64::MAX);
    assert_eq!(duration_us(Duration::from_micros(u64::MAX)), u64::MAX);
}

#[test]
fn a_poll_timer_is_due_at_first_and_then_once_a_period() {
    let timer = PollTimer::new(Duration::from_secs(2));
    let start = tokio::time::Instant::now();
    assert_eq!(timer.due_in(start), Duration::ZERO);
    assert!(timer.claim(start));
    assert!(!timer.claim(start));
    assert_eq!(timer.due_in(start), Duration::from_secs(2));
    let next = start + Duration::from_secs(2);
    assert!(!timer.claim(next.checked_sub(Duration::from_millis(1)).unwrap()));
    assert_eq!(timer.due_in(next), Duration::ZERO);
    assert!(timer.claim(next));
}
