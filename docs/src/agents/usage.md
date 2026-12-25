# Usage

SlopWorld can show how much of your Claude and Codex quota is left. It is off until you
choose what to show.

<a id="usage-polling"></a>

## Turn it on

Open **Settings > Integrations > Usage** and enable the quotas you want to see: for Claude
the session, weekly and extra usage, and for Codex the account's windows. Free Codex plans
may show only a weekly one.

They appear in the top bar. **Settings > Appearance > Workspace > Show provider usage in the
top bar** hides them there but does not stop the polling. Names and icons can differ on each
of your devices.

SlopWorld asks the provider every 120 seconds, unless you set another interval, and only
while a client is connected. Providers have a minimum interval.

Agents can read the last known numbers with `slopctl usage`; see
[slopctl](../reference/slopctl.md#workers-and-templates).

<a id="credentials"></a>

## Which accounts it reads

It covers every account that a Claude Code or Codex
[profile](../sandbox/sandbox-presets.md#agent-configuration) is logged in to. Profiles with
the same account share one reading. The first account has plain names, and the others are
labelled with their profile.

The daemon reads the login from the profile at every poll and never changes it. It does not
read your own `~/.claude` or `~/.codex`. To use one particular login file, set
`claude_credentials` or `openai_credentials` under `[daemon]` in the [settings
file](../reference/config.md).
