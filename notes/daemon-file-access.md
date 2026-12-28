# Host file access

`files/` serves the Code screen and file previews. Paths are literal filesystem identities:
keep whitespace, and expand neither environment variables nor `~`. API handlers decode
requests and project results; the Files UI (`web/src/views/browse/`) owns captured roots and
reader identity.

Previews, saves and directory browsing require root. A preview without a root reads
unscoped. Browsing does not use preview scopes.

## Watching

`files/watch.rs` watches the folders and files that a socket shows, and `api/ws/watch.rs`
tells the client that something changed, without data. The client then reads through the
ordinary routes. It may stop polling a path only between that path's `armed` and `lost`
reports, and it still reads everything once a minute, because inotify cannot report all
changes:

- Renaming an ancestor sends a watched folder no event. The client repeats its request every
  minute, which resolves the paths again.
- A listing hides a dangling symlink, so the appearance of its target goes unseen.
- A collapsed folder may lose its last entry.

Network and FUSE mounts stay unarmed on purpose, because they accept a watch and never
report. Symlinked files stay unarmed too. [Checkouts](daemon-git.md#watching-a-checkout)
have their own watcher. `web/e2e/watching.spec.ts` compares watching with polling.

## Traps

- A file with more than one hard link is saved in place, so its other names keep the new
  contents. That write is not atomic.
- `files/find.rs` shares and briefly keeps a listing per checkout, so a file created
  meanwhile appears only after that.
- A reverse proxy on the same host counts as a loopback peer and gets uncompressed replies.
- `process.rs` ends the whole process group of a bounded host command. A command that
  creates its own session or process group escapes this.
