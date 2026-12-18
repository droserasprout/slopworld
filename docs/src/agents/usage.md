# Usage

## Credentials

Usage is polled for every account a Claude Code or Codex profile is logged in to
(**Settings > Storage**), re-reading the login each poll and never writing it.
Profiles on one account share a reading. The first account (the `default` profile's,
if logged in) gets the plain rows; others get rows labelled with their profile names.
The host's own `~/.claude` and `~/.codex` are never read. `claude_credentials` and
`openai_credentials` under `[daemon]` pin one login file instead.

## Usage polling

**Settings > Integrations > Usage** lists the quota windows: Claude session, weekly
and extra usage; Codex account windows (free plans may show only weekly). Polling is
off for every window, including ones found later. A blank interval uses the global
120 seconds, within provider minimums. The daemon polls only while a client is
connected. Row names and icons are per device.

The top-bar readout (**Settings > Appearance > Workspace > Show provider usage in the
top bar**, on by default) shows polled rows with credentials; hiding it does not stop
polling.

Agents read the last reading, without polling, with `slopctl usage` or
`GET /api/usage`; see [slopctl](../reference/slopctl.md#workers-and-templates).
