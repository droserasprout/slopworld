# Project worktrees

Worktrees are separate checkouts of the project's Git repository. Several agents
can share one. Completing a task or removing a worker leaves its worktree in place.

<a id="create-and-use-a-worktree"></a>

## Setup

Open the project's **Worktrees** tab. Select **Create** for a new checkout from a
committed revision, or **Add** to register an existing checkout of the same
repository. The original checkout appears as **Main**.

New worktrees start on a branch with the same name. Choose an unused, valid Git
branch name without slashes. A worktree cannot be named **main** or with 16
lowercase hex characters, the shape of a worktree ID, because commands that take
a worktree accept those as well as names. Uncommitted changes stay in the
original checkout.

Choose a worktree in **Spawn worker** or in agent settings. Stop an agent before
changing its worktree. Select **Terminal** in the worktree list to open a shell
in that checkout.

Add `.worktrees/` to the project's Git ignore rules to keep nested checkouts out
of commits. See [Paths and files](../reference/paths.md) for storage locations.

## Renaming

For a ready managed worktree, move or remove attached sessions, then select
**Rename**. Renaming moves its directory; its branch keeps its name.
External checkouts cannot be renamed here.

<a id="remove-a-worktree"></a>

## Removal

To merge a worktree's branch and remove the worktree in one step, use
[Land](review-changes.md#land). To remove it without landing, move or remove all
attached sessions, including stopped workers and host shells, then select
**Remove** on the worktree row, or **Unregister** for an
external checkout. You cannot remove **Main**.

A managed checkout must have no uncommitted changes or extra files, including
ignored build output. Its current commit must belong to a retained local branch,
and its cache links must be intact. Resolve any reported conflict and try again.
Branches and shared cache data are kept.

For an external checkout, **Unregister** only removes it from SlopWorld; its files
and Git registration stay in place. Remove registered worktrees before removing
the project.

`slopctl worktree remove` takes worktree names, IDs, or quoted name globs, and can
tear a checkout down in one step:

```sh
slopctl worktree remove review --project repo --delete-branch
slopctl worktree remove 'agent-*' --project repo --delete-files --delete-branch
```

- `--delete-files` also deletes an external checkout's files and its Git
  registration.
- `--delete-branch` also deletes the branch the checkout has checked out. Another
  local branch must contain its commits. An external checkout needs
  `--delete-files` too.
- `--force` discards uncommitted and extra files, a Git worktree lock, and
  commits that no other local branch contains.

`--delete-files` and `--force` require the root token.
Attached sessions and submodules still block removal. Each matching worktree is
attempted once, however many targets name it; the command reports the ones it
could not remove and exits with an error.

<a id="browse-several-checkouts"></a>

## Browsing

Files, Git, and Search show every checkout of the projects enabled in the Project
filter. Fold the checkouts you are not using.

<a id="access-and-related-guides"></a>
<a id="worktree-cli-examples"></a>

## Related guides

- [Project access](project-mounts.md#shared-cache-mounts) covers shared build caches.
- [Using slopctl](../reference/slopctl.md) covers worktree and worker commands.
- [Interface](../workspace/interface.md) covers browsing and the project filter.
