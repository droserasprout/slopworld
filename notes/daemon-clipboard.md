# Clipboard boundary

The client owns clipboard access, even when the daemon runs remotely. The daemon never reads
or writes the desktop clipboard of its host.

## Copies made by programs

A program copies with OSC 52. The daemon publishes a `clipboard` event only to root clients
that are subscribed to that terminal, and does not replay it on reconnect. OSC 52 reads are
not supported.

A program must not replace the clipboard unseen. The client therefore writes at once only
within a few seconds of its own input to that terminal. Any other write waits behind a
notice with a Copy button. The same notice appears when the browser refuses a quick write:
WebKit allows one only while it handles a click or key press, never from a socket message.

## Pasting images

Codex and Claude panes accept images from the clipboard; host shells accept text only.
Pasted text always stays literal, file URIs included, and the daemon never imports a path
from the desktop. Only a root client may upload, and only to a current run.

The agent sees its images read-only at `/tmp/slopworld-images`. A successful launch records
that mount in a private tmux option, which survives adoption and gates later imports. A run
without the option needs a restart. The redacted launch plan is not evidence that the mount
exists.

Both agents attach an image when a bracketed paste holds its path, so image import depends
on the paste mode that the application [negotiated](daemon-terminal-capture.md#input).

- Codex 0.162.0 attaches a readable image path pasted into its editable composer. See its
  [paste
  handler](https://github.com/openai/codex/blob/rust-v0.162.0/codex-rs/tui/src/bottom_pane/chat_composer/paste_input.rs)
  and [image
  handler](https://github.com/openai/codex/blob/rust-v0.162.0/codex-rs/tui/src/bottom_pane/chat_composer.rs).
- Claude Code 2.1.332 attaches each image of a paste that holds only absolute image paths.
  An empty bracketed paste makes it read its own clipboard, which the sandbox does not
  provide.

`accepts_image_paths` in `session/capture/images.rs` and `acceptsImagePaste` in
`web/src/platform/clipboard.ts` must list the same presets.
