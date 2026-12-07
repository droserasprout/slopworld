# Host file access

`files/mutations.rs` owns create/rename/removal policy and effects;
`files/preview.rs` owns bounded text/image reads and reader stamps;
`files/preview_scope.rs` owns scoped containment. API handlers decode requests and
project results. These operations use literal filesystem identities: preserve
whitespace and do not expand environment variables or home expressions.

Mutation paths reject `.` and `..` segments. Rename must not replace a destination,
even one created concurrently. Removal acts on a final symlink, preserving its target.
A scoped preview cannot escape its root through a symlink or concurrent replacement.

`files/edit.rs` saves editor text only when the file still matches the pane's baseline.
It writes a synced temporary file and renames it over the original, then syncs the
directory. A file with more than one hard link is rewritten in place instead, so its
other names keep the new contents; that write is not atomic.

`process.rs` owns a separate process group for bounded host commands. Timeout,
I/O failure, and request cancellation terminate that group, including child commands;
commands that deliberately create a new session or process group escape this boundary.

Previews, saves, and directory browsing require root capability. Omitting a
preview root permits unscoped reads; browsing does not use preview scopes.
The Files UI (`web/src/sidebar/files/`) owns captured roots and reader identity.
