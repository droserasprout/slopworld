# Git

The **Git** tab shows changes in every checkout of the projects enabled in the
shared [Project filter](project-worktrees.md#browse-several-checkouts). To review
an agent's work, expand the checkout it used.

## Change review

1. Wait for the agent to report completion. **Idle** only describes terminal activity.
2. Open **Git** and expand the checkout. Its heading's context menu offers **Refresh**.
3. Right-click a changed file and choose **Diff**. Use **Edit** for corrections.

Expand **Staged** to review the index against HEAD or **Unstaged** to review
working files against the index. A partially staged file appears in both sections.
**Diff all** compares working files with HEAD and includes new, untracked files that
are not ignored; a folder's **Diff** includes the new files in it. Open diffs do
not refresh: if an agent keeps editing, **Refresh** the checkout and choose
**Diff** again before staging.

Git actions run on the daemon host in the selected checkout. When line counts are
unavailable or results are truncated, the displayed totals are incomplete; open
**Terminal (host)** from the checkout heading to inspect further.

## Staging and commits

1. Right-click each file or folder you want to include and choose **Stage**.
   The checkout heading also offers **Stage all**.
2. Use **Unstage** or **Unstage all** to remove changes from the index while
   keeping working files.
3. Open a file under **Staged** to review its indexed changes.
4. Open the checkout heading's context menu, choose **Commit staged changes**,
   enter a message, and select **Commit**.

Hovering a file or folder also shows **Stage** or **Unstage**. On unstaged files,
**Discard** asks for confirmation, then restores the indexed version or deletes
an untracked file. Resolve conflicts explicitly.

Only staged changes enter the commit. If you edit a file after staging it, stage
it again to include the new edits. A commit runs the repository's hooks and may take
up to 15 minutes; if it takes longer it is stopped, and the hooks get a few seconds
to clean up first. Closing the page does not stop a running commit. When a commit
fails, read the reported error, which includes the hooks' output, and resolve it in
that checkout's host shell before retrying.

## Land a worktree {#land}

A finishing worker does not commit, merge, or remove its worktree. Review and
commit there first, then land it: choose **Land…** on the worktree row in the
project's **Worktrees** tab, on the checkout heading's menu in **Git**, or on a
card's worktree link.

The dialog runs a dry run first. It lists the commits, every blocker with its fix,
the project's checks, and the steps land will take. Land fast-forwards the main
checkout's branch to the worktree's branch, comments on the linked cards and moves
them to their board's done column, deletes ignored files in the worktree, then
removes the worktree and its branch. It never merges, rebases, stashes or pushes.

Land refuses while:

- either checkout has uncommitted or untracked files;
- the branch is not a fast-forward of the target: rebase it first;
- a linked card has open checklist items, or the branch moved since the card entered
  review;
- a task linked to the cards, or held by a session in the worktree, is unfinished;
- other sessions are attached to the worktree;
- a needed project check has no passed run on this exact tree;
- the project requires signatures and a commit has none.

**Run checks** runs the needed checks and judges the tree again when they end;
**Log** shows a run's output. Root may land with open checklist items, after the
branch moved since review, or without passed checks, giving a reason that goes on
the cards. **Stop these agents** stops idle attached sessions; they stay attached,
so the worktree is kept until you move or remove them.

If a step after the fast-forward fails, the merge stays. Once the daemon has saved
the record of the fast-forward, **Land again** finishes the rest. If saving that
record failed, resolve the cards and remove the worktree manually. If the demo VM
runs the worktree, switch it to another checkout first. From a shell:

```sh
slopctl worktree land feature --dry-run
slopctl worktree land feature
```

Landing needs the root token or an agent template with the **Land** permission.
To land by hand instead, merge or cherry-pick in a terminal, then follow
[Remove a worktree](project-worktrees.md#remove-a-worktree).

## Project checks {#checks}

A project's **Checks** tab (in the project editor) lists the commands that check a
worktree, such as `just client-lint && just client-test`. Each check runs
`sh -c COMMAND` in the worktree, in a sandbox of its own: no daemon credential, no
network unless the check enables it, and the Git metadata read-only. A check that
changes tracked files fails. Checks run one at a time on the host. **Paths** limits a
check to changes under those prefixes; a check without paths runs for every change.

The same tab sets the gates that use the checks:

- **Land needs a passed run** (on by default): a passed run of every needed check on
  the exact tree being landed.
- **Land needs a signature** (off by default): a signature header on every landed
  commit. Land does not verify the signature.
- **Run the checks when a worker finishes a task** (off by default): see
  [Finish gate](../reference/slopctl.md#finish-gate).

Checks come from the daemon's configuration, never from the checkout, but a worker
can still edit what a check runs, such as the justfile. A check is a quality gate, not
a security boundary.
