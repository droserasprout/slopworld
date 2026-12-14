# Settings file

`<CONFIG>/config.toml` holds the daemon's machine settings in two tables, `[daemon]`
and `[defaults]`. The daemon seeds it on first run. Projects, agents and other
workspace records live in their own files; see [Paths and files](paths.md).

Change a setting with **Settings**, with `slopctl config set KEY VALUE` (see
[Configuration](slopctl.md#configuration)), or with **Settings > General >
Configuration**, which edits the whole file. Each key below is the dotted path
`slopctl config` takes; map keys with dots in them escape a dot as `~1`. To edit the
file by hand, stop the daemon first: it reads the file at startup. Saved changes
apply at once, except `daemon.bind`, which needs a daemon restart.

An absent key takes its default.

## `[daemon]`

| Key | Type | Default | Settings page | Description |
| --- | --- | --- | --- | --- |
| `bind` | string | `127.0.0.1:7717` | General > Configuration | HTTP listener address. Restart the daemon to apply. See [Linux installation](../installation/linux.md) before binding to another address. |
| `token` | string | generated on first run | General > Configuration | Root API token; must not be blank. Reads return it redacted. Set it with `slopctl config set daemon.token -`. A change takes effect at once and invalidates the old token. |
| `usage_poll_secs` | integer, seconds | `120` | Integrations > Usage | Global usage polling interval. Each provider's minimum interval still applies. |
| `usage_items.<key>.poll` | boolean | `false` | Integrations > Usage | Poll and show this usage window. Keys name a window, such as `claude_session`, `claude_week` or `openai_session`. |
| `usage_items.<key>.interval_secs` | integer, seconds | unset | Integrations > Usage | Polling interval for this window; unset uses `usage_poll_secs`. |
| `claude_credentials` | path | empty | none | Pin the Claude login file usage reads. Empty reads every logged-in profile's login. See [Usage](../agents/usage.md#credentials). |
| `openai_credentials` | path | empty | none | Pin the Codex login file usage reads, like `claude_credentials`. |
| `audio_output.backend` | `auto`, `pulse` or `default` | `auto` | Audio | Audio system for radio output on the daemon host: `auto`, PulseAudio, or the system default. |
| `audio_output.device` | string | empty | Audio | Output device; empty follows the backend's own choice. |
| `instructions.worker_prompt` | string | built-in prompt | Agents > Workers | Prompt submitted to a newly spawned task worker. |
| `workers.max_running` | integer | `0` | Agents > Workers | Most busy workers across the daemon; `0` means no limit. Further spawns queue. See [Workers](slopctl.md#workers-and-templates). |
| `notifications.<event>.in_app` | boolean | `true` | Agents > Notifications | Show the event as a toast in the workspace. |
| `notifications.<event>.os` | boolean | `true` | Agents > Notifications | Show the event as a system notification on the most recently focused client. |
| `notifications.min_work_secs` | integer, seconds | `30` | Agents > Notifications | A finished turn shorter than this does not notify. |

Notification events are `turn_ended` (an agent finished a turn), `needs_input` (an
agent rang the terminal bell), `session_died` (an agent exited without a stop
request), `task_done` and `task_failed` (a task you sent ended). With both channels
off, the event does not notify. See [Notifications](../agents/notifications.md).

## `[defaults]`

| Key | Type | Default | Settings page | Description |
| --- | --- | --- | --- | --- |
| `agent` | string | `claude` | Commands > Defaults | Command preset for agents that name none. |
| `agent_shell` | string | `bash` | Commands > Defaults | Shell agents advertise to tools that run commands in the sandbox. |
| `shell` | string | `bash` | Commands > Defaults | Shell preset for shell errands. |
| `allow.<switch>` | boolean | `false` | Sandbox | Sandbox switch for every agent; an agent can override it. An absent switch is off. |

Switches are `ssh`, `gpg`, `forges`, `cloud`, `secrets`, `browsers`, `startup`,
`containers`, `desktop`, `x11`, `wayland`, `audio`, `devices` and `slopworld`. See
[Sandbox presets](../sandbox/sandbox-presets.md) for what each one opens.

## Example

```toml
[daemon]
bind = "127.0.0.1:7717"
token = "..."
usage_poll_secs = 300

[daemon.usage_items.claude_session]
poll = true

[daemon.workers]
max_running = 4

[daemon.notifications.turn_ended]
os = false

[defaults]
agent = "codex"

[defaults.allow]
ssh = true
```
