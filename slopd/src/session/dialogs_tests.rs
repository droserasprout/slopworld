use super::*;

fn lines(screen: &str) -> Vec<String> {
    screen.lines().map(str::to_owned).collect()
}

const COMPOSER: &str = "────────────────────────────────────────\n\
                        ❯ \n\
                        ────────────────────────────────────────\n  \
                        ? for shortcuts";

#[test]
fn permission_prompt_holds_input() {
    // The footer differs between Claude builds; the open option list alone is enough.
    for footer in ["Esc to cancel · Tab to amend", ""] {
        let screen = format!(
            "● Update(src/main.rs)\n\
             ────────────────────────────────────────\n \
             Edit file\n \
             src/main.rs\n \
             Do you want to make this edit to main.rs?\n \
             ❯ 1. Yes\n   \
             2. Yes, allow all edits during this session (shift+tab)\n   \
             3. No, and tell Claude what to do differently (esc)\n\n \
             {footer}"
        );
        assert_eq!(
            claude_dialog(&lines(&screen)),
            Some(DialogKind::Permission),
            "{footer:?}"
        );
    }
}

#[test]
fn moved_highlight_and_bash_prompt_hold_input() {
    let screen = " Bash command\n   cargo test\n \
                  Do you want to proceed?\n   \
                  1. Yes\n \
                  ❯ 2. Yes, and don't ask again for cargo test commands\n   \
                  3. No";
    assert_eq!(claude_dialog(&lines(screen)), Some(DialogKind::Permission));
}

#[test]
fn ask_user_question_holds_input() {
    let screen = " ☐ Approach\n\n \
                  Which library should we use?\n\n \
                  ❯ 1. serde_json\n     Fast and common\n   \
                  2. simd-json\n   \
                  3. Type something.\n \
                  ────────────\n   \
                  4. Chat about this\n\n \
                  Enter to select · ↑/↓ to navigate · Esc to cancel";
    assert_eq!(claude_dialog(&lines(screen)), Some(DialogKind::Question));
}

#[test]
fn plan_approval_holds_input() {
    let screen = " Ready to code?\n\n \
                  Here is Claude's plan:\n   \
                  1. Add the guard\n\n \
                  Would you like to proceed?\n\n \
                  ❯ 1. Yes, and auto-accept edits\n   \
                  2. Yes, manually approve edits\n   \
                  3. No, keep planning\n\n \
                  ctrl-g to edit in Vim";
    assert_eq!(
        claude_dialog(&lines(screen)),
        Some(DialogKind::PlanApproval)
    );
}

#[test]
fn trust_dialog_holds_input() {
    let screen = " Quick safety check: Is this a project you created or one you trust?\n\n \
                  ❯ 1. Yes, I trust this folder\n   \
                  2. No, exit\n\n \
                  Enter to confirm · Esc to cancel";
    assert_eq!(claude_dialog(&lines(screen)), Some(DialogKind::Trust));
}

#[test]
fn composer_and_quoted_dialogs_accept_input() {
    assert_eq!(claude_dialog(&lines(COMPOSER)), None);
    // An agent reading this card prints the dialog above its composer.
    let quoted = format!(
        "● The prompt looked like:\n  \
         Do you want to make this edit to main.rs?\n  \
         ❯ 1. Yes\n    \
         2. No\n  \
         Esc to cancel\n\n{COMPOSER}"
    );
    assert_eq!(claude_dialog(&lines(&quoted)), None);
    // Older composers use `>`; a draft that is not a numbered option is still the composer.
    let older = "  ❯ 1. Yes\n    2. No\n> draft text\n  ? for shortcuts";
    assert_eq!(claude_dialog(&lines(older)), None);
    // Numbered lists in the transcript have no `❯` marker.
    let numbered = format!("  1. First\n  2. Second\n{COMPOSER}");
    assert_eq!(claude_dialog(&lines(&numbered)), None);
}

#[test]
fn option_rows_need_a_number_and_text() {
    assert!(highlighted_option("❯ 1. Yes", '❯'));
    assert!(highlighted_option("  ❯ 12) Other", '❯'));
    assert!(highlighted_option("› 1. Yes, proceed (y)", '›'));
    assert!(!highlighted_option("❯ ", '❯'));
    assert!(!highlighted_option("❯ 1.5 GiB free", '❯'));
    assert!(!highlighted_option("❯ fix the 2. bug", '❯'));
    assert!(!highlighted_option("1. Yes", '❯'));
}

#[test]
fn codex_overlay_is_not_its_composer() {
    assert!(codex_composer_row("› Ask Codex to do anything"));
    assert!(codex_composer_row("› "));
    assert!(!codex_composer_row("› 1. Yes, proceed (y)"));
    assert!(!codex_composer_row("  Choose an option"));
}

#[test]
fn working_line_above_the_composer_marks_a_turn_in_progress() {
    // Claude draws its tip and todo list between the working line and the composer.
    let claude = format!(
        "● Running the tests\n\
         ✻ Compiling… (2m 14s · ↓ 3.1k tokens · esc to interrupt)\n  \
         ⎿  ☐ Fix the delivery hold\n     \
         ☐ Add the ordering test\n\n{COMPOSER}"
    );
    assert!(working_rows(&lines(&claude)));
    let codex = "• Working (12s • Esc to interrupt)\n\n› Ask Codex to do anything\n\n  \
                 ⏎ send   ⌃J newline";
    assert!(working_rows(&lines(codex)));
}

#[test]
fn finished_turns_and_quoted_working_lines_are_not_working() {
    // The working line is gone once the turn ends.
    let idle = format!("● Done: all tests pass.\n\n{COMPOSER}");
    assert!(!working_rows(&lines(&idle)));
    // Prose that mentions the key is not a glyph-led working line.
    let prose = format!("● Press esc to interrupt a running turn.\n{COMPOSER}");
    assert!(!working_rows(&lines(&prose)));
    // Without a composer below, nothing marks the screen as an agent's working line.
    let shell = "✻ Compiling… (esc to interrupt)\n$ ";
    assert!(!working_rows(&lines(shell)));
    // A working line far above the composer is transcript.
    let mut far = String::from("✻ Thinking… (esc to interrupt)\n");
    for row in 0..WORKING_ROWS {
        far.push_str(&format!("● line {row}\n"));
    }
    far.push_str(COMPOSER);
    assert!(!working_rows(&lines(&far)));
}
