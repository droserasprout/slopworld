# Git

**Code** (**F2**) shows changes in the checkouts selected in the
[Project filter](project-worktrees.md#browse-several-checkouts). Actions run on the
daemon host.

## Change review

Wait for the agent to report completion (**Idle** only means a quiet terminal),
then right-click a file in its checkout for **Diff** or **Edit**.
**Staged** compares the index with HEAD and **Unstaged** working files with the
index. **Diff all** compares working files, untracked ones included, with HEAD; a
folder's **Diff** includes its new files. Code in a diff is colored by each file's
language. Open diffs do not refresh: **Refresh**
the checkout and reopen them. If totals are truncated, use
**Terminal (host)** on the checkout heading.

## Staging and commits

**Stage**, **Unstage** and **Discard** (restore the indexed version or delete an
untracked file) are on file and folder menus; the checkout heading has **Stage
all**, **Unstage all** and **Commit staged changes**. Restage files edited after
staging. A commit runs the repository's hooks for at most 15 minutes, even if the
page closes; a failure shows the hooks' output.

## Land a worktree {#land}

Workers do not commit, merge or remove their worktree. Commit there, then choose
**Land…** on the worktree row, **Land…** beside its commits in Code, or a card's
worktree link. A dry run lists commits, blockers with fixes, checks and steps.

Land fast-forwards the main checkout's branch to the worktree's, comments on linked
cards and moves them to done, deletes the worktree's ignored files, then removes the
worktree and branch. It never merges, rebases, stashes or pushes.

Landing needs the root token, or **Land worktrees** and **Manage worktrees** in the
agent's **Edit > Permissions**. Workers an agent spawns never get it.

Land refuses while:

- either checkout has uncommitted or untracked files;
- the branch is not a fast-forward (rebase it);
- a linked card has open checklist items or the branch moved since review;
- a task linked to the cards or held by a worktree session is unfinished;
- other sessions are attached (**Stop these agents** stops idle ones, which stay
  attached);
- a needed check has no passed run on this exact tree (**Run checks**; **Log**
  shows output);
- signatures are required and a commit has none.

If a demo VM runs this worktree, switch it to another one first.

**Override.** Root may override checklist, review and check blockers. Skipping the checks
takes a reason, recorded on the cards.

**If landing stops partway.**

- The fast-forward failed: check the main checkout with `git status` and `git log`, as a
  timeout can leave it partly updated. Fix the error, then land again.
- It succeeded but could not be recorded: move the cards to done and remove the worktree
  by hand.
- It was recorded: **Land again** finishes the rest. If the worktree is already gone, move
  the remaining cards by hand.

**From a shell.** Use `slopctl worktree land`. To land by hand, merge in a terminal, then
[remove the worktree](project-worktrees.md#remove-a-worktree).

## Project checks {#checks}

The project's **Checks** tab lists commands such as
`just client-lint && just client-test`. Each runs as `sh -c COMMAND` in the worktree,
one at a time, in its own sandbox: no daemon credential, network only if enabled,
read-only Git metadata. Changing tracked files fails it. **Paths** limits it to
changes under those prefixes. Gates:

- **Land needs a passed run** (on by default).
- **Land needs a signature** (off): a signature header on every landed commit,
  not verified.
- **Run the checks when a worker finishes a task** (off): see
  [Finish gate](../reference/slopctl.md#finish-gate).

Checks come from daemon configuration, but a worker can edit what they run (the
justfile): a quality gate, not a security boundary.
