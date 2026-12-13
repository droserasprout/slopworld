# Project access

Agents see the whole host except [hidden paths](../sandbox/security.md#what-isolation-provides).
A project's **Access** tab adjusts that for its agents: hide more paths, make a
path read-only or writable, mount a folder somewhere else, or share a cache.
Restart running agents to apply changes.

The first row controls the project directory. It defaults to **Read-write**;
choose **Read-only** to prevent agents from changing its files. This row cannot
be removed.

<a id="hidden-paths"></a>

## Hidden paths

1. Select **Hide path**.
2. Set **Path** to an absolute path, or one relative to the project directory,
   such as `.env` or `/srv/secrets`.
3. Select **Save** and restart running agents.

A hidden directory looks empty and a hidden file reads as empty. Paths are
literal; wildcards are rejected. A path that does not exist when the agent starts
is not hidden, even if it appears later. You cannot hide `/`, your home
directory, or the project directory itself.
Relative paths follow the selected [worktree](project-worktrees.md); an
absolute path inside the project directory is refused for worktree sessions,
so write it as a relative path.

<a id="give-agents-access-to-another-folder"></a>

## Additional paths

1. Select **Add path**.
2. Set **From** to an existing file or folder's absolute path on the daemon's
   machine, such as `/home/alex/shared-docs`.
3. Set **To** to where agents should see it. An absolute path such as `/mnt/docs`
   stays fixed; a relative path such as `docs` is inside the agent's checkout.
4. Choose **Read-only** or **Read-write**, then **Save**.

With the same path in **From** and **To**, the row changes access in place: it
protects a writable path, or makes a path inside a hidden or read-only one visible
and writable.

Other projects are hidden from a project's agents, including worktrees added
from an existing checkout elsewhere on disk. **Add project** exposes
another project's directory at its original path. Its additional rows are not
copied, and later directory changes do not update this row. Select **Remove** to
remove a row.
Use the agent editor's **Preview** tab to check access.

## Shared cache mounts

A **Cache** mount shares build files across [worktrees](project-worktrees.md).
The tool must support sharing that cache across different source checkouts and
concurrent builds. For Rust, keep `target` directories separate per worktree.
Host tool caches such as `~/.cargo/registry` or `~/.cache/sccache` need no mount:
agents already share them with the host.

<a id="set-up-a-cache"></a>

### Cache setup

1. Select **Add path** and choose **Cache**.
2. Leave **From** blank for managed storage, or enter an absolute cache directory
   outside the project and its worktrees. SlopWorld creates it if needed.
3. Set **To** to the cache directory required by the tool.
4. Select **Save** and restart running agents.

For a relative **To** path, saving links the cache into every checkout, including
**main** and future worktrees. Host shells and agents use the same cached files.

An absolute **To** path mounts the cache only inside the sandbox, without checkout
links. Keep it outside the original checkout when using worktrees. Sidecar mode
requires an absolute destination.

<a id="if-the-destination-already-contains-files"></a>

### Cache conflicts

Existing files block creation of a cache link. Move them into the cache directory
shown in the error, remove the empty destination directory, and save again.

For a missing cache link, save the mounts again. If a link points elsewhere,
restore its original target first. Agents cannot start until required links are
correct.

<a id="find-or-stop-sharing-a-cache"></a>

### Cache storage and removal

**Settings > Storage** shows cache paths and sizes. To stop sharing a cache,
remove its mount row and save. SlopWorld removes its checkout links and keeps the
cached files. Removing projects, workers, or worktrees also keeps cache data.
