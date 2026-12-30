# Settings file

`<CONFIG>/config.toml` holds the settings of the daemon's machine. The daemon creates it on
its first start, and a key that is not in it has its default. Projects, agents and other
records are stored elsewhere; see [Paths and files](paths.md).

Edit them in **Settings**, where **General > Configuration** shows the whole file, or with
[`slopctl config set KEY VALUE`](slopctl.md#configuration). Changes apply at once, except
`daemon.bind`, which needs a daemon restart.

The daemon reads the file only when it starts, so stop it before you edit the file by hand.
Edits made while it runs stay in the file and wait for the next start, even if you change
another setting meanwhile. Saving the whole file from **Settings** applies them at once,
except a new token that you leave hidden.

## `[daemon]`

| Key | Default | Settings page | Description |
| --- | --- | --- | --- |
| `bind` | `127.0.0.1:7717` | General > Configuration | HTTP listener; see [Remote connection](../installation/remote.md) before changing it. |
| `token` | generated with the file | General > Configuration | Root API token, nonblank, read back redacted. Rotate it with `slopctl config set daemon.token -`. |
| `usage_poll_secs` | `120` | Integrations > Usage | Usage poll interval in seconds, at least each provider's minimum. |
| `usage_items.<key>.poll` | `false` | Integrations > Usage | Poll and show this window, such as `claude_session`, `claude_week` or `openai_session`. |
| `usage_items.<key>.interval_secs` | `usage_poll_secs` | Integrations > Usage | Interval for this window, in seconds. |
| `claude_credentials` | empty | none | Claude login file usage reads; empty reads every logged-in profile. See [Usage](../agents/usage.md#credentials). |
| `openai_credentials` | empty | none | Codex login file, like `claude_credentials`. |
| `audio_output.backend` | `auto` | Audio | Radio output on the daemon host: `auto`, `pulse` or `default`. |
| `audio_output.device` | empty | Audio | Output device; empty follows the backend. |
| `instructions.<rule>.enabled` | `true` | Agents > Instructions | Include the rule in the [agent briefing](slopctl.md#agent-briefing). |
| `instructions.<rule>.text` | empty | Agents > Instructions | The rule's text, up to 1,200 characters (`finishing`: 500); empty uses the built-in text. |
| `workers.max_running` | `0` (no limit) | Agents > Workers | Most busy workers across the daemon; further spawns queue. See [Workers](slopctl.md#workers-and-templates). |
| `notifications.<event>.in_app` | `true` | Agents > Notifications | Toast in the workspace. |
| `notifications.<event>.os` | `true` | Agents > Notifications | System notification on the most recently focused client. |
| `notifications.min_work_secs` | `30` | Agents > Notifications | Seconds a turn must last to notify when it ends. |

Rules: `worktrees`, `delegation`, `board`, `finishing`, `asking`. See
[Instructions](../customization/settings.md#instructions).

Events: `turn_ended` (turn finished), `needs_input` (terminal bell), `session_died`
(exit without a stop request), `task_done` and `task_failed` (a task you sent ended),
`decision` (a new decision waits in the Inbox), `flow_notice` (a flow's `notify.host`),
`flow_failed` (a flow's run failed).
Both channels off silences the event. See [Notifications](../agents/notifications.md).

## `[defaults]`

| Key | Default | Settings page | Description |
| --- | --- | --- | --- |
| `agent` | `claude` | Commands > Defaults | Command preset when an agent names none. |
| `agent_shell` | `bash` | Commands > Defaults | Shell agents advertise to tools that run sandbox commands. |
| `shell` | `bash` | Commands > Defaults | Shell preset for shell errands. |
| `allow.<switch>` | `false` | Sandbox | Sandbox switch for all agents; each can override it. |

The switches are `ssh`, `gpg`, `forges`, `cloud`, `secrets`, `browsers`, `startup`,
`containers`, `desktop`, `x11`, `wayland`, `audio`, `devices` and `slopworld`. See [Sandbox
presets](../sandbox/sandbox-presets.md).

## Example

```toml
[daemon.usage_items.claude_session]
poll = true

[defaults.allow]
ssh = true
```
