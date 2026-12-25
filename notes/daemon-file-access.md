# Host file access

`files/` serves the Code screen and file previews. Paths are literal filesystem identities:
keep whitespace, and expand neither environment variables nor `~`. API handlers decode
requests and project results; the Files UI (`web/src/views/browse/`) owns captured roots and
reader identity.

Previews, saves and directory browsing require root. A preview without a root reads
unscoped. Browsing does not use preview scopes.

## Reading

`files/preview.rs` bounds text and image reads and stamps readers. A text file over the
limit is served as the whole lines within it and flagged `truncated`, and the client opens
it read-only. `files/preview_scope.rs` keeps a scoped preview inside its root, even through
a symlink or a concurrent replacement.

`api/compression.rs` gzips large read, patch, browse and search replies for peers off
loopback. A reverse proxy on the same host counts as loopback and gets them uncompressed.

## Changing files

`files/mutations.rs` owns create, rename and removal. It rejects `.` and `..` segments. A
rename never replaces a destination, even one created concurrently. Removing a symlink keeps
its target.

`files/edit.rs` saves editor text only when the file still matches the pane's baseline. It
writes a synced temporary file, renames it over the original and syncs the directory. A file
with more than one hard link is rewritten in place, so its other names keep the new
contents. That write is not atomic.

## Watching

Each socket names the full set of folders and files it shows in `WatchReq`, and
`files/watch.rs` watches them over an inotify instance of that socket. `api/ws/watch.rs`
sends `FilesChanged` without data, at most once per two seconds. The client then reads
through the ordinary routes. It may stop polling a path only between that path's `armed` and
`lost` reports, and it still reads everything once a minute.

The minute read covers what inotify cannot report:

- Renaming an ancestor sends a watched folder no event. The client repeats its request every
  minute, which resolves the paths again.
- A listing hides a dangling symlink, so the appearance of its target goes unseen.
- A collapsed folder may lose its last entry.

Network and FUSE mounts stay unarmed on purpose, because they accept a watch and never
report. Symlinked files stay unarmed too. [Checkouts](daemon-git.md#watching-a-checkout)
have their own watcher. The device preference `watchFiles` switches the client back to
polling, and `web/e2e/watching.spec.ts` compares the two.

## Finding and searching

`files/find.rs` looks up files by name for the palette. Requests for one checkout share a
ripgrep listing, and later typing ranks that listing for a few seconds, so a file created
meanwhile appears only after that. Aborting the last request that waits on a walk kills it.
The client (`web/src/app/services/fileFinder.ts`) asks only a daemon that reports
`find_files`.

`files/search.rs` runs one ripgrep per checkout, limited in threads, concurrency and time. A
run that reaches its time limit returns the matches so far, marked truncated. The client
(`web/src/app/services/search.ts`) aborts a run when another starts or the tab closes, which
kills its ripgrep.

## Child processes

`process.rs` runs each bounded host command in its own process group. A timeout, an I/O
failure or a cancelled request ends the whole group. A command that creates its own session
or process group escapes this.
