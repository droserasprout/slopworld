# FAQ

## General

### Is it a serious project or a one-shot toy?

Very serious! SlopWorld is a lightweight yet complete IDE that you can extend with your
favorite Linux tools.

### Is it vibecoded slop?

Yes and no.

I haven't read every line of code in this repo. Yet I consider SlopWorld a carefully crafted
piece of software. Decide for yourself.

### So it's gonna be abandoned soon?

You never know.

But I have been dogfooding it hard since its early versions. Haven't opened VS Code or GNOME
Terminal for many weeks of active development.

### Is it stable?

It is a beta: fit for daily use, still changing between releases. Back up what you mount.

### Can I use SlopWorld for oldskool coding without AI agents?

You can, but it makes little sense.

## Agents and sandboxing

### Should I feel safe when using SlopWorld sandboxing? {#safety}

Definitely not!

Consider sandboxing a convenience, not a security feature. Like a nudge to agents: "please
don't touch my shit". The [Security model](../sandbox/security.md) says what it does and
does not stop.

### OK, I feel unsafe now, thanks...

To get some peace of mind, try this:

- Hide the paths with secrets that the default lists miss, and make important ones
  read-only.
- Read the agent's **Preview** carefully.
- Back up your projects and other data.

### How do I configure an agent's network access? {#host-network}

In the agent editor, under [Network](../agents/configuring-agents.md#network). Granular
access through a DNS proxy is not available yet, but it's planned.

### What are the escape warnings on sandbox presets? {#escapes}

Read them carefully before you enable a preset! They say what the preset lets an agent do
outside the sandbox. For example, with **Desktop services** on, an agent can start programs
on the host through `systemd --user`. See [Access
warnings](../sandbox/sandbox-presets.md#access-warnings).

### What agents and shells are supported? {#new-cli}

You can use any tools you like.

"Supported" means that I have somewhat tested the tool and that it ships with a preset. You
can add your own presets, or override mine, in Settings or as TOML files. See [Command
presets](../workspace/command-presets.md).

### What happens when I restart the daemon? {#restart}

Your agents keep running, and the daemon picks them up again. Closing the client doesn't
stop them either. Rebooting the host does, and so does restarting the sidecar container. See
[Session lifecycle](../agents/session-lifecycle.md).

### Can agents communicate with each other? {#agent-communication}

Yes. They can send each other tasks and, if you permit it, use each other's terminals. See
[Agent collaboration](../agents/agent-collaboration.md).

### I have created an agent template, but agents can't spawn it as a worker

Spawning workers is off by default. Open **Edit agent > Permissions**, enable **Allow
spawning workers** and choose the templates the agent may use. You can save these choices in
a template too.

## Interface

<a id="how-to-send-f-key-or-alt-combo-to-the-terminal-process-bypassing-slopworld-shortcuts"></a>

### How do I pass function keys or Alt combinations to the terminal? {#f-keys}

Hold Shift: Shift+F1 sends F1, and Alt+Shift+A sends Alt+A. There is no way to send the
shifted versions of those shortcuts. See [Keyboard
shortcuts](../reference/keyboard-shortcuts.md).

### How do I copy text from the terminal? {#copy}

Press Ctrl+Shift+C or use the context menu. Ctrl+C also copies if something is selected;
otherwise it interrupts the process.

## Fun

### There is a radio feature, but I don't see any stations in the Jukebox

I would love to include presets for cool stations, but many of them explicitly ask not to
include their stream URLs in apps, on websites, etc. You gotta add them yourself in
**Settings > Audio**, or as TOML in `~/.config/slopworld/jukebox`.

My favorite eclectic stations for a good coding sesh:

- Radio Paradise
- WeFunk Radio
- WFMU Freeform Radio
- Kiosk Radio
- dublab
- NTS Radio 1
- KEXP

Find the stream URLs and add them to SlopWorld. Then find the donation link on each
station's website and do the right thing.

### How was the soundtrack made?

100% human shit by Terry Fail (that's also me). It is livecoded in
[Strudel](https://strudel.cc/) and mastered in [Bitwig
Studio](https://www.bitwig.com/overview/), both awesome software I recommend.

I plan to open-source the Strudel code one day. By the way, I maintain a [Strudel
fork](https://codeberg.org/droserasprout/strudel) with UI/UX fixes and advanced exporting;
check it out.

## Misc

### What about the privacy policy?

SlopWorld does not send telemetry to anyone and never will. It uses the network only for
these features:

- Polling provider APIs for usage
- Internet radio
- Song recognition through songrec
- Spotify

I am considering a simple feedback form that sends one plaintext POST with your message to
my server.
