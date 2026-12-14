//! Recognises agent selection dialogs on the live screen: Claude's permission, question,
//! plan-approval, folder-trust and picker lists, and Codex's numbered overlays. Pasted text
//! is dropped there and the Enter after it confirms the highlighted option, so delivery
//! (`delivery.rs`) holds automated input while one is shown, and task views report why.
//! It also recognises a visible working line, which stretches idle decay (SW-227 stopgap,
//! `session_state.rs`). Recognition only: no state is kept. The screen rules SW-498 plans
//! replace this module; true activity reports (SW-517, SW-560) replace the working line.

use crate::emu::strip_sgr;

use super::view::ScreenView;

/// The agent interface a session runs, as far as input readiness needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentUi {
    Claude,
    Codex,
    Other,
}

impl AgentUi {
    pub(crate) fn from_executable(executable: Option<&str>) -> Self {
        match executable {
            Some("claude") => Self::Claude,
            Some("codex") => Self::Codex,
            _ => Self::Other,
        }
    }

    /// The dialog that holds automated input on this screen, if any.
    pub(crate) fn dialog(self, screen: &ScreenView) -> Option<DialogKind> {
        match self {
            Self::Claude => claude_dialog(&plain_lines(screen)),
            Self::Codex => codex_dialog(screen),
            Self::Other => None,
        }
    }

    /// Codex enables paste while its startup UI still consumes input, so only the visible
    /// cursor on its composer row counts as ready. Other agents need no composer check.
    pub(crate) fn composer_ready(self, screen: Option<&ScreenView>) -> bool {
        match self {
            Self::Codex => screen
                .and_then(cursor_line)
                .is_some_and(|line| codex_composer_row(&line)),
            Self::Claude | Self::Other => true,
        }
    }
}

/// What a dialog asks, for hold reasons. Told apart by its wording, which agent updates may
/// change: the kind only names the hold, it never decides whether input is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialogKind {
    Trust,
    Permission,
    PlanApproval,
    Question,
}

impl DialogKind {
    pub(crate) fn describe(self) -> &'static str {
        match self {
            Self::Trust => "a folder-trust prompt",
            Self::Permission => "a permission prompt",
            Self::PlanApproval => "a plan-approval prompt",
            Self::Question => "a question or selection list",
        }
    }
}

/// Dialogs replace the composer at the bottom of the screen; only these rows are read, so
/// transcript higher up never counts.
const REGION: usize = 16;
/// Footers of Claude's select component. The composer's own status row never says these.
const CLAUDE_FOOTERS: [&str; 3] = ["enter to confirm", "enter to select", "esc to cancel"];

/// Rows above the composer searched for the working line: Claude can draw its tip and todo
/// list between the two.
const WORKING_ROWS: usize = 10;

/// Claude (`✻ Thinking… (12s · esc to interrupt)`) and Codex (`• Working (12s • esc to
/// interrupt)`) draw a working line above their composer for the whole turn, even when its
/// timer stops repainting. Any agent screen is read: the line names no particular CLI, and
/// a quote of it in transcript is a glyph-led line just above the composer, which is rare.
pub(crate) fn working_line(screen: &ScreenView) -> bool {
    // Strip only the bottom rows: this runs for every frame of a Working agent.
    let mut bottom = screen
        .lines
        .iter()
        .rev()
        .map(|line| strip_sgr(line))
        .filter(|line| !line.trim().is_empty())
        .take(REGION)
        .collect::<Vec<_>>();
    bottom.reverse();
    working_rows(&bottom)
}

/// [`working_line`] over plain screen rows.
fn working_rows(lines: &[String]) -> bool {
    let region = bottom_region(lines);
    let Some(above) = region
        .iter()
        .rposition(|line| claude_composer_row(line) || codex_composer_row(line))
        .and_then(|composer| region.get(..composer))
    else {
        return false;
    };
    above.iter().rev().take(WORKING_ROWS).any(|line| {
        line.chars().next().is_some_and(|c| !c.is_alphanumeric()) && interrupt_hint(line)
    })
}

/// The CLIs put the key hint in the working line's parenthetical (`(12s · esc to
/// interrupt)`); prose that mentions the key has no brackets around it.
fn interrupt_hint(line: &str) -> bool {
    let line = line.to_lowercase();
    line.find("esc to interrupt").is_some_and(|at| {
        line.get(..at).is_some_and(|before| before.contains('('))
            && line.get(at..).is_some_and(|after| after.contains(')'))
    })
}

fn plain_lines(screen: &ScreenView) -> Vec<String> {
    screen.lines.iter().map(|line| strip_sgr(line)).collect()
}

fn cursor_line(screen: &ScreenView) -> Option<String> {
    screen
        .lines
        .get(usize::from(screen.cy))
        .map(|line| strip_sgr(line))
}

/// Claude draws a dialog where its composer sits otherwise: a numbered option list with the
/// `❯` marker on the highlighted option, usually above a confirm/cancel footer. Text that
/// quotes such a dialog is transcript, and transcript always has the composer below it.
pub(crate) fn claude_dialog(lines: &[String]) -> Option<DialogKind> {
    let region = bottom_region(lines);
    let footer = region.last().is_some_and(|last| {
        let last = last.to_lowercase();
        CLAUDE_FOOTERS.iter().any(|footer| last.contains(footer))
    });
    // Rows after the last highlighted option; a composer among them means transcript.
    let below_list = region
        .iter()
        .rev()
        .take_while(|line| !highlighted_option(line, '❯'))
        .collect::<Vec<_>>();
    let open_list =
        below_list.len() < region.len() && !below_list.iter().any(|line| claude_composer_row(line));
    (footer || open_list).then(|| classify(&region))
}

/// The last [`REGION`] non-empty rows, trimmed.
fn bottom_region(lines: &[String]) -> Vec<&str> {
    let mut region: Vec<&str> = lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .take(REGION)
        .collect();
    region.reverse();
    region
}

/// Codex overlays put the cursor on a numbered `›` option, which its composer check would
/// otherwise accept as the composer row.
fn codex_dialog(screen: &ScreenView) -> Option<DialogKind> {
    let line = cursor_line(screen)?;
    if !highlighted_option(line.trim(), '›') {
        return None;
    }
    Some(classify(&bottom_region(&plain_lines(screen))))
}

fn codex_composer_row(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with('›') && !highlighted_option(line, '›')
}

/// Claude's prompt row: the `❯` (older builds: `>`) marker that is not an option.
fn claude_composer_row(line: &str) -> bool {
    (line.starts_with('❯') || line.starts_with('>')) && !highlighted_option(line, '❯')
}

/// `❯ 1. Yes`, `❯ 2) No`: a marker, then a number with `.` or `)`, then text.
fn highlighted_option(line: &str, marker: char) -> bool {
    let Some(rest) = line.trim_start().strip_prefix(marker) else {
        return false;
    };
    let rest = rest.trim_start();
    let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if after.len() == rest.len() {
        return false;
    }
    let mut after = after.chars();
    matches!(after.next(), Some('.' | ')')) && after.next().is_some_and(char::is_whitespace)
}

fn classify(region: &[&str]) -> DialogKind {
    let text = region.join("\n").to_lowercase();
    if text.contains("trust this folder") || text.contains("trust the files") {
        DialogKind::Trust
    } else if text.contains("would you like to proceed") {
        DialogKind::PlanApproval
    } else if text.contains("do you want to") || text.contains("allow") {
        DialogKind::Permission
    } else {
        DialogKind::Question
    }
}

#[cfg(test)]
#[path = "dialogs_tests.rs"]
mod tests;
