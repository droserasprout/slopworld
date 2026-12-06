use super::*;

#[test]
fn title_changes_push_at_most_once_per_interval_and_the_last_one_is_kept() {
    let pushes = TitlePushes::default();
    let start = Instant::now();
    assert!(pushes.admit(start), "the first title change pushes at once");
    pushes.published(start);
    // Twenty spinner steps within the interval all wait.
    for step in 1..=20 {
        assert!(!pushes.admit(start + Duration::from_millis(step * 40)));
    }
    assert!(!pushes.take_due(start + Duration::from_millis(900)));
    // The deferred push goes out once the interval passed, and only once.
    let due = start + TITLE_PUSH_INTERVAL;
    assert!(pushes.take_due(due));
    pushes.published(due);
    assert!(!pushes.take_due(due + TITLE_PUSH_INTERVAL * 3));
}

#[test]
fn any_published_list_carries_the_deferred_title() {
    let pushes = TitlePushes::default();
    let start = Instant::now();
    pushes.published(start);
    assert!(!pushes.admit(start + Duration::from_millis(10)));
    // A state change publishes the whole list, titles included.
    pushes.published(start + Duration::from_millis(20));
    assert!(!pushes.take_due(start + TITLE_PUSH_INTERVAL * 2));
}
