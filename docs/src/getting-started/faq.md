# FAQ

## General

### Is it a serious project or a one-shot toy?

Very serious! SlopWorld is a lightweight yet complete IDE that you can extend with your favorite Linux tools.

### Is it vibecoded slop?

Yes and no.

I haven't read every line of code in this repo. Yet I consider SlopWorld a carefully crafted piece of software. Decide for yourself.

### So it's gonna be abandoned soon?

You never know.

But since its early versions, I have been dogfooding it hard. Haven't opened VS Code or GNOME Terminal for many weeks of active development.

### Is it stable?

It is a beta: fit for daily use, still changing between releases. Back up what you mount.

### Can I use SlopWorld for oldskool coding without AI agents?

You can, but it makes little sense.

## Agents and sandboxing

### Should I feel safe when using SlopWorld sandboxing? {#safety}

Definitely not!

Consider sandboxing a convenience, not a security feature. Like a nudge to agents: "please don't touch my shit".

See the [Security model](../sandbox/security.md) for limits.

### OK, I feel unsafe now, thanks...

To get some peace of mind using SlopWorld, try this:

- Hide paths that hold secrets the default lists miss, and protect important ones read-only.
- Carefully read the agent preview.
- Back up your projects and other data.

### How do I configure an agent's network access? {#host-network}

Configure network access in the agent editor. See [Network configuration](../agents/configuring-agents.md#network) for isolation and resolver behavior.

Granular access with a DNS proxy is not available yet, but it's planned.

### What are the yellow escape warnings on sandbox presets? {#escapes}

Read those warnings carefully before enabling a preset for an agent!

They identify host capabilities granted by a preset outside the sandbox. See
[Sandbox presets](../sandbox/sandbox-presets.md).

For example, the "systemd" preset gives agents access to the filesystem outside the sandbox via "systemd-run".

### What agents and shells are supported? {#new-cli}

You can use any tools you like with SlopWorld.

"Supported" status means the tool was somewhat tested by me, has an app/sandbox preset with defaults, and probably has some other integrations.

You can add or override app or sandbox presets from Settings or put TOML definitions directly in SlopWorld's config directory.
See [Configuring agents](../agents/configuring-agents.md).

### What happens when I restart an agent or the daemon? {#restart}

Restarting the daemon preserves running tmux sessions. Closing the client also
leaves them running; see [On exit](../customization/settings.md#on-exit).
Rebooting the host or restarting/replacing the sidecar ends them.

See [Session lifecycle](../agents/session-lifecycle.md) for restart behavior and
what survives closing the client or restarting the daemon.

### What does Reset private state do? {#reset-storage}

See [Session lifecycle](../agents/session-lifecycle.md#private-state-and-recovery) for
what is reset and [Backup and recovery](../maintenance/backup-and-recovery.md) for recovery steps.

### Can agents communicate with each other? {#agent-communication}

Yes. Agents can use task mailboxes and access each other's terminals when permitted. See
[Agent collaboration](../agents/agent-collaboration.md).

## Interface

<a id="how-to-send-f-key-or-alt-combo-to-the-terminal-process-bypassing-slopworld-shortcuts"></a>

### How do I pass function keys or Alt combinations to the terminal? {#f-keys}

Hold Shift to forward a reserved shortcut without Shift: Shift+F1 sends F1, and
Alt+Shift+A sends Alt+A. Sending the shifted versions of those reserved shortcuts
is not supported.
See [Keyboard shortcuts](../reference/keyboard-shortcuts.md).

### How do I copy text from the terminal? {#copy}

You can use the standard Ctrl+Shift+C/V shortcuts or the context menu.

Ctrl+C copies selected text; without a selection, it interrupts the process.
Ctrl+V pastes.

See [Keyboard shortcuts](../reference/keyboard-shortcuts.md).

### I have created an agent template, but agents can't spawn it as a worker

Open **Edit agent > Permissions**, enable **Allow spawning workers**, and
choose which templates it may use. Delegation is disabled by default. These choices
can also be saved in an agent template.

## Fun

### SlopWorld has an internet radio feature, but I don't see any stations in the Jukebox

I would love to include presets for cool stations. But many of them explicitly ask not to include stream URLs in games, on websites, etc.

You gotta add them manually from "Settings > Audio" or by putting TOML in `~/.config/slopworld/jukebox`.

I can recommend my favorite eclectic stations for a good coding sesh:

- Radio Paradise
- WeFunk Radio
- WFMU Freeform Radio
- Kiosk Radio
- dublab
- NTS Radio 1
- KEXP

Find stream URLs and add them to SlopWorld. Then find a donation link on each station's website and do the right thing.

### How was the soundtrack made?

100% human shit by Terry Fail (that's also me).

- [Strudel](https://strudel.cc/) for livecoding
- [Bitwig Studio](https://www.bitwig.com/overview/) for mastering

Both are awesome software I recommend.

I plan to open-source my soundtrack's Strudel code one day.

By the way, I maintain a [Strudel fork](https://codeberg.org/droserasprout/strudel) with UI/UX fixes and advanced exporting capabilities; check this out.

## Misc

### What about the privacy policy?

SlopWorld does not send telemetry data to anyone and never will.

SlopWorld uses network access for these features, directly or indirectly:

- Polling provider APIs for usage
- Internet radio
- Online recognition via songrec
- Spotify via ncspot

I am considering adding a button to show a simple feedback form that sends one plaintext POST with your message to my server.
