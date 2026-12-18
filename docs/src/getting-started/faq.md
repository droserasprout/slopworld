# FAQ

## General

### Serious project or toy?

Very serious: a light, complete IDE you extend with your Linux tools.

### Is it vibecoded slop?

Yes and no. I haven't read every line, yet I consider it carefully crafted.

### Gonna be abandoned soon?

You never know. I dogfood it; VS Code and GNOME Terminal have sat unopened for weeks.

### Is it stable?

A beta: fit for daily use, still changing. Back up what you mount.

### Can I code oldskool, without agents?

You can, but it makes little sense.

## Agents and sandboxing

### Is the sandbox safe? {#safety}

Definitely not! It is a convenience, not a security feature: a nudge to agents, "please
don't touch my shit". See the [Security model](../sandbox/security.md).

### OK, I feel unsafe now, thanks...

Hide secrets the defaults miss, mount important paths read-only, read the agent preview,
keep backups.

### How do I set an agent's network access? {#host-network}

In the agent editor: [Network configuration](../agents/configuring-agents.md#network).
Granular access through a DNS proxy is planned.

### What are the escape warnings on sandbox presets? {#escapes}

Read them: they name what a preset lets an agent do outside the sandbox, such as starting
host programs through `systemd --user`. See [Sandbox presets](../sandbox/sandbox-presets.md).

### What agents and shells are supported? {#new-cli}

Any. "Supported" means somewhat tested, with a preset shipped. Add your own in Settings or
as TOML; see [Configuring agents](../agents/configuring-agents.md).

### What survives a restart? {#restart}

Sessions survive a daemon restart, not a host reboot or sidecar restart. See
[Session lifecycle](../agents/session-lifecycle.md).

### Can agents communicate with each other? {#agent-communication}

Yes: task mailboxes and, if permitted, each other's terminals. See
[Agent collaboration](../agents/agent-collaboration.md).

### Why can't my agent spawn a worker from my template?

Delegation is off by default: enable **Allow spawning workers** and pick templates in
**Edit agent > Permissions** (or in the template).

## Interface

<a id="how-to-send-f-key-or-alt-combo-to-the-terminal-process-bypassing-slopworld-shortcuts"></a>

### How do I send F-keys or Alt combos to the terminal? {#f-keys}

Add Shift: Shift+F1 sends F1, Alt+Shift+A sends Alt+A. The shifted combos themselves
cannot be sent. See [Keyboard shortcuts](../reference/keyboard-shortcuts.md).

### How do I copy text from the terminal? {#copy}

Ctrl+Shift+C or the context menu. Ctrl+C copies a selection, else interrupts.

## Fun

### Why are there no radio stations?

Many stations ask apps not to ship their stream URLs. Add them in **Settings > Audio** or as
TOML in `~/.config/slopworld/jukebox`. My picks: Radio Paradise, WeFunk Radio, WFMU Freeform,
Kiosk Radio, dublab, NTS Radio 1, KEXP. Then donate to them.

### How was the soundtrack made?

100% human shit by Terry Fail (also me): livecoded in [Strudel](https://strudel.cc/),
mastered in [Bitwig Studio](https://www.bitwig.com/overview/). The code may be open-sourced
one day. My [Strudel fork](https://codeberg.org/droserasprout/strudel) has UI/UX and export fixes.

## Misc

### Privacy policy?

No telemetry, ever. The network is used for provider usage polling, radio, songrec and
Spotify. A plaintext feedback form posting to my server may come.
