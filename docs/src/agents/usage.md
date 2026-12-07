# Usage

SlopWorld can poll provider quotas and balances.

## Credentials

Set credential paths in **Settings > Integrations > Credentials**. These are files
on the daemon host.

| Provider | Credential |
| --- | --- |
| Anthropic | `~/.claude/.credentials.json`, re-read each poll |
| OpenAI / Codex | `~/.codex/auth.json` |
| OpenRouter | Configured key file, or the daemon's `OPENROUTER_API_KEY` when the path is blank |

These settings do not control sandbox credential mounts. CLI presets can
separately share credential files with agents; enabling polling does not make
those mounts read-only. The OpenRouter key file is not automatically shared with
agents, though the Pi preset forwards `OPENROUTER_API_KEY` when set.

## Usage polling

Open **Settings > Integrations > Usage** to choose which quota windows and balances
to poll. Each row has a poll toggle and an optional interval; leave the interval
blank to use the global value, which defaults to 120 seconds. Provider minimum
intervals still apply. The daemon polls only while a client is connected.
Polling starts disabled for every row. You can also change
the row's name and icon. Claude and OpenAI rows wear their provider's mark until you
pick another icon.

**Settings > Appearance > Workspace > Show provider usage in the top bar** starts
enabled. A row appears only while polling is enabled and its provider has
credentials. Turning that setting off hides the readout without stopping polling. Optional windows discovered
during a poll become available in Usage settings but start with polling disabled.

| Provider | Available usage | Default |
| --- | --- | --- |
| Anthropic | Session and weekly windows, Claude extra usage | Disabled |
| OpenAI / Codex | Account windows; free plans may expose only weekly usage | Disabled |
| OpenRouter | Balance | Disabled; enable `openrouter_balance` |
