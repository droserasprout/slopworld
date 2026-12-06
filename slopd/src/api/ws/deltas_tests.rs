use super::*;

fn rows(lines: &[&str]) -> Arc<[Arc<str>]> {
    lines.iter().map(|line| Arc::from(*line)).collect()
}

fn frame(name: &str, seq: u64, lines: &[&str]) -> ScreenView {
    ScreenView {
        input_timings: Vec::new(),
        name: name.into(),
        seq,
        cols: 80,
        rows: u16::try_from(lines.len()).unwrap(),
        cx: 0,
        cy: 0,
        off: 0,
        history: 0,
        scrolled: 0,
        cursor_shape: 0,
        cursor_blink: false,
        app_mouse: false,
        app_drag: false,
        alt_screen: false,
        title: String::new(),
        request_id: 0,
        lines: rows(lines),
    }
}

/// The client-side reconstruction the wire contract describes.
fn apply(before: &[&str], view: &wire::ScreenView) -> Vec<String> {
    let shift = view.shift as usize;
    let mut out: Vec<String> = (0..before.len())
        .map(|row| {
            before
                .get(row + shift)
                .map_or_else(String::new, |s| (*s).to_owned())
        })
        .collect();
    for (row, line) in view.delta_rows.iter().zip(&view.lines) {
        out[*row as usize] = line.clone();
    }
    out
}

fn indices(plan: &Plan) -> (u32, Vec<usize>) {
    (plan.shift, plan.rows.iter().map(|(row, _)| *row).collect())
}

#[test]
fn unchanged_rows_are_not_resent() {
    let plan = plan(&rows(&["a", "b", "c"]), &rows(&["a", "x", "c"]));
    assert_eq!(indices(&plan), (0, vec![1]));
}

#[test]
fn scrolled_output_resends_only_new_rows() {
    let plan = plan(
        &rows(&["1", "2", "3", "4", "5"]),
        &rows(&["3", "4", "5", "6", "7"]),
    );
    assert_eq!(indices(&plan), (2, vec![3, 4]));
}

#[test]
fn a_repeated_blank_top_row_does_not_force_a_scroll() {
    let before = rows(&["", "a", "", "b"]);
    let after = rows(&["", "a", "", "c"]);
    assert_eq!(indices(&plan(&before, &after)), (0, vec![3]));
}

#[test]
fn vacated_rows_are_resent_unless_empty() {
    let plan = plan(&rows(&["1", "2", "3", "4"]), &rows(&["2", "3", "4", ""]));
    assert_eq!(indices(&plan), (1, vec![]));
}

#[test]
fn deltas_follow_only_delivered_frames_of_opted_in_panes() {
    let mut deltas = ScreenDeltas::default();
    // Panes that did not opt in always use the shared complete encoding.
    assert!(deltas.project(&frame("a", 1, &["x"])).is_none());
    deltas.commit();

    deltas.enable("a");
    assert!(deltas.project(&frame("a", 1, &["1", "2", "3"])).is_none());
    deltas.commit();

    // An undelivered frame must not become the baseline.
    let lost = deltas.project(&frame("a", 2, &["9", "9", "9"])).unwrap();
    assert_eq!(lost.base_seq, Some(1));

    let next = deltas.project(&frame("a", 3, &["2", "3", "4"])).unwrap();
    assert_eq!(next.base_seq, Some(1));
    assert_eq!(apply(&["1", "2", "3"], &next), ["2", "3", "4"]);
    deltas.commit();

    let after = deltas.project(&frame("a", 4, &["2", "3", "5"])).unwrap();
    assert_eq!((after.base_seq, after.delta_rows), (Some(3), vec![2]));
}

#[test]
fn history_replies_and_geometry_changes_send_complete_frames() {
    let mut deltas = ScreenDeltas::default();
    deltas.enable("a");
    deltas.project(&frame("a", 1, &["1", "2"]));
    deltas.commit();

    let mut history = frame("a", 1, &["old", "older"]);
    history.request_id = 7;
    history.off = 3;
    assert!(deltas.project(&history).is_none());
    deltas.commit();
    // The history reply did not replace the live baseline.
    assert_eq!(
        deltas
            .project(&frame("a", 2, &["1", "3"]))
            .unwrap()
            .base_seq,
        Some(1)
    );
    deltas.commit();

    assert!(deltas.project(&frame("a", 3, &["1", "3", "4"])).is_none());
    deltas.commit();
    let mut wider = frame("a", 4, &["1", "3", "4"]);
    wider.cols = 100;
    assert!(deltas.project(&wider).is_none());
}

#[test]
fn resubscribing_restarts_and_unsubscribing_stops_deltas() {
    let mut deltas = ScreenDeltas::default();
    deltas.enable("a");
    deltas.project(&frame("a", 1, &["1"]));
    deltas.commit();
    deltas.enable("a");
    assert!(deltas.project(&frame("a", 2, &["2"])).is_none());

    // A frame staged before unsubscribe cannot revive the pane on commit.
    deltas.disable("a");
    deltas.commit();
    assert!(deltas.project(&frame("a", 3, &["3"])).is_none());
}

#[test]
fn resubscribing_during_a_send_keeps_the_next_frame_complete() {
    let mut deltas = ScreenDeltas::default();
    deltas.enable("a");
    deltas.project(&frame("a", 1, &["1"]));
    deltas.commit();
    // Frame 2 is staged and still sending when intake handles unsub and sub.
    assert!(deltas.project(&frame("a", 2, &["2"])).is_some());
    deltas.disable("a");
    deltas.enable("a");
    deltas.commit();
    assert!(deltas.project(&frame("a", 3, &["3"])).is_none());

    // A restart without unsubscribing is the same race.
    deltas.commit();
    assert!(deltas.project(&frame("a", 4, &["4"])).is_some());
    deltas.enable("a");
    deltas.commit();
    assert!(deltas.project(&frame("a", 5, &["5"])).is_none());
}

#[test]
fn restarting_one_pane_keeps_another_panes_staged_frame() {
    let mut deltas = ScreenDeltas::default();
    deltas.enable("a");
    deltas.enable("b");
    deltas.project(&frame("b", 1, &["1"]));
    deltas.enable("a");
    deltas.commit();
    assert_eq!(
        deltas.project(&frame("b", 2, &["2"])).unwrap().base_seq,
        Some(1)
    );
}
