# Host file access

`files/mutations.rs` owns create/rename/removal policy and effects;
`files/preview.rs` owns bounded text/image reads and reader stamps;
`files/preview_scope.rs` owns scoped containment. API handlers decode requests and
project results. These operations use literal filesystem identities: preserve
whitespace and do not expand environment variables or home expressions.

Mutation paths reject `.` and `..` segments. Rename must not replace a destination,
even one created concurrently. Removal acts on a final symlink, preserving its target.
A scoped preview cannot escape its root through a symlink or concurrent replacement.

Text reads stop at 8 MiB (`files/preview.rs`); a larger file is served as its whole
lines within the limit, flagged `truncated`, and the client opens it read-only.
`api/compression.rs` gzips read, patch, browse and search replies of 16 KiB or more for
peers off loopback; loopback, including a reverse proxy on the same host, gets them as is.

`files/watch.rs` watches the folders and files one socket names in `WatchReq` (the full
set each time), over that socket's own inotify instance; `api/ws/watch.rs` sends the
data-free `FilesChanged`, at most one per two seconds. The client reads through the
ordinary routes and may stop polling a path only between its `armed` and `lost` reports,
keeping a one-minute read. Unarmed on purpose: network and FUSE mounts, which accept a
watch but stay silent, and symlinked files. Renaming an ancestor sends a watched folder
no event, so the client repeats its request every minute to resolve the paths again.
Two more changes wait for the minute read: a listing hides a dangling symlink, so its
target appearing elsewhere is unseen, and so is a collapsed folder losing its last entry.
`git/watch.rs` follows [checkouts](daemon-git.md), one watch per checkout across sockets.
The device preference `watchFiles` switches the client back to polling everything;
`web/e2e/watching.spec.ts` compares both.

`files/find.rs` looks files up by name for the palette: one ripgrep listing per checkout
and `hidden` setting, at most four walking at a time, ranked on a blocking thread.
Concurrent requests share a walk, and later typing pauses rank the same listing for five
seconds, so a file created meanwhile shows up only after that. The client
(`web/src/app/services/fileFinder.ts`) asks only a daemon that reports `find_files`;
aborting the last request waiting on a walk kills it.

`files/search.rs` runs one ripgrep per checkout for a search in Code: two threads each, at
most four runs at a time, and 20 seconds per run, after which the matches found so far
return marked truncated. The client (`web/src/app/services/search.ts`) aborts a run when
another starts or the tab closes, which kills its ripgrep.

`files/edit.rs` saves editor text only when the file still matches the pane's baseline.
It writes a synced temporary file and renames it over the original, then syncs the
directory. A file with more than one hard link is rewritten in place instead, so its
other names keep the new contents; that write is not atomic.

`process.rs` owns a separate process group for bounded host commands. Timeout,
I/O failure, and request cancellation terminate that group, including child commands;
commands that deliberately create a new session or process group escape this boundary.

Previews, saves, and directory browsing require root capability. Omitting a
preview root permits unscoped reads; browsing does not use preview scopes.
The Files UI (`web/src/views/browse/`) owns captured roots and reader identity.
