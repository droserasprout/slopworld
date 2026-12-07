# Usage

SlopWorld can poll Claude and Codex subscription limits.

## Credentials

Usage is read for every account a Claude Code or Codex profile is logged in to
(**Settings > Storage**), re-reading the login each poll. Profiles on the same account
(Claude's account UUID, Codex's account ID) share one reading. The first account,
the `default` profile's when it is logged in, keeps the usual rows; each further
account adds its own rows, labelled with its profile names. Polling settings apply
to every account.

With no profile logged in, a provider has no usage rows: this computer's own
`~/.claude` and `~/.codex` logins are never read, as agents never use them.
`claude_credentials` and `openai_credentials` under `[daemon]` in the settings file
pin one login file instead. Polling only reads logins; it never refreshes or writes them.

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
