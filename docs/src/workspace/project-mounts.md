# Project access

Agents see the whole host except [hidden paths](../sandbox/security.md#what-isolation-provides).
A project's **Access** tab changes that after an agent restart; the agent editor's
**Preview** tab shows the result. The first row makes the project directory
**Read-write** (default) or **Read-only**.

<a id="hidden-paths"></a>

## Hidden paths

**Hide path** takes a literal path (no wildcards), absolute or relative to the
project, such as `.env` or `/srv/secrets`. Hidden paths read as
empty. A path missing when the agent starts is not hidden. `/`, your
home and the project directory cannot be hidden. Relative paths follow the
[worktree](project-worktrees.md); worktree sessions refuse absolute paths inside
the project directory.

<a id="give-agents-access-to-another-folder"></a>

## Additional paths

**Add path** mounts **From** (absolute, on the daemon's machine) at **To**,
read-only or read-write; a relative **To** is inside the checkout. The same path in
both changes access in place.

Other projects are hidden, including worktrees added from elsewhere on disk.
**Add project** exposes one at its original path, without its extra rows.

## Shared cache mounts

A **Cache** mount shares build files across [worktrees](project-worktrees.md), if
the tool tolerates other checkouts and concurrent builds (Rust `target` does not). Host caches such as `~/.cargo/registry` are already shared.

<a id="set-up-a-cache"></a>

### Cache setup

Choose **Add path > Cache**. Leave **From** blank for managed storage, or give an
absolute directory outside the project and its worktrees. Set **To** to the tool's
cache directory. A relative **To** links the cache into every checkout, current and
future. An absolute **To**, required in sidecar mode, mounts it only in the
sandbox; keep it outside the original checkout.

<a id="if-the-destination-already-contains-files"></a>

### Cache conflicts

Existing files block a cache link: move them into the cache directory named in the
error, remove the empty destination and save. Saving also restores a missing link.
Agents cannot start until links are right.

<a id="find-or-stop-sharing-a-cache"></a>

### Cache storage and removal

**Settings > Storage** lists caches and sizes. Removing the row removes the links
and keeps the files, as does removing projects, workers or worktrees.
