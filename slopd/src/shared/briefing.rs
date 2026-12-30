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
    text: "Change files only in a worktree, never in the project's main checkout. If your \
        task names a worktree, use it; otherwise create one with `slopctl worktree create \
        --name NAME --base BRANCH`. Do not use `git worktree` or your app's own worktree \
        tools. One worktree may serve several related cards. Remove it with `slopctl \
        worktree remove ID` (IDs: `slopctl worktree list`); if it refuses because of \
        ignored build output, run `git clean -fdX` in that worktree first.",
    without: Some(
        "Work in the checkout you were started in or the one your task names. You cannot \
        create or remove worktrees.",
    ),
};

pub(crate) const DELEGATION: Rule = Rule {
    id: "delegation",
    title: "Delegation",
    limit: RULE_LIMIT,
    text: "Hand work to another agent with `slopctl worker spawn --template NAME --worktree ID \
        TASK` (template names: `slopctl template list`; the worktree is optional), not your \
        app's built-in subagents. Then run `slopctl task wait ID` once, \
        without a short timeout; it returns when the task ends. Exit status 3 means that the \
        worker stalled: look at it, then send a follow-up and wait again, or cancel the task \
        and spawn from another template. If a dialog holds the worker, ask the user to answer \
        it. Do not poll `task show`, `task list` or `status`.",
    without: Some("You cannot spawn workers. Do the work yourself."),
};

/// Follows the built-in [`DELEGATION`] text for an agent that may edit cards.
pub(crate) const TASK_CARD: &str =
    " If the work has a card, put `--card KEY` before TASK to link the new task to it.";

pub(crate) const BOARD: Rule = Rule {
    id: "board",
    title: "Board",
    limit: RULE_LIMIT,
    text: "Find cards with `slopctl board show --search TEXT` and read one with `slopctl board \
        card KEY`. Take one with `slopctl board assign KEY` (one assignee per card) and move \
        it to {{ in_progress }}: `slopctl board move-card KEY --role in_progress` (or name the column). Plan as checklist items \
        (`slopctl board check-add KEY TEXT`) and tick them as they land (`slopctl board check \
        KEY ITEM`). Link the worktree, related cards and tasks as soon as they exist: `slopctl \
        board link KEY worktree ID`. Comment only what a later reader needs: decisions, \
        findings that change the plan, what was left out. File a finding outside the card's \
        scope as a new card, after searching for an existing one: `slopctl board add-card \
        COLUMN TITLE --description-file FILE --label NAME --priority LEVEL --link card:KEY`. \
        Its key is on the first line printed; never guess it. While a card waits for a \
        decision, keep it in {{ blocked }}.",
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
    text: "Commit your work in the worktree, run the project's checks with `slopctl check run \
        --worktree ID --wait` and fix what fails. If the work has a card, comment what to try \
        and what you did not verify, then move it to {{ review }}.",
    // For an agent that may not edit cards; one that may not run checks gets nothing.
    without: Some(
        "Commit your work in the worktree, run the project's checks with `slopctl check run \
        --worktree ID --wait` and fix what fails. Say in your result what to try and what you \
        did not verify.",
    ),
};

/// The part of the built-in [`FINISHING`] texts left out for an agent that has no checks to run.
pub(crate) const CHECKS: &str = ", run the project's checks with `slopctl check run --worktree ID \
    --wait` and fix what fails";

/// Follows the built-in [`FINISHING`] text for an agent that may land.
pub(crate) const LANDING: &str = " Land only when the user asks: `slopctl worktree land ID`.";

pub(crate) const ASKING: Rule = Rule {
    id: "asking",
    title: "Asking the user",
    limit: RULE_LIMIT,
    text: "When you are blocked or need a decision, do not guess. Ask with `slopctl decision \
        ask TEXT --choice A --choice B` and wait with `slopctl decision wait ID`.",
    without: None,
};
