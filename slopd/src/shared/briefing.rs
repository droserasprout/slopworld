//! Built-in texts and limits of the agent briefing's rules. `application/briefing.rs`
//! chooses between them for one agent and `slopctl prime` prints them; they are shared so
//! slopctl's tests can check every command they name.
#![allow(
    dead_code,
    reason = "slopctl itself reads one ID; the daemon and slopctl's tests read the rest"
)]

/// Longest custom text of one rule, in characters.
pub(crate) const RULE_LIMIT: usize = 1200;
/// Longest project text, in characters.
pub(crate) const PROJECT_TEXT_LIMIT: usize = 2000;

/// One editable rule. `{{ in_progress }}` and `{{ blocked }}` name the board's columns.
pub(crate) struct Rule {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    /// The text while the user has stored none.
    pub(crate) text: &'static str,
    /// Printed instead for an agent that lacks the permission; None leaves the rule out.
    pub(crate) without: Option<&'static str>,
}

pub(crate) const WORKTREES: Rule = Rule {
    id: "worktrees",
    title: "Worktrees",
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
    text: "Hand work to another agent with `slopctl worker spawn`, not your app's built-in \
        subagents. Keep the task ID and run `slopctl task wait ID` until the task ends, \
        without a short timeout. Do not poll `task show`, `task list` or `status`.",
    without: Some("You cannot spawn workers. Do the work yourself."),
};

pub(crate) const BOARD: Rule = Rule {
    id: "board",
    title: "Board",
    text: "Read a card with `slopctl board card KEY`. Take one with `slopctl board assign \
        KEY` (one assignee per card) and move it to {{ in_progress }}. Plan as checklist \
        items (`slopctl board check-add`) and tick them as they land (`slopctl board \
        check`). Link the worktree, related cards and tasks as soon as they exist. Comment \
        only what a later reader needs: decisions, findings that change the plan, what was \
        left out. File a finding outside the card's scope as a new card: `slopctl board \
        add-card COLUMN TITLE --description-file FILE --label NAME --priority LEVEL --link \
        card:KEY`. Its key is on the first line printed; never guess it. While a card waits \
        for a decision, keep it in {{ blocked }}.",
    // For read access; an agent that sees no board gets nothing.
    without: Some(
        "You can read cards with `slopctl board card KEY` but not change them. Put findings \
        in your task's result.",
    ),
};

pub(crate) const ASKING: Rule = Rule {
    id: "asking",
    title: "Asking the user",
    text: "When you are blocked or need a decision, do not guess. Ask with `slopctl decision \
        ask TEXT --choice A --choice B` and wait with `slopctl decision wait ID`.",
    without: None,
};
