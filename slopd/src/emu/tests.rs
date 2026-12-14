use super::render::{activity_row_hash, hash_rows};
use super::*;

#[test]
fn direct_feed_matches_title_filter_across_chunk_boundaries() {
    let mut inputs = vec![
        b"plain\ttext\r\nnext\x08!\x07".to_vec(),
        b"\x1bkprivate title\x1b\\visible".to_vec(),
        b"\x1bkcancelled\x18visible".to_vec(),
        b"\x1bkcancelled\x1b\x1avisible".to_vec(),
        b"\x1bkembedded\x1b\x1bescape\x1b\\visible".to_vec(),
        "\x1b]2;OSC title\x07👩‍💻e\u{301}\x1b[31mstyled\x1b[0m"
            .as_bytes()
            .to_vec(),
        b"\x1b]52;c;aGVsbG8=\x07\x1b[?2004h\x1b[?1002h".to_vec(),
    ];
    inputs.push(format!("\x1bk{}visible", "x".repeat(TMUX_TITLE_MAX + 1)).into_bytes());
    for input in inputs {
        for chunk_size in 1..=input.len() {
            let mut direct = SessionEmu::new(20, 3);
            let mut filtered = SessionEmu::new(20, 3);
            for chunk in input.chunks(chunk_size) {
                direct.feed(chunk);
                filtered.feed_tmux_titles(chunk);
                assert_same_frame(&direct.render(), &filtered.render());
                assert_eq!(direct.take_clip(), filtered.take_clip());
                assert_eq!(
                    direct.bracketed_paste_enabled(),
                    filtered.bracketed_paste_enabled()
                );
            }
            direct.feed(b"");
            filtered.feed_tmux_titles(b"");
            assert_same_frame(&direct.render(), &filtered.render());
        }
    }
}

fn assert_same_frame(actual: &Frame, expected: &Frame) {
    assert_eq!(actual.lines, expected.lines);
    assert_eq!(actual.content_hash, expected.content_hash);
    assert_eq!(actual.activity_hash, expected.activity_hash);
    assert_eq!(actual.history, expected.history);
    assert_eq!((actual.cx, actual.cy), (expected.cx, expected.cy));
    assert_eq!(actual.cursor_shape, expected.cursor_shape);
    assert_eq!(actual.cursor_blink, expected.cursor_blink);
    assert_eq!(actual.app_mouse, expected.app_mouse);
    assert_eq!(actual.app_drag, expected.app_drag);
    assert_eq!(actual.alt_screen, expected.alt_screen);
    assert_eq!(actual.title, expected.title);
    assert_eq!(actual.bell, expected.bell);
}

#[test]
fn cached_aggregate_hashes_match_current_rows_after_damage_and_invalidation() {
    fn check(emu: &mut SessionEmu) {
        let frame = emu.render();
        let grid = emu.capture_visible_grid();
        let activity: Vec<_> = grid.iter().map(|row| activity_row_hash(row)).collect();
        assert_eq!(frame.activity_hash, hash_rows(&activity));
        assert_eq!(frame.content_hash, benchmark_content_hash(&frame.lines));
    }

    let mut emu = SessionEmu::new(20, 3);
    for text in [
        "plain",
        "",
        "\x1b[1;2H",
        "\x1b[31mstyled\x1b[0m",
        "\r\none\r\ntwo\r\nthree",
        "\x1b[?1049halternate",
        "\x1b[?1049l",
        "\x1b[H\x1b[48;2;30;30;30m ",
        "\x1b[H\x1b[38;2;20;20;20m⠁",
        "\x1b[2J",
    ] {
        emu.feed(text.as_bytes());
        check(&mut emu);
        check(&mut emu);
    }
    emu.scroll_snapshot(1);
    check(&mut emu);
    for (cols, rows) in [(10, 2), (30, 5)] {
        emu.resize(cols, rows);
        check(&mut emu);
    }
}

#[test]
fn truncated_clusters_preserve_following_standalone_emoji() {
    for marks in [handler::MAX_CELL_MARKS - 1, handler::MAX_CELL_MARKS] {
        for chunk_size in [1, 4096] {
            let mut emu = SessionEmu::new(20, 2);
            let prefix = format!("😀{}", "\u{301}".repeat(marks));
            emu.feed(prefix.as_bytes());
            // Exercise both a retained and a discarded joiner at the limit,
            // including continuations split across feed calls and renders.
            for _ in 0..3 {
                for chunk in "\u{200d}😀".as_bytes().chunks(chunk_size) {
                    emu.feed(chunk);
                    emu.render();
                }
            }
            emu.feed("😎🚀Z".as_bytes());
            let row = &emu.term.grid()[Line(0)];
            assert_eq!(
                row[Column(0)].zerowidth().unwrap().len(),
                handler::MAX_CELL_MARKS
            );
            assert_eq!(row[Column(2)].c, '😎');
            assert_eq!(row[Column(4)].c, '🚀');
            assert_eq!(row[Column(6)].c, 'Z');
            assert_eq!(emu.render().cx, 7);

            emu.feed("\x1b[H😀\u{200d}🚀😎".as_bytes());
            let row = &emu.term.grid()[Line(0)];
            assert_eq!(row[Column(0)].zerowidth().unwrap(), &['\u{200d}', '🚀']);
            assert_eq!(row[Column(2)].c, '😎');
        }
    }
}

#[test]
fn combining_storage_is_bounded_and_recovers_after_overwrite() {
    for (prefix, tail) in [
        ("x", "\u{1f3fb}"),
        ("x", "\u{301}"),
        ("", "\u{301}"),
        ("界", "\u{301}"),
        ("😀", "\u{200d}😀"),
        ("x", "\u{fe0f}"),
    ] {
        let mut emu = SessionEmu::new(20, 2);
        emu.feed(prefix.as_bytes());
        for _ in 0..4 {
            emu.feed(tail.repeat(4096).as_bytes());
            let retained = emu.term.grid()[Line(0)][Column(0)]
                .zerowidth()
                .unwrap_or_default()
                .len();
            assert!(
                retained <= handler::MAX_CELL_MARKS,
                "{prefix:?} {tail:?}: {retained}"
            );
        }
        emu.feed(b"\x1b[HZ");
        emu.feed("\u{301}".as_bytes());
        let cell = &emu.term.grid()[Line(0)][Column(0)];
        assert_eq!(cell.c, 'Z');
        assert_eq!(cell.zerowidth().unwrap(), &['\u{301}']);
    }
}

#[test]
fn cursor_updates_reuse_blank_history_extent_until_history_can_change() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"\r\n\r\n");
    assert_eq!(e.render().history, 0);
    assert_eq!(e.history_extent_cache, Some(0));
    e.feed(b"\x1b[1;1H");
    assert_eq!(e.history_extent_cache, Some(0));
    assert_eq!(e.render().history, 0);
    e.feed(b"content");
    assert_eq!(e.history_extent_cache, None);
    e.render();
    e.resize(21, 2);
    assert_eq!(e.history_extent_cache, None);
}

#[test]
fn inline_header_insertion_does_not_expose_initial_blank_padding() {
    // Reduced from a recorded fresh Codex startup: insert a six-row header in
    // an eight-row scrolling region, with a blank row before and after it.
    let bytes = b"\x1b[?2026h\x1b[1;8r\x1b[H\r\none\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\n\r\n\x1b[r\x1b[?2026l";
    let mut e = SessionEmu::new(20, 12);
    for byte in bytes {
        e.feed(std::slice::from_ref(byte));
    }
    assert_eq!(e.history_lines(), 1, "VT padding stays in the raw grid");
    let live = e.render();
    assert_eq!(live.history, 0);
    assert!(live.lines[0].contains("one"));
    let ScrollSnapshot {
        off: achieved,
        history,
        ..
    } = e.scroll_snapshot(1);
    assert_eq!((achieved, history), (0, 0));
    assert_eq!(e.render().content_hash, live.content_hash);

    e.feed(b"\x1b[12;1Htail\r\nnext");
    assert_eq!(e.render().history, 1, "real output becomes accessible");
    let ScrollSnapshot {
        off: achieved,
        history,
        ..
    } = e.scroll_snapshot(100);
    assert_eq!(
        (achieved, history),
        (1, 1),
        "the padding prefix stays hidden"
    );
}

#[test]
fn history_keeps_blank_separators_and_styled_spaces() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"old\r\n\r\nlive\r\nnext");
    assert_eq!(
        e.render().history,
        2,
        "blank separator follows real history"
    );
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"\x1b[41m  \x1b[0m\r\nlive\r\nnext");
    assert_eq!(
        e.render().history,
        1,
        "colored space is not untouched padding"
    );
}

#[test]
fn renders_plain_text() {
    let mut e = SessionEmu::new(20, 3);
    e.feed(b"hello");
    let f = e.render();
    assert_eq!(f.lines.len(), 3);
    assert_eq!(f.lines[0].as_ref(), "\x1b[0mhello");
    assert_eq!((f.cx, f.cy), (5, 0));
    assert_eq!(f.cursor_shape, 0);
    assert!(f.cursor_blink);
}

#[test]
fn repeated_renders_reuse_cached_rows() {
    let mut e = SessionEmu::new(20, 3);
    e.feed(b"hello");
    let first = e.render();
    let second = e.render();

    assert_eq!(first.content_hash, second.content_hash);
    assert!(
        first
            .lines
            .iter()
            .zip(&second.lines)
            .all(|(old, new)| Arc::ptr_eq(old, new))
    );
}

#[test]
fn scrolled_output_keeps_the_rows_that_only_moved() {
    let mut e = SessionEmu::new(20, 4);
    e.feed(b"one\r\ntwo\r\nthree\r\nfour");
    let first = e.render();
    e.feed(b"\r\nfive");
    let second = e.render();
    assert_eq!(second.scrolled, first.scrolled + 1);
    for row in 0..3 {
        assert!(
            Arc::ptr_eq(&first.lines[row + 1], &second.lines[row]),
            "row {row} was serialized again"
        );
    }
    assert_eq!(second.content_hash, benchmark_content_hash(&second.lines));
    e.feed(b"\x1b[1;1HXX\r\nsix");
    let third = e.render();
    assert!(!Arc::ptr_eq(&second.lines[0], &third.lines[0]));
    assert_eq!(third.content_hash, benchmark_content_hash(&third.lines));
}

#[test]
fn activity_keeps_real_braille_text_and_background_changes() {
    let mut emu = SessionEmu::new(80, 24);
    emu.feed(b"\x1b[48;2;30;30;30m ");
    let blank = emu.render();
    emu.feed("\x1b[H\x1b[38;2;20;20;20m⠁".as_bytes());
    let particle = emu.render();
    assert_eq!(blank.activity_hash, particle.activity_hash);
    assert_ne!(blank.content_hash, particle.content_hash);
    // A full render and a partial render must compute identical activity fingerprints.
    emu.render_cache.invalidate();
    assert_eq!(particle.activity_hash, emu.render().activity_hash);
    emu.feed("\x1b[H\x1b[38;2;240;240;240m⠁".as_bytes());
    let visible_braille = emu.render();
    assert_ne!(particle.activity_hash, visible_braille.activity_hash);
    emu.feed("\x1b[H\x1b[38;2;20;20;20m⠃".as_bytes());
    assert_ne!(particle.activity_hash, emu.render().activity_hash);
    emu.feed(b"\x1b[H\x1b[48;2;60;60;60m ");
    assert_ne!(blank.activity_hash, emu.render().activity_hash);
}

#[test]
fn cursor_only_damage_does_not_rebuild_rows() {
    let mut e = SessionEmu::new(20, 3);
    e.feed(b"hello");
    let first = e.render();
    e.feed(b"\x1b[2;8H");
    let second = e.render();

    assert!(
        first
            .lines
            .iter()
            .zip(&second.lines)
            .all(|(old, new)| Arc::ptr_eq(old, new))
    );
    assert_eq!(first.content_hash, second.content_hash);
    assert_eq!((second.cx, second.cy), (7, 1));
}

#[test]
fn one_cell_damage_rebuilds_only_its_row() {
    let mut e = SessionEmu::new(20, 3);
    e.feed(b"row zero\r\nrow one");
    let first = e.render();
    e.feed(b"\x1b[2;4HX");
    let second = e.render();

    assert!(Arc::ptr_eq(&first.lines[0], &second.lines[0]));
    assert!(!Arc::ptr_eq(&first.lines[1], &second.lines[1]));
    assert_ne!(first.content_hash, second.content_hash);
}

#[test]
fn hyperlink_damage_rebuilds_a_row_when_the_uri_changes() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"\x1b]8;;https://a.example\x1b\\linked\x1b]8;;\x1b\\");
    let first = e.render();
    e.feed(b"\x1b[1;1H\x1b]8;;https://b.example\x1b\\linked\x1b]8;;\x1b\\");
    let second = e.render();

    assert!(!Arc::ptr_eq(&first.lines[0], &second.lines[0]));
    assert!(second.lines[0].contains("https://b.example"));
    assert!(!second.lines[0].contains("https://a.example"));
}

#[test]
fn wide_character_damage_updates_the_spacer_cell() {
    let mut actual = SessionEmu::new(20, 2);
    actual.feed("你X".as_bytes());
    let first = actual.render();
    actual.feed(b"\x1b[1;2HY");
    let actual_frame = actual.render();

    // Force a full refresh in the reference emulator so the cached partial path is compared
    // with the complete grid after writing over the wide character's spacer.
    let mut expected = SessionEmu::new(20, 2);
    expected.feed("你X".as_bytes());
    drop(expected.render());
    drop(expected.scroll_snapshot(1));
    expected.feed(b"\x1b[1;2HY");
    let expected_frame = expected.render();

    assert!(!Arc::ptr_eq(&first.lines[0], &actual_frame.lines[0]));
    assert_eq!(actual_frame.lines, expected_frame.lines);
}

#[test]
fn accumulated_damage_is_compared_against_the_final_grid() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"start");
    let first = e.render();
    e.feed(b"\x1b[1;1HA");
    e.feed(b"\x1b[1;2HB");
    let frame = e.render();

    assert!(!Arc::ptr_eq(&first.lines[0], &frame.lines[0]));
    assert!(frame.lines[0].contains("AB"));
}

#[test]
fn style_only_damage_changes_content_hash() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"X");
    let first = e.render();
    e.feed(b"\x1b[1;1H\x1b[31mX");
    let second = e.render();

    assert!(!Arc::ptr_eq(&first.lines[0], &second.lines[0]));
    assert_ne!(first.lines[0], second.lines[0]);
    assert_ne!(first.content_hash, second.content_hash);
}

#[test]
fn erasing_text_rebuilds_the_row_to_blank() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"text");
    let first = e.render();
    e.feed(b"\x1b[1;1H\x1b[2K");
    let frame = e.render();

    assert!(!Arc::ptr_eq(&first.lines[0], &frame.lines[0]));
    assert_eq!(frame.lines[0].as_ref(), "\x1b[0m");
}

#[test]
fn resize_and_scroll_force_full_refreshes() {
    let mut e = SessionEmu::new(20, 3);
    e.feed(b"one\r\ntwo\r\nthree\r\nfour");
    let before_resize = e.render();

    e.resize(20, 2);
    let resized = e.render();
    assert_eq!(resized.lines.len(), 2);
    assert!(
        before_resize
            .lines
            .iter()
            .take(2)
            .zip(&resized.lines)
            .all(|(old, new)| !Arc::ptr_eq(old, new))
    );

    drop(e.scroll_snapshot(1));
    let after_scroll = e.render();
    assert!(
        resized
            .lines
            .iter()
            .zip(&after_scroll.lines)
            .all(|(old, new)| !Arc::ptr_eq(old, new))
    );
}

#[test]
fn alternate_screen_transitions_force_full_refreshes() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"primary");
    let primary_before = e.render();

    e.feed(b"\x1b[?1049halt");
    let alternate = e.render();
    assert!(alternate.alt_screen);
    assert!(
        primary_before
            .lines
            .iter()
            .zip(&alternate.lines)
            .all(|(old, new)| !Arc::ptr_eq(old, new))
    );

    e.feed(b"\x1b[?1049l");
    let primary = e.render();
    assert!(!primary.alt_screen);
    assert!(
        alternate
            .lines
            .iter()
            .zip(&primary.lines)
            .all(|(old, new)| !Arc::ptr_eq(old, new))
    );
}

#[test]
fn metadata_only_damage_reuses_rows() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"stable");
    let first = e.render();
    e.feed(b"\x1b]0;new title\x07\x1b[?1000h");
    let second = e.render();

    assert!(
        first
            .lines
            .iter()
            .zip(&second.lines)
            .all(|(old, new)| Arc::ptr_eq(old, new))
    );
    assert_eq!(first.content_hash, second.content_hash);
    assert_eq!(second.title, "new title");
    assert!(second.app_mouse);
}

#[test]
fn pinned_emoji_widths_match_tmux() {
    #[derive(serde::Deserialize)]
    struct Probe {
        line: usize,
        status: String,
        text: String,
        width: u16,
    }
    let output = std::process::Command::new("python3")
        .args(["-m", "tools.terminal.unicode_width_probe"])
        .current_dir(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap(),
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let probes: Vec<Probe> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(probes.len(), 5225);
    assert_eq!(
        probes.iter().filter(|p| p.status == "unqualified").count(),
        243
    );
    let mut mismatches = Vec::new();
    for probe in &probes {
        let mut emu = SessionEmu::new(200, 3);
        emu.feed(format!("{}X", probe.text).as_bytes());
        let width = emu.render().cx - 1;
        if width != probe.width {
            mismatches.push(format!(
                "line {} {} {:?}: tmux={}, mirror={}",
                probe.line, probe.status, probe.text, probe.width, width
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} width mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn text_default_emoji_bases_match_tmux_two_cell_widths() {
    for base in ['☝', '⛹', '✌', '✍', '🏋', '🏌', '🕴', '🕵', '🖐'] {
        for suffix in ["", "🏻", "🏿", "\u{fe0f}", "\u{fe0e}"] {
            let text = format!("{base}{suffix}");
            let input = format!("{text}x");
            for chunk_size in [1, input.len()] {
                let mut emu = SessionEmu::new(20, 2);
                for chunk in input.as_bytes().chunks(chunk_size) {
                    emu.feed(chunk);
                    emu.render();
                }
                let frame = emu.render();
                assert_eq!((frame.cx, frame.cy), (3, 0), "{text}");
                assert!(frame.lines[0].contains(&text), "{text}");
                assert!(frame.lines[0].ends_with("\x1b[3Gx"), "{text}");
            }
        }
    }
}

#[test]
fn text_default_hand_preserves_following_space() {
    for suffix in ["д", " д", "  д"] {
        let input = format!("🖐{suffix}");
        for chunk_size in [1, input.len()] {
            let mut actual = SessionEmu::new(20, 2);
            let mut reference = SessionEmu::new(20, 2);
            reference.feed(format!("界{suffix}").as_bytes());
            for chunk in input.as_bytes().chunks(chunk_size) {
                actual.feed(chunk);
                actual.render();
            }
            let frame = actual.render();
            let expected = reference.render();
            assert_eq!(usize::from(frame.cx), 2 + suffix.chars().count());
            assert_eq!(
                frame.lines[0].as_ref(),
                expected.lines[0].replace('界', "🖐")
            );
            println!("{input:?}: cursor={}, row={:?}", frame.cx, frame.lines[0]);
        }
    }
}

#[test]
fn tmux_wide_overrides_preserve_wrapping_insertion_and_overwrite() {
    for base in ['✍', '🏌'] {
        // Compare placement and flags against the engine's ordinary wide path.
        for prefix in ["", "a", "ab", "abc", "abcde\r\x1b[4h", "abc\x1b[?7l"] {
            let mut actual = SessionEmu::new(4, 2);
            let mut expected = SessionEmu::new(4, 2);
            actual.feed(format!("{prefix}{base}").as_bytes());
            expected.feed(format!("{prefix}界").as_bytes());
            let frame = actual.render();
            let reference = expected.render();
            assert_eq!(
                (frame.cx, frame.cy),
                (reference.cx, reference.cy),
                "{prefix:?}"
            );
            for (line, reference) in frame.lines.iter().zip(&reference.lines) {
                assert_eq!(
                    line.as_ref(),
                    reference.replace('界', &base.to_string()),
                    "{prefix:?}"
                );
            }
            actual.feed(b"\x1b[HZ\x1b[K");
            expected.feed(b"\x1b[HZ\x1b[K");
            assert_eq!(actual.render().lines[0], expected.render().lines[0]);
        }
    }
}

#[test]
fn preserves_zero_width_emoji_components_with_cell_width() {
    let mut e = SessionEmu::new(20, 2);
    e.feed("👩‍💻x".as_bytes());
    let line = e.render().lines[0].to_string();
    assert_eq!(line, "\x1b[0m\x1b[3;2z👩‍💻\x1b[3Gx");

    let mut keycap = SessionEmu::new(20, 2);
    keycap.feed("1️⃣x".as_bytes());
    assert_eq!(
        keycap.render().lines[0].as_ref(),
        "\x1b[0m\x1b[3;2z1️⃣\x1b[3Gx"
    );

    let mut flag = SessionEmu::new(20, 2);
    flag.feed("🇺🇾x".as_bytes());
    assert_eq!(
        flag.render().lines[0].as_ref(),
        "\x1b[0m\x1b[2;2z🇺🇾\x1b[3Gx"
    );

    let mut modifier = SessionEmu::new(20, 2);
    modifier.feed("👍🏻x".as_bytes());
    assert_eq!(
        modifier.render().lines[0].as_ref(),
        "\x1b[0m\x1b[2;2z👍🏻\x1b[3Gx"
    );

    let mut gender = SessionEmu::new(20, 2);
    gender.feed("🧎‍♂️x".as_bytes());
    assert_eq!(
        gender.render().lines[0].as_ref(),
        "\x1b[0m\x1b[4;2z🧎‍♂️\x1b[3Gx"
    );

    let mut handshake = SessionEmu::new(30, 2);
    handshake.feed("🫱🏻‍🫲🏼 E14.0 handshake".as_bytes());
    assert_eq!(
        handshake.render().lines[0].as_ref(),
        "\x1b[0m\x1b[5;2z🫱🏻‍🫲🏼\x1b[3G E14.0 handshake"
    );

    let mut single_tone = SessionEmu::new(30, 2);
    single_tone.feed("🤝🏻 E14.0 handshake".as_bytes());
    assert_eq!(
        single_tone.render().lines[0].as_ref(),
        "\x1b[0m\x1b[2;2z🤝🏻\x1b[3G E14.0 handshake"
    );

    let mut qualified_heart = SessionEmu::new(30, 2);
    qualified_heart.feed("❤️‍🔥x".as_bytes());
    assert_eq!(
        qualified_heart.render().lines[0].as_ref(),
        "\x1b[0m\x1b[4;2z❤️‍🔥\x1b[3Gx"
    );

    let mut unqualified_heart = SessionEmu::new(30, 2);
    unqualified_heart.feed("❤‍🔥x".as_bytes());
    assert_eq!(
        unqualified_heart.render().lines[0].as_ref(),
        "\x1b[0m\x1b[3;1z❤‍🔥x"
    );

    let mut exclamation = SessionEmu::new(30, 2);
    exclamation.feed("❣️x".as_bytes());
    assert_eq!(
        exclamation.render().lines[0].as_ref(),
        "\x1b[0m\x1b[2;2z❣️\x1b[3Gx"
    );

    for emoji in ["🙂‍↔️", "🙂‍↔", "🙂‍↕️", "🙂‍↕", "👯🏻‍♀️", "👯🏻‍♀"]
    {
        let mut emu = SessionEmu::new(30, 2);
        emu.feed(format!("{emoji}x").as_bytes());
        let frame = emu.render();
        assert_eq!((frame.cx, frame.cy), (3, 0), "{emoji}");
        assert!(frame.lines[0].contains(emoji), "{emoji}");
        assert!(frame.lines[0].ends_with("\x1b[3Gx"), "{emoji}");
    }
    let mut non_emoji = SessionEmu::new(20, 2);
    non_emoji.feed("😀‍ax".as_bytes());
    let frame = non_emoji.render();
    assert_eq!((frame.cx, frame.cy), (4, 0));
}

#[test]
fn modifiers_are_zero_width_outside_emoji_sequences() {
    for modifier in '\u{1f3fb}'..='\u{1f3ff}' {
        for (prefix, columns) in [("", 0), (" ", 1), ("a", 1), ("好", 2)] {
            let mut emu = SessionEmu::new(10, 2);
            emu.feed(format!("{prefix}{modifier}x").as_bytes());
            let frame = emu.render();
            assert_eq!((frame.cx, frame.cy), (columns + 1, 0));
            if prefix.is_empty() {
                assert_eq!(frame.lines[0].as_ref(), "\x1b[0mx");
            } else {
                assert!(frame.lines[0].contains(&format!("{prefix}{modifier}")));
            }
        }
        let mut emu = SessionEmu::new(2, 2);
        emu.feed(format!("ab{modifier}x").as_bytes());
        let frame = emu.render();
        assert_eq!((frame.cx, frame.cy), (1, 1));
        assert!(frame.lines[0].contains(&format!("b{modifier}")));
        assert_eq!(frame.lines[1].as_ref(), "\x1b[0mx");
    }
}

#[test]
fn supplementary_narrow_glyph_does_not_reserve_a_spacer() {
    let mut e = SessionEmu::new(20, 2);
    e.feed("\u{1d400}x".as_bytes());
    assert_eq!(e.render().lines[0].as_ref(), "\x1b[0m\u{1d400}x");
}

#[test]
fn no_mouse_report_when_app_isnt_listening() {
    let e = SessionEmu::new(20, 5);
    let m = MouseInput {
        action: MouseAction::Press,
        button: 0,
        col: 3,
        row: 2,
    };
    assert!(e.mouse_report(&m).is_none());
}

#[test]
fn sgr_mouse_report_encodes_click() {
    let mut e = SessionEmu::new(20, 5);
    e.feed(b"\x1b[?1000h\x1b[?1006h"); // click reporting + SGR
    let press = e
        .mouse_report(&MouseInput {
            action: MouseAction::Press,
            button: 0,
            col: 3,
            row: 2,
        })
        .unwrap();
    assert_eq!(press, b"\x1b[<0;4;3M");
    let release = e
        .mouse_report(&MouseInput {
            action: MouseAction::Release,
            button: 0,
            col: 3,
            row: 2,
        })
        .unwrap();
    assert_eq!(release, b"\x1b[<0;4;3m");
    let wheel = e
        .mouse_report(&MouseInput {
            action: MouseAction::WheelUp,
            button: 0,
            col: 0,
            row: 0,
        })
        .unwrap();
    assert_eq!(wheel, b"\x1b[<64;1;1M");
}

#[test]
fn legacy_mouse_report_offsets_by_32() {
    let mut e = SessionEmu::new(20, 5);
    e.feed(b"\x1b[?1000h"); // click reporting, no SGR
    let press = e
        .mouse_report(&MouseInput {
            action: MouseAction::Press,
            button: 0,
            col: 0,
            row: 0,
        })
        .unwrap();
    // ESC [ M, then button+32, col+1+32, row+1+32.
    assert_eq!(press, b"\x1b[M\x20\x21\x21");
}

#[test]
fn reports_cursor_shape_and_modes() {
    let mut e = SessionEmu::new(20, 2);
    // Select a steady bar cursor with DECSCUSR 6.
    // Enable SGR mouse click reporting.
    e.feed(b"\x1b[6 q\x1b[?1006h\x1b[?1000h");
    let f = e.render();
    assert_eq!(f.cursor_shape, 2);
    assert!(f.app_mouse);
    assert!(!f.alt_screen);
    assert!(!f.cursor_blink);
    // Report clicks only. Keep drag events available for terminal selection.
    assert!(!f.app_drag);
    e.feed(b"\x1b[?1002h");
    assert!(e.render().app_drag);
}

#[test]
fn takes_the_title_the_app_states() {
    let mut e = SessionEmu::new(20, 2);
    assert_eq!(e.render().title, "");
    e.feed(b"\x1b]0;claude - slopworld\x07");
    assert_eq!(e.render().title, "claude - slopworld");
    // OSC 2 also sets the title. An empty title value clears it.
    e.feed(b"\x1b]2;another\x1b\\");
    assert_eq!(e.render().title, "another");
    e.feed(b"\x1b]0;\x07");
    assert_eq!(e.render().title, "");
}

#[test]
fn kitty_payloads_never_enter_osc_or_tmux_titles() {
    let mut e = SessionEmu::new(40, 2);
    e.feed(b"\x1b]0;opus\x1b_Gi=31;");
    e.feed(b"image\x1b");
    e.feed(b"\\ ready\x07");
    assert_eq!(e.render().title, "opus ready");

    // tmux ends the ESC k title at the APC's ESC: the text after the APC is output.
    e.feed(b"\r\n\x1bkbuild\x1b_Gjunk\x1b\\ ready\x1b\\visible");
    let frame = e.render();
    assert_eq!(frame.title, "build");
    assert!(
        frame
            .lines
            .iter()
            .any(|line| line.contains(" readyvisible"))
    );
    assert!(frame.lines.iter().all(|line| !line.contains("junk")));
}

#[test]
fn an_unterminated_control_string_ends_at_the_next_escape_like_tmux() {
    let mut e = SessionEmu::new(40, 3);
    e.feed(b"\x1b_Gi=1;abc");
    e.feed(b"\x1b[31mvisible\x1b[0m");
    e.feed(b"\r\n\x1b^pm\x1bXsos\x1b[1mnext");
    let frame = e.render();
    assert!(frame.lines.iter().any(|line| line.contains("visible")));
    assert!(frame.lines.iter().any(|line| line.contains("next")));
    assert!(
        frame
            .lines
            .iter()
            .all(|line| !line.contains("abc") && !line.contains("pm") && !line.contains("sos"))
    );

    e.feed(b"\x1bkbuild\x1b_Gjunk\x1bk ready\x1b\\after");
    let frame = e.render();
    assert!(frame.lines.iter().any(|line| line.contains("after")));
    assert!(frame.lines.iter().all(|line| !line.contains("junk")));
}

#[test]
fn takes_tmux_titles_without_printing_them() {
    let mut e = SessionEmu::new(40, 2);
    e.feed(b"\x1bkec");
    e.feed(b"ho\x1b\\one two three");

    let frame = e.render();
    assert_eq!(frame.title, "echo");
    assert!(frame.lines.iter().all(|line| !line.contains("echo")));
    assert!(
        frame
            .lines
            .iter()
            .any(|line| line.contains("one two three"))
    );
}

#[test]
fn an_unterminated_tmux_title_eventually_returns_to_terminal_output() {
    let mut e = SessionEmu::new(80, 4);
    let mut bytes = b"\x1bk".to_vec();
    bytes.extend(std::iter::repeat_n(b'x', TMUX_TITLE_MAX));
    bytes.extend_from_slice(b" visible-after-bad-title");
    e.feed(&bytes);

    let frame = e.render();
    assert_eq!(frame.title, "");
    assert!(
        frame
            .lines
            .iter()
            .any(|line| line.contains("visible-after-bad-title"))
    );
}

#[test]
fn cancel_ends_a_tmux_title_like_tmux() {
    let mut e = SessionEmu::new(40, 2);
    e.feed(b"\x1bkbroken\x18visible");

    // tmux 3.8a names the window "broken" and prints "visible".
    let frame = e.render();
    assert_eq!(frame.title, "broken");
    assert!(frame.lines.iter().any(|line| line.contains("visible")));
    assert!(frame.lines.iter().all(|line| !line.contains("broken")));
}

/// Screens and window names checked against tmux 3.8a with allow-rename on.
#[test]
fn a_tmux_title_ends_at_any_escape_like_tmux() {
    let cases: [(&[u8], &str, &[&str]); 3] = [
        (
            b"A\x1bktitle\x1b[31mRED\r\nnext line\r\n",
            "title",
            &["ARED", "next line"],
        ),
        (
            // The ESC that ends the name starts an OSC, which then sets the single title.
            b"B\x1bkzsh-title\x1b]0;osc\x07after",
            "osc",
            &["Bafter"],
        ),
        (
            b"\x1bkembedded\x1b\x1bescape\x1b\\visible",
            "embedded",
            &["scapevisible"],
        ),
    ];
    for (input, title, rows) in cases {
        for chunk_size in 1..=input.len() {
            let mut e = SessionEmu::new(40, 3);
            for chunk in input.chunks(chunk_size) {
                e.feed(chunk);
            }
            let frame = e.render();
            assert_eq!(frame.title, title, "{input:?} in chunks of {chunk_size}");
            let text: Vec<String> = e
                .capture_visible_grid()
                .iter()
                .map(|row| {
                    row.iter()
                        .filter_map(|slot| match slot {
                            Slot::Ch(c, ..) => Some(*c),
                            Slot::Blank => Some(' '),
                            Slot::Spacer => None,
                        })
                        .collect::<String>()
                })
                .map(|row| row.trim_end().to_owned())
                .filter(|row| !row.is_empty())
                .collect();
            assert_eq!(text, rows, "{input:?} in chunks of {chunk_size}");
        }
    }
}

#[test]
fn takes_a_bell_once_per_frame() {
    let mut e = SessionEmu::new(20, 2);
    assert!(!e.render().bell);
    e.feed(b"ready\x07");
    // Report the bell in the next frame only.
    // The session table keeps the notification until the user views the session.
    assert!(e.render().bell);
    assert!(!e.render().bell);
    // Report multiple bells between renders as one bell event.
    e.feed(b"\x07\x07");
    assert!(e.render().bell);
    // Preserve a pending bell when creating a scroll snapshot.
    e.feed(b"\x07");
    e.scroll_snapshot(0);
    assert!(e.render().bell);
}

#[test]
fn takes_an_osc52_copy() {
    let mut e = SessionEmu::new(20, 2);
    assert!(e.take_clip().is_none());
    // "hello world", base64, for the clipboard selection.
    e.feed(b"\x1b]52;c;aGVsbG8gd29ybGQ=\x07");
    assert_eq!(e.take_clip().as_deref(), Some("hello world"));
    // Taking a clipboard update removes it from the queue.
    assert!(e.take_clip().is_none());
    // Keep only the latest clipboard update.
    e.feed(b"\x1b]52;c;Zmlyc3Q=\x07\x1b]52;c;c2Vjb25k\x07");
    assert_eq!(e.take_clip().as_deref(), Some("second"));
    // Only the CLIPBOARD selection is forwarded to desktop clients.
    e.feed(b"\x1b]52;p;cHJpbWFyeQ==\x07");
    assert!(e.take_clip().is_none());
}

#[test]
fn terminal_queries_are_only_mirrored() {
    let mut e = SessionEmu::new(20, 2);
    // tmux, not this mirror, owns the pane and answers both queries.
    e.feed(b"\x1b[c\x1b[6n");
    let f = e.render();
    assert_eq!(
        f.lines.iter().map(AsRef::as_ref).collect::<Vec<&str>>(),
        ["\x1b[0m", "\x1b[0m"]
    );
    assert_eq!((f.cx, f.cy), (0, 0));
}

#[test]
fn clear_viewport_erases_in_place_without_creating_history() {
    let mut e = SessionEmu::new(20, 3);
    e.feed(b"startup\r\nsecond\r\nthird\x1b[2;4H\x1b7");
    let before = e.render();
    // Split the CSI across control-mode packets, as happens during startup.
    e.feed(b"\x1b[2");
    e.feed(b"J");
    let cleared = e.render();
    assert_eq!(cleared.history, 0);
    assert_eq!((cleared.cx, cleared.cy), (3, 1));
    assert_ne!(before.content_hash, cleared.content_hash);
    assert!(cleared.lines.iter().all(|line| line.as_ref() == "\x1b[0m"));
    e.feed(b"\x1b[Hnew\x1b8!");
    let redraw = e.render();
    assert!(redraw.lines[0].contains("new"));
    assert!(redraw.lines[1].contains("!"));
    assert_eq!((redraw.cx, redraw.cy), (4, 1));
}

#[test]
fn clear_viewport_preserves_existing_history_and_background() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"history\r\none\r\ntwo");
    assert_eq!(e.render().history, 1);
    e.feed(b"\x1b[41m\x1b[2J");
    assert_eq!(e.render().history, 1);
    assert_eq!(e.term.grid()[Line(0)][Column(0)].c, ' ');
    assert_eq!(
        e.term.grid()[Line(0)][Column(0)].bg,
        e.term.grid().cursor.template.bg
    );
    e.feed(b"\x1b[3J");
    assert_eq!(e.render().history, 0);
}

#[test]
fn synchronized_clear_waits_for_end_and_keeps_primary_history() {
    let mut e = SessionEmu::new(20, 2);
    e.feed(b"history\r\none\r\ntwo");
    let before = e.render();
    e.feed(b"\x1b[?2026h\x1b[2J\x1b[Hredraw");
    assert_eq!(e.render().content_hash, before.content_hash);
    e.feed(b"\x1b[?2026l");
    let after = e.render();
    assert_eq!(after.history, 1);
    assert!(after.lines[0].contains("redraw"));
    assert_eq!(after.lines[1].as_ref(), "\x1b[0m");

    e.feed(b"\x1b[?1049hfullscreen\x1b[2J");
    assert!(
        e.render()
            .lines
            .iter()
            .all(|line| line.as_ref() == "\x1b[0m")
    );
    e.feed(b"\x1b[?1049l");
    let primary = e.render();
    assert_eq!(primary.history, 1);
    assert!(primary.lines[0].contains("redraw"));
}

#[test]
fn erase_above_on_second_row_updates_cached_first_row() {
    let mut e = SessionEmu::new(20, 3);
    e.feed(b"first\r\nsecond\r\nthird");
    e.render();
    e.feed(b"\x1b[2;3H\x1b[1J");
    let frame = e.render();
    assert_eq!(frame.lines[0].as_ref(), "\x1b[0m");
    assert!(frame.lines[1].contains("ond"));
    assert!(frame.lines[2].contains("third"));
}

#[test]
fn seeding_a_full_viewport_does_not_create_spurious_history() {
    let mut e = SessionEmu::new(20, 4);
    e.feed(b"\x1b[H\x1b[0mline-0\r\nline-1\r\nline-2\r\nline-3\x1b[4;1H");

    assert_eq!(e.render().history, 0);
}

#[test]
fn resizing_a_full_viewport_preserves_displaced_text() {
    let rows = 34;
    let mut e = SessionEmu::new(20, rows);
    let mut seed = String::from("\x1b[H\x1b[0m");
    for row in 0..rows {
        if row > 0 {
            seed.push_str("\r\n");
        }
        seed.push_str(&format!("line-{row}"));
    }
    seed.push_str(&format!("\x1b[{rows};1H"));
    e.feed(seed.as_bytes());

    e.resize(20, rows - 1);
    assert_eq!(e.render().history, 1);
    assert_eq!(e.term.grid()[Line(-1)][Column(0)].c, 'l');
}

#[test]
fn repeated_resizes_do_not_turn_blank_padding_into_history() {
    let mut e = SessionEmu::new(20, 4);
    e.feed(b"\x1b[4;1Hprompt");
    e.resize(20, 3);
    assert_eq!(e.render().history, 0);
    e.resize(20, 2);
    let frame = e.render();
    assert_eq!(frame.history, 0);
    assert!(frame.lines[1].contains("prompt"));
}

#[test]
fn resizing_preserves_existing_blank_history() {
    let mut e = SessionEmu::new(20, 4);
    e.feed(b"\x1b[2;1Hadjacent\x1b[4;1H\r\nprompt");
    assert_eq!(e.history_lines(), 1);
    e.resize(20, 3);
    assert_eq!(e.history_lines(), 2);
    assert!((0..20).all(|col| e.term.grid()[Line(-2)][Column(col)] == Cell::default()));
    assert_eq!(e.term.grid()[Line(-1)][Column(0)].c, 'a');
}

#[test]
fn resizing_an_initial_capture_preserves_real_history() {
    let rows = 34;
    let mut e = SessionEmu::new(20, rows);
    let mut seed = String::from("\x1b[H\x1b[0m");
    for row in 0..=rows {
        if row > 0 {
            seed.push_str("\r\n");
        }
        seed.push_str(&format!("line-{row}"));
    }
    e.feed(seed.as_bytes());
    assert_eq!(e.render().history, 1);

    e.resize(20, rows - 1);
    let ScrollSnapshot {
        grid,
        off: offset,
        history,
        ..
    } = e.scroll_snapshot(2);
    assert_eq!((offset, history), (2, 2));
    let lines = crate::emu::serialize_grid_rows(&grid);
    assert!(lines[0].contains("line-0"));
    assert!(lines[1].contains("line-1"));
}

#[test]
fn structural_terminal_operations_refresh_cached_rows_and_history() {
    let cases: &[(&str, &[u8], [&str; 3], u32)] = &[
        ("scroll up", b"\x1b[S", ["two", "three", ""], 2),
        ("scroll down", b"\x1b[T", ["", "one", "two"], 1),
        ("insert line", b"\x1b[L", ["", "one", "two"], 1),
        ("delete line", b"\x1b[2;1H\x1b[M", ["one", "three", ""], 1),
        ("reverse index", b"\x1bM", ["", "one", "two"], 1),
        ("next line", b"\x1b[3;1H\x1bE", ["two", "three", ""], 2),
        ("reset", b"\x1bc", ["", "", ""], 0),
    ];
    for (name, sequence, expected, history) in cases {
        let mut emu = SessionEmu::new(20, 3);
        emu.feed(b"old\r\none\r\ntwo\r\nthree\x1b[H");
        assert_eq!(emu.render().history, 1);
        assert_eq!(emu.history_extent_cache, Some(1));
        emu.feed(sequence);
        let frame = emu.render();
        let rows: Vec<_> = frame.lines.iter().map(|row| strip_sgr(row)).collect();
        assert_eq!(rows, expected, "{name}");
        assert_eq!(frame.history, *history, "{name}");
        let snapshot_history = emu.scroll_snapshot(100).history;
        assert_eq!(snapshot_history, *history, "{name}");
        assert_same_frame(&emu.render(), &frame);
    }
}

#[test]
fn scrolled_counts_identical_rows_exactly_past_the_scrollback_limit() {
    let mut e = SessionEmu::new(20, 4);
    // Fill past the limit with rows a screen-overlap guess cannot tell apart.
    for _ in 0..SCROLLBACK + 50 {
        e.feed(b"same\r\n");
    }
    let at_limit = e.render();
    assert_eq!(
        e.history_lines(),
        SCROLLBACK,
        "history stays at the offered limit"
    );
    for chunk in [1usize, 3, 7, SCROLL_HEADROOM - 1] {
        e.feed(&b"same\r\n".repeat(chunk));
        assert_eq!(e.history_lines(), SCROLLBACK);
    }
    let later = e.render();
    assert_eq!(later.history, at_limit.history);
    assert_eq!(
        later.scrolled - at_limit.scrolled,
        (1 + 3 + 7 + SCROLL_HEADROOM - 1) as u64
    );
}

#[test]
fn scrolled_jumps_when_history_is_discarded_or_a_burst_overflows() {
    let mut e = SessionEmu::new(20, 4);
    e.feed(b"a\r\nb\r\nc\r\nd\r\ne\r\n");
    let before = e.render().scrolled;
    assert_eq!(before, 2);
    e.feed(b"\x1b[3J");
    assert_eq!(e.render().scrolled - before, Scrolled::UNMEASURED);

    // Feeds are measured in chunks of few row advances, but one advance can scroll a
    // whole screen: ten of them on 200 rows outrun the headroom.
    let mut e = SessionEmu::new(20, 200);
    e.feed(b"a\r\n");
    let before = e.render().scrolled;
    e.feed(&b"\x1b[200S".repeat(10));
    assert_eq!(e.render().scrolled - before, Scrolled::UNMEASURED);
}

#[test]
fn scrolled_jumps_when_a_resize_round_trip_reflows_history() {
    let mut e = SessionEmu::new(20, 3);
    e.feed(b"0123456789abcdefghij\r\nb\r\nc\r\nd\r\ne");
    let before = e.render().scrolled;
    e.resize(10, 3);
    e.resize(20, 3);
    let after = e.render();
    assert_eq!(after.lines.len(), 3);
    assert!(crate::emu::history_retired(before, after.scrolled));

    // An unchanged size rewrites nothing.
    e.resize(20, 3);
    assert_eq!(e.render().scrolled, after.scrolled);
}

#[test]
fn scrolled_ignores_alternate_screen_and_subregion_scrolls() {
    let mut e = SessionEmu::new(20, 4);
    e.feed(b"a\r\nb\r\nc\r\nd\r\ne\r\n");
    let before = e.render().scrolled;
    // A scroll region below the top rotates rows without creating history.
    e.feed(b"\x1b[2;4r\x1b[4;1H\n\n\n\x1b[r");
    assert_eq!(e.render().scrolled, before);
    e.feed(b"\x1b[?1049h\r\n\r\n\r\n\r\n\r\n");
    assert_eq!(e.render().scrolled, before);
    e.feed(b"\x1b[?1049l");
    assert_eq!(e.render().scrolled, before);
}

#[test]
fn scroll_snapshot_carries_the_count_of_its_own_rows() {
    let mut e = SessionEmu::new(20, 3);
    for line in 0..10 {
        e.feed(format!("line-{line}\r\n").as_bytes());
    }
    let live = e.render();
    // Output parsed after the live frame is already in the snapshot.
    e.feed(b"line-10\r\nline-11\r\n");
    let snapshot = e.scroll_snapshot(2);
    assert_eq!(snapshot.scrolled - live.scrolled, 2);
    let rows = crate::emu::serialize_grid_rows(&snapshot.grid);
    assert!(rows[0].contains("line-8"), "{rows:?}");
}

#[test]
fn deleting_half_a_wide_character_blanks_both_halves() {
    // DCH on the leading half moves the spacer under a column-0 cursor (SW-465).
    let mut e = SessionEmu::new(20, 2);
    e.feed("界X\x1b[1G\x1b[P".as_bytes());
    let f = e.render();
    assert_eq!((f.cx, f.cy), (0, 0));
    assert_eq!(f.lines[0].as_ref(), "\x1b[0m X");
    drop(e.capture_visible_grid());

    // ICH inside the pair pushes the spacer away from its leading half.
    let mut e = SessionEmu::new(20, 2);
    e.feed("A界X\x1b[1;3H\x1b[@".as_bytes());
    let f = e.render();
    assert_eq!((f.cx, f.cy), (2, 0));
    assert_eq!(f.lines[0].as_ref(), "\x1b[0mA   X");

    // ECH on the leading half leaves the spacer behind it.
    let mut e = SessionEmu::new(20, 2);
    e.feed("界X".as_bytes());
    drop(e.render());
    e.feed(b"\x1b[1G\x1b[X\x1b[1;2H");
    let f = e.render();
    assert_eq!((f.cx, f.cy), (1, 0));
    assert_eq!(f.lines[0].as_ref(), "\x1b[0m  X");
}
