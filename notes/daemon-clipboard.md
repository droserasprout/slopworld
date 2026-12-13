# Clipboard boundary

The client owns clipboard access even when the daemon runs remotely. Codex and Claude
panes accept PNG offers; the client uploads the bytes. Other text stays literal.
PRIMARY reads and host shell panes accept text only.

## Application copies

Application OSC 52 writes publish `clipboard` events with the session name and run
ID. Only root clients with a current subscription receive them. Publication validates
the reader identity; the client validates the run and writes its own desktop clipboard
without issuing another daemon clipboard request. Copy events retain control-event
ordering and are not replayed on reconnect. Unwatched mirrors keep only their latest
pending write until watched. OSC 52 reads remain unsupported.

The client writes at once only within five seconds of its own input to that terminal
(`CLIPBOARD_GRACE_MS` in `web/src/hub/hub.ts`). Any other write waits in
`Hub.clipboardRequest` and is shown as a notice with a Copy button, so a program cannot
replace the clipboard unseen. A quick write the browser refuses (WebKit allows one only
while a click or keypress is being handled, never from a socket message) falls back to
the same notice, whose click retries it.

The daemon does not read or write its host desktop clipboard.

## Image transport

WebSocket `paste.image_data` carries client image bytes with a required run ID.
Only root clients may upload to a current Codex or Claude agent. The daemon validates size,
format and decoded dimensions before staging in the existing private image mount.
Uploads work independently of desktop access, including remote daemons and sidecars.
Clients reject PNG uploads larger than 20 MiB.

`session/capture/images.rs` admits root-authorized image paste;
`sandbox/images.rs` validates uploaded bytes and stages bounded images. Text paste
always stays literal, including file URIs; the daemon does not import desktop paths.

The session's private image directory mounts read-only at `/tmp/slopworld-images`
after other overlays. A successful launch records the mounted state identity in a
private tmux option, which survives adoption and gates imports. Existing runs need
a restart to gain the mount; redacted diagnostic plans are not capability evidence.
Uncommitted imports are removed on failure or cancellation. Accepted images follow
private-state reset, trash, restore, and temporary-session cleanup. Staging evicts the
oldest imports to stay within 128 files and 256 MiB, so a long-lived agent keeps taking
images; an agent that rereads a long-evicted path finds it gone. Refusals reach the pane
through `command_failed` ([wire](protocol-wire.md)).

Codex attaches a readable image path pasted into its editable composer. Keep tmux's
application-negotiated bracketed paste behavior. The checked contract is in Codex
0.162.0's [paste
handler](https://github.com/openai/codex/blob/rust-v0.162.0/codex-rs/tui/src/bottom_pane/chat_composer/paste_input.rs)
and [image
handler](https://github.com/openai/codex/blob/rust-v0.162.0/codex-rs/tui/src/bottom_pane/chat_composer.rs).
Claude Code 2.1.332 likewise reads one bracketed paste holding only absolute image
paths and attaches each image. An empty bracketed paste makes it read its own clipboard,
which the sandbox does not provide. `accepts_image_paths` in `session/capture/images.rs`
and `acceptsImagePaste` in `web/src/platform/clipboard.ts` must list the same presets.
Terminal input (`web/src/views/terminal/`) owns client ordering and delayed run checks.
