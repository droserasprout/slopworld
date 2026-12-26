# Worktrees

A worktree is a second checkout of the same Git repository, in its own directory and on its
own branch. Give each agent its own and they can change the same files without conflict.
Several agents can also share one, for example a worker that writes code and one that
reviews it.

<a id="create-and-use-a-worktree"></a>

## Setup

In the project's **Worktrees** tab, choose **Create** and enter a name. You get a new branch
with that name, starting at the committed revision you pick. The project's original checkout
is called **Main**. To use a checkout you made yourself, choose **Add**.

Then pick the worktree when you spawn a worker, or in an agent's settings while it is
stopped.

Worktrees are created in `.worktrees/` in the project, so add that to `.gitignore`. A
worktree stays when the agents that used it are gone.

A name must be a new branch name without slashes. `main` is taken, and so is anything that
looks like a worktree ID (16 lowercase hex characters).

Related: [shared caches](project-mounts.md#shared-cache-mounts) and
[paths](../reference/paths.md).

## Renaming

**Rename** moves the worktree's directory and leaves its branch alone. It has to wait until
no session is attached and no check, land or rebase is running there. A checkout you added
yourself cannot be renamed.

<a id="remove-a-worktree"></a>

## Removal

If the work is finished, [land it](review-changes.md#land): that merges the branch and
removes the worktree in one step.

Otherwise choose **Remove**. It deletes the checkout but keeps the branch and any cache. To
protect your work, it refuses unless:

- no session is attached, including stopped workers and host shells;
- there are no uncommitted, untracked or ignored files. `git clean -fdX` deletes the ignored
  ones, such as build output, but also an ignored `.env`;
- a local branch contains the current commit;
- its cache links are unchanged.

A checkout you added has **Unregister** instead, which leaves its files alone. It also needs
all sessions detached. **Main** cannot be removed, and a project can be removed only after
its worktrees.

### From a shell

`slopctl worktree remove` takes names, IDs or quoted patterns:

```sh
slopctl worktree remove 'agent-*' --project repo --delete-files --delete-branch
```

- `--delete-branch` also deletes the branch, if another local branch has its commits. For a
  checkout you added, it needs `--delete-files`.
- `--delete-files` deletes the files and Git registration of a checkout you added. It needs
  the root token or [SlopWorld control](../sandbox/security.md#slopworld-control).
- `--force` throws away uncommitted and extra files, a Git worktree lock, and commits that
  no other local branch has. It needs the root token or SlopWorld control.

Nothing overrides attached sessions or submodules. The command exits nonzero if any removal
fails.

<a id="browse-several-checkouts"></a>

## Browsing

Code, search and the command palette cover every checkout of the projects selected in the
**Project** filter. The Library has a filter of its own.
