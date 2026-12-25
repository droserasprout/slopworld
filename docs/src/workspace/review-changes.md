# Git

In **Code** (**F2**), choose **Git** above the checkouts to list the changed files of every
checkout in the [Project filter](project-worktrees.md#browse-several-checkouts). From there
you can read diffs, stage, commit, and land a finished worktree. Git runs on the daemon's
machine.

## Change review

Click a changed file to see its diff. Changes are grouped as in Git: **Staged** is what the
next commit will contain, and **Unstaged** is everything since.

**Diff all** on the checkout's heading shows all of it against the last commit, new files
included. A folder's **Diff** does the same for that folder.

Wait until the agent says it is done. **Idle** only means that its terminal is quiet. An
open diff does not follow later changes, so use **Refresh** on the checkout and open the
diff again. If a change is too big to show in full, choose **Terminal (host)** on the
checkout's heading and use `git` there.

## Staging and commits

Right-click a file or folder to **Stage**, **Unstage** or **Discard** it. **Discard**
restores the staged version, or the last commit if nothing is staged, and deletes a new
file. If an agent edits a file after you staged it, stage it again.

The checkout's heading has **Stage all**, **Unstage all** and **Commit staged changes**. A
commit runs the repository's hooks, for at most 15 minutes, and carries on if you close the
page. If a hook fails, you see its output.

## Land a worktree {#land}

Landing takes a finished worktree to your main branch and cleans up after it. First commit
the work in the worktree. Then choose **Land…** on the worktree, beside its commits in Code,
or on the worktree link of a card.

A dialog lists the commits, the checks and the steps, and says what is still in the way.
When you confirm, SlopWorld:

1. fast-forwards the main checkout's branch to the worktree's branch;
2. comments on the linked cards and moves them to Done;
3. deletes the worktree with its ignored files, and its branch.

It never merges, rebases, stashes or pushes.

### What blocks landing

- Either checkout has uncommitted or untracked files.
- The branch is behind. Rebase it.
- A linked card has open checklist items, or the branch changed after the review.
- A task linked to the cards, or held by an agent in the worktree, is not finished.
- Other sessions use the worktree. **Stop these agents** stops the idle ones, but they stay
  attached.
- A required [check](#checks) has not passed on exactly this version. Choose **Run checks**,
  and **Log** for the output.
- Signatures are required and a commit has none.

You can override the checklist, review and check blockers. Skipping checks asks for a reason
and records it on the cards.

If a demo VM runs this worktree, switch it to another one first.

### If landing stops partway

- If the fast-forward failed, look at the main checkout with `git status` and `git log`. A
  timeout can leave it partly updated. Fix the problem and land again.
- If the fast-forward worked but could not be recorded, move the cards to Done and remove
  the worktree by hand.
- If it was recorded, **Land again** finishes the rest. If the worktree is already gone,
  move the remaining cards by hand.

### Who can land

You can, and so can an agent with both **Land worktrees** and **Manage worktrees** under
**Edit > Permissions**. Workers that an agent spawns never can. From a shell, use
`slopctl worktree land`.

To land by hand, merge in a terminal and then [remove the
worktree](project-worktrees.md#remove-a-worktree).

## Project checks {#checks}

Checks are commands that should pass before work lands, such as
`just client-lint && just client-test`. Add them in the project's **Checks** tab. **Paths**
limits a check to changes in certain directories.

A check runs with `sh -c` in the worktree, one at a time, in a sandbox of its own. It has
network access only if you enable it, and it fails if it changes tracked files.

These settings decide when checks matter:

- **Land needs a passed run** is on by default.
- **Land needs a signature** is off by default. It asks for a signature on every commit but
  does not verify it.
- **Run the checks when a worker finishes a task** is off by default. See [Finish
  gate](../reference/slopctl.md#finish-gate).

Workers cannot change the list of checks, but they can edit what a check runs, for example
the justfile. Checks keep quality up; they are not a security boundary.
