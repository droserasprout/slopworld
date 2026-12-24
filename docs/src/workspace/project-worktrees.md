# Project worktrees

Worktrees are separate checkouts of a project's repository. Several agents can
share one; it outlives their tasks.

<a id="create-and-use-a-worktree"></a>

## Setup

In the project's **Worktrees** tab, **Create** checks out a committed revision on
a new branch of the same name; **Add** registers an existing checkout. The original
is **Main**. Names are unused branch names without slashes, not **main** and not 16
lowercase hex characters (a worktree ID's shape).

Pick one in **Spawn worker** or agent settings (stop the agent first). Ignore
`.worktrees/` in Git. See [paths](../reference/paths.md) and
[shared caches](project-mounts.md#shared-cache-mounts).

## Renaming

**Rename** moves a managed worktree's directory, not its branch, once attached
sessions are gone and no check, land or rebase uses it. External checkouts cannot be renamed.

<a id="remove-a-worktree"></a>

## Removal

[Land](review-changes.md#land) merges and removes in one step. Otherwise **Remove** a
managed checkout, or **Unregister** an external one (its files stay). **Main** cannot be
removed; remove worktrees before their project.

**Remove** deletes the checkout and keeps its branch and cache data. It is refused unless:

- no session is attached, stopped workers and host shells included (this also applies to
  **Unregister**);
- the checkout has no uncommitted, untracked or ignored files (`git clean -fdX` deletes
  ignored ones, such as build output and an ignored `.env`);
- a local branch contains its current commit;
- its cache links are unchanged.

`slopctl worktree remove` takes names, IDs or quoted globs:

```sh
slopctl worktree remove 'agent-*' --project repo --delete-files --delete-branch
```

- `--delete-files`: delete an external checkout's files and Git registration.
- `--delete-branch`: delete its checked-out branch; another local branch must
  contain its commits. An external checkout also needs `--delete-files`.
- `--force`: discard uncommitted and extra files, a Git worktree lock, and commits
  no other local branch contains.

`--delete-files` and `--force` need the root token. Attached sessions and
submodules still block removal; failures exit nonzero.

<a id="browse-several-checkouts"></a>

## Browsing

Files, Git, Search and the file palette show every checkout of the projects in
the shared **Project** filter; Library has its own filter.
