//! Built-in texts and limits of the agent briefing's rules. `application/briefing.rs`
//! chooses between them for one agent and `slopctl prime` prints them; they are shared so
//! slopctl's tests can check every command they name.
#![allow(
    dead_code,
    reason = "slopctl itself reads one ID; the daemon and slopctl's tests read the rest"
)]

/// Claude Code replaces hook output over 10,000 characters with a file path and a short
/// preview (code.claude.com/docs/en/hooks), so the briefing stays below that. Counted in
/// UTF-16 units, the larger count wherever the two differ.
pub(crate) const BRIEFING_LIMIT: usize = 9900;

/// Longest custom text of most rules, in characters.
pub(crate) const RULE_LIMIT: usize = 1200;
/// The same for [`FINISHING`]: all rules at their limits must fit in one briefing.
pub(crate) const FINISHING_LIMIT: usize = 500;
/// Longest project text, in characters.
pub(crate) const PROJECT_TEXT_LIMIT: usize = 2000;

/// One editable rule. `{{ in_progress }}`, `{{ review }}` and `{{ blocked }}` name the board's
/// columns.
pub(crate) struct Rule {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    /// Longest custom text, in characters.
    pub(crate) limit: usize,
    /// The text while the user has stored none.
    pub(crate) text: &'static str,
    /// Printed instead for an agent that lacks the permission; None leaves the rule out.
    pub(crate) without: Option<&'static str>,
}

pub(crate) const WORKTREES: Rule = Rule {
    id: "worktrees",
    title: "Worktrees",
    limit: RULE_LIMIT,
    text: "Prefer a worktree for changes, since other agents share the main checkout: `slopctl \
        worktree create --name NAME --base BRANCH`, not `git worktree` or your app's tools. Small \
        or requested edits in the main checkout are fine.",
    without: Some(
        "Work in the checkout you were started in or the one your task names. You cannot \
        create or remove worktrees.",
    ),
};

pub(crate) const DELEGATION: Rule = Rule {
    id: "delegation",
    title: "Delegation",
    limit: RULE_LIMIT,
    text: "Delegate with `slopctl worker spawn --template NAME [--worktree ID] TASK` (names: \
        `slopctl template list`), not your app's subagents. Then run `slopctl task wait ID` once, \
        without a timeout; do not poll. Exit status 3: it stalled; follow up, or cancel and \
        respawn.",
    without: Some("You cannot spawn workers. Do the work yourself."),
};

pub(crate) const BOARD: Rule = Rule {
    id: "board",
    title: "Board",
    limit: RULE_LIMIT,
    text: "Under `slopctl board`: find cards with `show --search TEXT`, read with `card KEY`. Take \
        one with `assign KEY` and `move-card KEY --role in_progress`. Plan in its checklist \
        (`check-add`, `check`), link worktrees and tasks (`link`), comment only decisions and \
        findings. Search before you file a card (`add-card`). Move cards that wait for a decision \
        to {{ blocked }}.",
    // For read access; an agent that sees no board gets nothing.
    without: Some(
        "You can read cards with `slopctl board card KEY` but not change them. Put findings \
        in your task's result.",
    ),
};

pub(crate) const FINISHING: Rule = Rule {
    id: "finishing",
    title: "Finishing",
    limit: FINISHING_LIMIT,
    text: "Commit, run `slopctl check run --worktree ID --wait` and fix what fails. On the card, \
        comment what to try and what you did not verify, and move it to {{ review }}.",
    // For an agent that may not edit cards; one that may not run checks gets nothing.
    without: Some(
        "Commit, run `slopctl check run --worktree ID --wait` and fix what fails. Say in your \
        result what to try and what you did not verify.",
    ),
};

/// The part of the built-in [`FINISHING`] texts left out for an agent that has no checks to run.
pub(crate) const CHECKS: &str = ", run `slopctl check run --worktree ID --wait` and fix what fails";

/// Follows the built-in [`FINISHING`] text for an agent that may land.
pub(crate) const LANDING: &str = " Land only when the user asks: `slopctl worktree land ID`.";

pub(crate) const ASKING: Rule = Rule {
    id: "asking",
    title: "Asking the user",
    limit: RULE_LIMIT,
    text: "Do not guess decisions: ask in the chat, or in the Inbox with `slopctl decision ask TEXT \
        --choice A --choice B` and `slopctl decision wait ID`.",
    without: None,
};
