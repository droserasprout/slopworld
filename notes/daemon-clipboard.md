# Clipboard boundary

The client owns clipboard access, even when the daemon runs remotely. The daemon never reads
or writes the desktop clipboard of its host.

## Copies made by programs

A program copies with OSC 52. The daemon publishes a `clipboard` event with the session name
and run ID, only to root clients that are subscribed to that terminal. Publication validates
the reader, and the client validates the run before it writes its own clipboard. The events
keep their place among control events and are not replayed on reconnect. A mirror nobody
watches keeps only its latest pending write until someone does. OSC 52 reads are not
supported.

A program must not replace the clipboard unseen. The client therefore writes at once only
within a few seconds of its own input to that terminal (`CLIPBOARD_GRACE_MS` in
`web/src/hub/hub.ts`). Any other write waits in `Hub.clipboardRequest` behind a notice with
a Copy button. The same notice appears when the browser refuses a quick write: WebKit allows
one only while it handles a click or key press, never from a socket message.

## Pasting images

Codex and Claude panes accept PNG images from the clipboard. PRIMARY and host shells accept
text only. Pasted text always stays literal, file URIs included, and the daemon never
imports a path from the desktop.

The client uploads the bytes in the WebSocket's `paste.image_data` with a required run ID.
Only a root client may upload, and only to a current Codex or Claude agent.
`session/capture/images.rs` admits the paste, then `sandbox/images.rs` checks size, format
and decoded dimensions and stages the file. A refusal reaches the pane as `command_failed`
([wire](protocol-wire.md)).

The agent sees its images read-only at `/tmp/slopworld-images`, mounted after the other
overlays. A successful launch records the mount in a private tmux option, which survives
adoption and gates later imports. A run without that option needs a restart. The redacted
launch plan is not evidence that the mount exists.

A failed or cancelled import is removed. Accepted images follow the private state through
reset, trash, restore and cleanup. Staging evicts the oldest images to stay within its count
and size limits, so an agent that rereads an old path may find it gone.

### How agents recognize an image

Both agents attach an image when a bracketed paste holds its path, so keep tmux's bracketed
paste as the application negotiated it.

- Codex 0.162.0 attaches a readable image path pasted into its editable composer. See its
  [paste
  handler](https://github.com/openai/codex/blob/rust-v0.162.0/codex-rs/tui/src/bottom_pane/chat_composer/paste_input.rs)
  and [image
  handler](https://github.com/openai/codex/blob/rust-v0.162.0/codex-rs/tui/src/bottom_pane/chat_composer.rs).
- Claude Code 2.1.332 attaches each image of a paste that holds only absolute image paths.
  An empty bracketed paste makes it read its own clipboard, which the sandbox does not
  provide.

`accepts_image_paths` in `session/capture/images.rs` and `acceptsImagePaste` in
`web/src/platform/clipboard.ts` must list the same presets. Terminal input
(`web/src/views/terminal/`) owns the client's ordering and its delayed run checks.
