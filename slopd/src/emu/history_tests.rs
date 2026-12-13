use super::*;

/// Resident bytes of this process, from `/proc/self/statm`.
fn rss_bytes() -> usize {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
    let pages: usize = statm.split_whitespace().nth(1).unwrap().parse().unwrap();
    pages * 4096
}

/// Measurement, not a check. Run one width per process, since freed memory stays mapped:
/// `MEASURE_COLS=120 cargo test --release emu::history_tests::measure -- --ignored --nocapture`.
#[test]
#[ignore = "measurement; prints RSS per session"]
fn measure_mirror_memory_per_session() {
    let line = format!("{}\r\n", "x".repeat(60));
    let cols: u16 = std::env::var("MEASURE_COLS").map_or(120, |v| v.parse().unwrap());
    {
        let before = rss_bytes();
        let mut emus: Vec<SessionEmu> = (0..5).map(|_| SessionEmu::new(cols, 50)).collect();
        for e in &mut emus {
            for _ in 0..12_000 {
                e.feed(line.as_bytes());
            }
        }
        let full = rss_bytes();
        for e in &mut emus {
            e.resize(500, 200);
            e.resize(120, 34);
        }
        let after_wide = rss_bytes();
        // Kilobytes per session, of the five.
        let per_session = |bytes: usize| u32::try_from(bytes / 5 / 1000).unwrap_or(u32::MAX);
        println!(
            "{cols} cols: {} kB per session full; after 500x200 and back to 120x34: {} kB",
            per_session(full.saturating_sub(before)),
            per_session(after_wide.saturating_sub(before)),
        );
        drop(emus);
    }
}

fn numbered(e: &mut SessionEmu, from: usize, to: usize) {
    for n in from..to {
        e.feed(format!("line-{n:05}\r\n").as_bytes());
    }
}

fn snapshot_rows(e: &mut SessionEmu, off: usize) -> Vec<String> {
    let snapshot = e.scroll_snapshot(u32::try_from(off).unwrap());
    serialize_grid_rows(&snapshot.grid)
        .iter()
        .map(|row| strip_sgr(row).trim_end().to_string())
        .collect()
}

#[test]
fn full_scrollback_keeps_only_live_history_as_grid_cells() {
    let mut e = SessionEmu::new(120, 40);
    numbered(&mut e, 0, SCROLLBACK + 2_000);
    assert!(
        e.grid_history() <= LIVE_HISTORY,
        "grid holds {} history rows",
        e.grid_history()
    );
    assert_eq!(e.history_lines(), SCROLLBACK);
    assert_eq!(e.render().history, u32::try_from(SCROLLBACK).unwrap());
    // A row of ten characters costs bytes, not 120 cells of 24 bytes.
    assert!(
        e.history.heap_bytes() < SCROLLBACK * 200,
        "stored history takes {} bytes",
        e.history.heap_bytes()
    );
}

#[test]
fn scrollback_reads_the_same_rows_across_the_stored_boundary() {
    let mut e = SessionEmu::new(30, 5);
    numbered(&mut e, 0, SCROLLBACK + 300);
    // The newest line printed is on the screen's second-to-last row; the cursor row is blank.
    let newest = SCROLLBACK + 299;
    let live_top = newest - 3;
    for off in [
        1usize,
        50,
        LIVE_HISTORY - 1,
        LIVE_HISTORY,
        LIVE_HISTORY + 2,
        5_000,
        SCROLLBACK,
    ] {
        let rows = snapshot_rows(&mut e, off);
        let top = live_top - off;
        let expected: Vec<String> = (top..top + 5)
            .map(|n| {
                if n <= newest {
                    format!("line-{n:05}")
                } else {
                    String::new()
                }
            })
            .collect();
        assert_eq!(rows, expected, "offset {off}");
    }
    // Beyond the extent the view stops at the oldest row.
    let snapshot = e.scroll_snapshot(u32::MAX);
    assert_eq!(snapshot.off, u32::try_from(SCROLLBACK).unwrap());
}

#[test]
fn stored_history_keeps_styles_wide_glyphs_and_marks() {
    let mut e = SessionEmu::new(20, 3);
    e.feed("\x1b[1;31mred\x1b[0m plain 漢字 e\u{301}\r\n".as_bytes());
    let live = snapshot_rows_raw(&mut e, 1);
    numbered(&mut e, 0, LIVE_HISTORY + 10);
    let off = e.history_lines();
    let stored = snapshot_rows_raw(&mut e, off);
    assert_eq!(stored[0], live[0]);
}

fn snapshot_rows_raw(e: &mut SessionEmu, off: usize) -> Vec<String> {
    let snapshot = e.scroll_snapshot(u32::try_from(off).unwrap());
    serialize_grid_rows(&snapshot.grid)
        .iter()
        .map(|row| row.to_string())
        .collect()
}

#[test]
fn stored_history_rewraps_to_the_new_width() {
    let mut e = SessionEmu::new(10, 3);
    e.feed(b"abcdefghijklmnopqrstuvwxy\r\n");
    numbered(&mut e, 0, LIVE_HISTORY + 10);
    let top = e.history_lines();
    assert_eq!(
        snapshot_rows(&mut e, top),
        ["abcdefghij", "klmnopqrst", "uvwxy"]
    );
    e.resize(20, 3);
    let top = e.history_lines();
    assert_eq!(
        snapshot_rows(&mut e, top)[..2],
        ["abcdefghijklmnopqrst", "uvwxy"]
    );
    e.resize(5, 3);
    let top = e.history_lines();
    assert_eq!(snapshot_rows(&mut e, top), ["abcde", "fghij", "klmno"]);
    // Narrowing reflowed every line: the newest line still sits right above the screen.
    let rows = snapshot_rows(&mut e, 3);
    assert!(rows.iter().any(|row| row.starts_with("line-")), "{rows:?}");
}

#[test]
fn wide_glyphs_wrap_whole_in_stored_history() {
    let mut e = SessionEmu::new(5, 3);
    e.feed("ab漢字cd\r\n".as_bytes());
    numbered(&mut e, 0, LIVE_HISTORY + 10);
    e.resize(4, 3);
    let top = e.history_lines();
    let rows = snapshot_rows(&mut e, top);
    assert_eq!(rows[..3], ["ab漢", "字cd", "line"]);
}

#[test]
fn clearing_history_drops_stored_rows() {
    let mut e = SessionEmu::new(20, 4);
    numbered(&mut e, 0, LIVE_HISTORY + 100);
    assert!(e.history.rows() > 0);
    e.feed(b"\x1b[3J");
    assert_eq!(e.history_lines(), 0);
    assert_eq!(e.render().history, 0);
    numbered(&mut e, 0, LIVE_HISTORY + 100);
    e.feed(b"\x1bc");
    assert_eq!(e.history_lines(), 0);
}

#[test]
fn alternate_screen_hides_stored_history_until_it_returns() {
    let mut e = SessionEmu::new(20, 4);
    numbered(&mut e, 0, LIVE_HISTORY + 100);
    let primary = e.render().history;
    e.feed(b"\x1b[?1049h");
    assert_eq!(e.render().history, 0);
    e.feed(b"\x1b[?1049l");
    assert_eq!(e.render().history, primary);
}

#[test]
fn a_burst_larger_than_the_headroom_is_measured_exactly() {
    let mut e = SessionEmu::new(20, 4);
    e.feed(b"a\r\nb\r\nc\r\nd\r\n");
    let before = e.render().scrolled;
    e.feed(&b"x\r\n".repeat(SCROLL_HEADROOM * 3));
    assert_eq!(
        e.render().scrolled - before,
        u64::try_from(SCROLL_HEADROOM * 3).unwrap()
    );
    assert_eq!(
        snapshot_rows(&mut e, SCROLL_HEADROOM * 3)[..3],
        ["b", "c", "d"]
    );
}

#[test]
fn a_long_wrapped_line_reads_back_row_by_row() {
    let mut e = SessionEmu::new(10, 3);
    // 300 rows of one line, each row naming itself.
    let text: String = (0..300).map(|n| format!("row-{n:05} ")).collect();
    e.feed(text.as_bytes());
    e.feed(b"\r\n");
    numbered(&mut e, 0, LIVE_HISTORY + 10);
    let top = e.history_lines();
    for (off, row) in [(top, 0usize), (top - 1, 1), (top - 150, 150)] {
        let rows = snapshot_rows(&mut e, off);
        let expected: Vec<String> = (row..row + 3).map(|n| format!("row-{n:05}")).collect();
        assert_eq!(rows, expected, "offset {off}");
    }
}

#[test]
fn a_long_unbroken_line_on_a_narrow_screen_keeps_every_row() {
    // 20,000 cells at 20 columns is 1,000 rows without one line feed: more than the
    // headroom, so the chunks must also be bounded by bytes.
    let mut e = SessionEmu::new(20, 4);
    let before = e.render().scrolled;
    let text: String = (0..1_000usize)
        .flat_map(|row| {
            std::iter::repeat_n(char::from(b"abcdefghijklmnopqrstuvwxyz"[row % 26]), 20)
        })
        .collect();
    e.feed(text.as_bytes());
    e.feed(b"\r\n");
    // 1,000 rows plus the cursor row, less the four on screen.
    assert_eq!(e.history_lines(), 997);
    assert_eq!(e.render().scrolled - before, 997);
    let top = e.history_lines();
    assert_eq!(
        snapshot_rows(&mut e, top),
        [
            "a".repeat(20),
            "b".repeat(20),
            "c".repeat(20),
            "d".repeat(20)
        ]
    );
}

#[test]
fn a_wider_and_taller_screen_pulls_history_down() {
    let mut e = SessionEmu::new(30, 5);
    numbered(&mut e, 0, LIVE_HISTORY + 300);
    let newest = LIVE_HISTORY + 299;
    let history = e.history_lines();
    e.resize(40, 10);
    let frame = e.render();
    let rows: Vec<String> = frame
        .lines
        .iter()
        .map(|row| strip_sgr(row).trim_end().to_string())
        .collect();
    // Five rows came back from history, as tmux pulls them: the cursor stays at the bottom.
    let expected: Vec<String> = (newest - 8..=newest)
        .map(|n| format!("line-{n:05}"))
        .chain([String::new()])
        .collect();
    assert_eq!(rows, expected);
    assert_eq!(frame.cy, 9);
    assert_eq!(e.history_lines(), history - 5);
}

#[test]
fn a_wide_round_trip_leaves_no_wide_rows_in_the_grid() {
    let mut e = SessionEmu::new(120, 34);
    numbered(&mut e, 0, SCROLLBACK + 500);
    e.resize(500, 200);
    assert!(e.grid_history() <= LIVE_HISTORY);
    e.resize(120, 34);
    assert!(e.grid_history() <= LIVE_HISTORY);
    assert_eq!(e.history_lines(), SCROLLBACK);
    let top = e.history_lines();
    let oldest = snapshot_rows(&mut e, top);
    assert!(oldest[0].starts_with("line-"), "{oldest:?}");
}

#[test]
fn narrowing_reflows_grid_history_without_dropping_rows() {
    // Each line is ten rows at ten columns: the grid's 200 history rows become 2,000,
    // past its usual limit.
    let mut e = SessionEmu::new(120, 10);
    for n in 0..400 {
        e.feed(format!("L{n:03}{}\r\n", "-".repeat(96)).as_bytes());
    }
    e.resize(10, 10);
    assert!(e.grid_history() <= LIVE_HISTORY);
    // 400 lines of ten rows and the cursor row, less the ten on screen.
    assert_eq!(e.history_lines(), 400 * 10 + 1 - 10);
    let top = e.history_lines();
    assert_eq!(snapshot_rows(&mut e, top)[0], "L000------");
    // The row where the store and the grid met before the resize reads in order.
    for n in [150usize, 199, 200, 201, 250] {
        let off = top - n * 10;
        assert_eq!(
            snapshot_rows(&mut e, off)[0],
            format!("L{n:03}------"),
            "line {n}"
        );
    }
}

/// One grid row of `text` at `cols`, its last cell marked as wrapping when `wraps`.
fn grid_row(text: &str, cols: usize, wraps: bool) -> Vec<Cell> {
    let mut row: Vec<Cell> = (0..cols).map(|_| Cell::default()).collect();
    for (cell, c) in row.iter_mut().zip(text.chars()) {
        cell.c = c;
    }
    if wraps && let Some(last) = row.last_mut() {
        last.flags.insert(Flags::WRAPLINE);
    }
    row
}

fn stored_text(rows: &[Vec<Slot>]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            row.iter()
                .filter_map(|slot| match slot {
                    Slot::Ch(c, ..) => Some(*c),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

#[test]
fn reading_part_of_a_wrapped_line_above_newer_lines_returns_only_the_rows_asked_for() {
    let mut history = History::new(4);
    for (text, wraps) in [
        ("aaaa", true),
        ("bbbb", true),
        ("cccc", false),
        ("dd", false),
        ("ee", false),
    ] {
        history.push_row(&grid_row(text, 4, wraps));
    }
    assert_eq!(history.rows(), 5);
    // The wrapped line sits two rows above the newest; every window over it is exact.
    for skip in 0..5 {
        for count in 1..=5 - skip {
            let all = ["aaaa", "bbbb", "cccc", "dd", "ee"];
            let expected = &all[5 - skip - count..5 - skip];
            assert_eq!(
                stored_text(&history.rows_from_bottom(skip, count)),
                expected,
                "skip {skip}, count {count}"
            );
        }
    }
}
