# Usage

SlopWorld can poll Claude and Codex subscription limits.

## Credentials

Usage is read for every account a Claude Code or Codex profile is logged in to
(**Settings > Storage**), re-reading the login each poll. Profiles on the same account
(Claude's account UUID, Codex's account ID) share one reading. The first account,
the `default` profile's when it is logged in, keeps the usual rows; each further
account adds its own rows, labelled with its profile names.

With no profile logged in, a provider has no usage rows: this computer's own
`~/.claude` and `~/.codex` logins are never read, as agents never use them.
`claude_credentials` and `openai_credentials` under `[daemon]` in the settings file
pin one login file instead. Polling only reads logins; it never refreshes or writes them.

## Usage polling

Open **Settings > Integrations > Usage** to choose which quota windows to poll. Polling
starts disabled for every window, including optional windows discovered during a poll.
Each row has a poll toggle and an optional interval; a blank interval uses the global
value, 120 seconds by default, and provider minimum intervals still apply. Polling
settings apply to every account. The daemon polls only while a client is connected.
Row names and icons are set per device; Claude and OpenAI rows wear their provider's
mark until you pick another icon.

| Provider | Available usage |
| --- | --- |
| Anthropic | Session and weekly windows, Claude extra usage |
| OpenAI / Codex | Account windows; free plans may expose only weekly usage |

**Settings > Appearance > Workspace > Show provider usage in the top bar** is on by
default. A row appears in the readout only while polling is enabled and its provider
has credentials. Turning the setting off hides the readout without stopping polling.

## Quota for agents

Agents read the same quota with `slopctl usage` (or `GET /api/usage` with their own
token): each enabled window with the share used, its reset time and the reading's age.
It shows the last reading and does not poll, so with no client connected the figures
can be old; check the age. See [slopctl](../reference/slopctl.md#workers-and-templates).
