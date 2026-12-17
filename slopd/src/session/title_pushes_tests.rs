use super::*;

#[test]
fn title_moves_send_at_most_one_delta_per_interval_holding_every_moved_session() {
    let pushes = TitlePushes::default();
    let start = Instant::now();
    assert_eq!(
        pushes.moved("a", start),
        ["a"],
        "the first move sends at once"
    );
    let mut deltas = 0;
    for step in 1..=20 {
        let name = if step % 2 == 0 { "a" } else { "b" };
        deltas += usize::from(
            !pushes
                .moved(name, start + Duration::from_millis(step * 40))
                .is_empty(),
        );
    }
    assert_eq!(deltas, 0, "moves inside the interval wait");
    assert!(
        pushes
            .take_due(start + Duration::from_millis(900))
            .is_empty()
    );
    let due = start + TITLE_PUSH_INTERVAL;
    assert_eq!(
        pushes.take_due(due),
        ["a", "b"],
        "one delta names each moved session once"
    );
    assert!(pushes.take_due(due + TITLE_PUSH_INTERVAL * 3).is_empty());
}

#[test]
fn a_published_list_carries_every_deferred_title() {
    let pushes = TitlePushes::default();
    let start = Instant::now();
    assert_eq!(pushes.moved("a", start), ["a"]);
    assert!(
        pushes
            .moved("a", start + Duration::from_millis(10))
            .is_empty()
    );
    pushes.published();
    assert!(pushes.take_due(start + TITLE_PUSH_INTERVAL * 2).is_empty());
}

#[test]
fn a_move_after_a_list_still_waits_out_the_delta_interval() {
    let pushes = TitlePushes::default();
    let start = Instant::now();
    assert_eq!(pushes.moved("a", start), ["a"]);
    pushes.published();
    assert!(
        pushes
            .moved("b", start + Duration::from_millis(500))
            .is_empty()
    );
    assert_eq!(pushes.take_due(start + TITLE_PUSH_INTERVAL), ["b"]);
}
