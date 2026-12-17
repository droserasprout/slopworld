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

## Worktree integration and cleanup

A finishing worker does not commit, merge, or remove its worktree. Review and
commit there first, then use a terminal for merging or cherry-picking into another
branch, then follow [Remove a worktree](project-worktrees.md#remove-a-worktree)
when the checkout is no longer needed.
