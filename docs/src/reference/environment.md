# Environment variables

A variable takes effect when its process starts. For the systemd service, set it in the
service's environment and restart the service. Command-line options win over variables.

The defaults here are for an installed daemon, not a sidecar. `<CONFIG>`, `<DATA>` and
`<CACHE>` are explained in [Paths and files](paths.md), and the variables of build recipes
in [Build from source](../development/build.md).

## Daemon and slopctl

| Variable | Default | Effect |
| --- | --- | --- |
| `SLOPD_CONFIG_ROOT` | XDG config directory | Root for settings, catalogs and endpoint descriptors.[^paths] |
| `SLOPD_DATA` | XDG data directory | Root for workspace state and jukebox likes.[^paths] |
| `SLOPD_CACHE` | XDG cache directory | Cache root.[^paths] |
| `SLOPD_ENDPOINT` | `<CONFIG>/endpoints/local.toml` | Descriptor path.[^connection] |

## Daemon

| Variable | Default | Effect |
| --- | --- | --- |
| `SLOPD_LOG` | `slopd=info` | Tracing filter, such as `slopd=debug`. |
| `SLOPD_TMUX_SOCKET` | `slopworld` | Private tmux socket name. |
| `SLOPD_WEB_DIR` | Embedded bundle | Directory of the browser client to serve. |
| `SLOPD_WEB_URL` | None | HTTPS URL of the client behind a reverse proxy, on a host name of its own, such as `https://slopworld.example.org/`. Browsers from its origin may pair; `slopctl web pair` links under it. See [Browser access](../installation/remote.md#browser-access). |
| `SLOPD_USAGE_URL` | `https://api.anthropic.com/api/oauth/usage` | Anthropic usage endpoint. |
| `SLOPD_OPENAI_USAGE_URL` | `https://chatgpt.com/backend-api/wham/usage` | OpenAI usage endpoint. |
| `SLOPD_RUNTIME` | Unset | The sidecar image sets `sidecar`; do not set it. Any other value stops the daemon. |
| `SLOPWORLD_DEBUG` | Off | `1` or `true` (any case): performance and terminal-latency instrumentation. |

## slopctl

| Variable | Default | Effect |
| --- | --- | --- |
| `SLOPD_URL` | Descriptor URL | Daemon URL; requires `SLOPD_TOKEN`.[^connection] |
| `SLOPD_TOKEN` | Descriptor token | Root or scoped token for `SLOPD_URL`.[^connection] |
| `SLOPWORLD_SESSION` | `host` | Caller identity, set for agents and host shells. |
| `SLOPWORLD_PROJECT` | Set by daemon | Default `--project` for agents and host shells. |
| `SLOPWORLD_TASK_ID` | Set for workers | Launch task; see [Task commands](slopctl.md#task-commands). |
| `SLOPWORLD_DAEMON_UNIT` | `slopd.service` | Systemd user unit `slopctl logs` reads. |
| `SLOPD_CONTAINER` | `slopd` | Sidecar container for `slopctl --sidecar logs` and compose. |

## Desktop app

| Variable | Default | Effect |
| --- | --- | --- |
| `SLOPWORLD_ENDPOINT` | The descriptor `slopctl` uses | Descriptor of the daemon the app connects to. |

The app also follows `SLOPD_ENDPOINT` and `SLOPD_CONFIG_ROOT`, but not `SLOPD_URL`.

The sidecar's `.env` file has variables of its own. See [Sidecar
mode](../installation/sidecar.md#settings).

[^paths]: Use absolute paths, and the same directories for every process of one
installation. The sidecar's compose file mounts the default ones.

[^connection]: `--endpoint NAME` overrides the environment for one command. Otherwise
`SLOPD_URL` and `SLOPD_TOKEN`, set together, decide which daemon `slopctl` talks to. They do
not change where the daemon listens, and `slopctl --sidecar` refuses `SLOPD_URL`. Agents get
both from the daemon; see [Agent
collaboration](../agents/agent-collaboration.md#credentials-and-connectivity).

The daemon's `PATH` decides which tools it finds. To open desktop applications and play
audio, it uses `DISPLAY`, `WAYLAND_DISPLAY`, `XDG_RUNTIME_DIR`, `DBUS_SESSION_BUS_ADDRESS`
and `PULSE_SERVER` of your login session.

Agents inherit the daemon's environment, except what presets hide. They also get terminal
settings and the `SHELL` you configured. See [Sandbox
environment](../sandbox/sandbox-presets.md#environment).
