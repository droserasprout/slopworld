# Usage

SlopWorld can poll Claude and Codex subscription limits.

## Credentials

Usage is read with the login of the app's `default` profile (**Settings > Storage**),
re-read each poll, or with this computer's own login when that profile has none:

| Provider | Login |
| --- | --- |
| Anthropic | `.claude/.credentials.json` in the profile, else `~/.claude/.credentials.json` |
| OpenAI / Codex | `.codex/auth.json` in the profile, else `~/.codex/auth.json` |

`claude_credentials` and `openai_credentials` under `[daemon]` in the settings file
override the path. Polling only reads the login; it never refreshes or writes it.

## Usage polling

Open **Settings > Integrations > Usage** to choose which quota windows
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
