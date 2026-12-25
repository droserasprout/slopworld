# Project access

An agent can use the whole host except the paths that are [hidden by
default](../sandbox/security.md#what-isolation-provides), such as SSH keys and other
projects. The project's **Access** tab adjusts that for all agents in the project.

Changes apply when an agent restarts. The **Preview** tab in the agent editor shows the
result before you do.

The first row is the project directory itself. Agents can write there unless you set it to
**Read-only**.

<a id="hidden-paths"></a>

## Hidden paths

**Hide path** makes a file or directory look empty, for example `.env` or `/srv/secrets`. A
relative path is inside the project and also applies in its
[worktrees](project-worktrees.md).

- Paths are literal. Wildcards do not work.
- A path that does not exist when the agent starts is not hidden, even if it appears later.
- You cannot hide `/`, your home or the project directory.
- An agent in a worktree does not start if you hide an absolute path inside the project. Use
  a relative one.

<a id="give-agents-access-to-another-folder"></a>

## Additional paths

**Add path** makes a host directory available to agents, read-only or read-write. **From**
is an absolute path on the daemon's machine and **To** is where agents see it. A relative
**To** is inside the checkout. Use the same path in both to change the access of a directory
where it is.

Agents do not see your other projects, or their worktrees elsewhere on the disk. **Add
project** shows them one, at its usual path, but without the extra paths of that project.

## Shared cache mounts

Every worktree normally builds from scratch. A cache mount shares build files between them.

Use it only for tools whose cache works for several checkouts and several builds at once.
Rust's `target` does not. Caches in your home, such as `~/.cargo/registry`, are shared
already.

<a id="set-up-a-cache"></a>

### Cache setup

1. Choose **Add path > Cache**.
2. Leave **From** blank to let SlopWorld store the cache, or enter an absolute directory
   outside the project and its worktrees.
3. Set **To** to the tool's cache directory. A relative path is linked into every checkout,
   including future ones.

In sidecar mode **To** must be absolute. An absolute path is mounted only inside the sandbox
and must be outside the original checkout.

<a id="if-the-destination-already-contains-files"></a>

### Cache conflicts

If the cache directory already has files in a checkout, the link cannot be made, and agents
do not start until it is. Move the files to the cache directory named in the error, delete
the empty directory and save the project. Saving also restores a link that went missing.

<a id="find-or-stop-sharing-a-cache"></a>

### Cache storage and removal

**Settings > Storage** lists caches and their sizes. Removing the cache row from the project
removes the links and keeps the files. So does removing the project, a worker or a worktree.
