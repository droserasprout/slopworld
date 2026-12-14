# Environment variables

Set variables before starting the process that reads them. For a systemd-managed
daemon, set them in the service environment and restart it.

Defaults below apply without `--sidecar` unless noted. `<CONFIG>`, `<DATA>`, and `<CACHE>`
are the application roots described in [Paths and files](paths.md). Command-line
options take precedence where available. Build recipe settings belong to
[Build from source](../development/build.md).

| Variable | Read by | Default | Effect |
| --- | --- | --- | --- |
| `SLOPD_CACHE` | Daemon, CLI | XDG cache directory | Application cache root.[^paths] |
| `SLOPD_CONTAINER` | `slopctl --sidecar logs`, compose | `slopd` | Sidecar container name. |
| `SLOPD_CONFIG_ROOT` | Daemon, CLI | XDG config directory | Configuration root for settings, catalogs, and endpoint discovery.[^paths] |
| `SLOPD_DATA` | Daemon, CLI | XDG data directory | Data root for workspace state, and jukebox likes.[^paths] |
| `SLOPD_ENDPOINT` | Daemon, `slopctl` | `<CONFIG>/endpoints/local.toml` | Explicit descriptor path; clients default to `endpoints/local.toml`.[^connection] |
| `SLOPD_LOG` | Daemon | `slopd=info` | Tracing filter; use `slopd=debug` for more detail. |
| `SLOPD_OPENAI_USAGE_URL` | Daemon | `https://chatgpt.com/backend-api/wham/usage` | OpenAI usage endpoint. |
| `SLOPD_RUNTIME` | Daemon | Unset | Set to `sidecar` by the sidecar image; do not set it yourself. Any other value makes the daemon refuse to start. |
| `SLOPD_TMUX_SOCKET` | Daemon | `slopworld` | Private tmux socket name. |
| `SLOPD_TOKEN` | `slopctl` | Descriptor token | Root or scoped token paired with `SLOPD_URL`.[^connection] |
| `SLOPD_URL` | `slopctl` | Descriptor URL | Daemon URL override; requires `SLOPD_TOKEN`.[^connection] |
| `SLOPD_USAGE_URL` | Daemon | `https://api.anthropic.com/api/oauth/usage` | Anthropic usage endpoint. |
| `SLOPD_WEB_DIR` | Daemon | Embedded bundle | Serve the browser client from this directory instead of the bundle built into the daemon. |
| `SLOPD_WEB_URL` | Daemon | None | Public HTTPS URL of the browser client behind a reverse proxy, such as `https://slopworld.example.org/`. Browsers from its origin may pair, and `slopctl web pair` prints links under it. Give SlopWorld a host name of its own: every page on that origin, whatever its path, can read the pairing proof and act as a paired browser. See [Browser access](../installation/linux.md#browser-access). |
| `SLOPWORLD_DAEMON_UNIT` | `slopctl logs` | `slopd.service` | Systemd user unit to read. |
| `SLOPWORLD_DEBUG` | Daemon | Disabled | Enables performance and terminal-latency instrumentation with `1` or `true` (case-insensitive). |
| `SLOPWORLD_PROJECT` | Session commands | Set by daemon | Project name supplied to agent and host-shell processes; the default for `slopctl --project` options. |
| `SLOPWORLD_SESSION` | `slopctl` | `host` | Caller identity; supplied by the daemon to agent and host-shell processes. |
| `SLOPWORLD_TASK_ID` | `slopctl` | Set for workers | The launch task. Task commands without an ID use it only when no other task is open; see [slopctl](slopctl.md). |

The sidecar's `.env` file has its own variables, such as `PUID`, `PGID`, `SLOPD_PORT`, `SLOPD_MEMORY`,
`SLOPD_CPUS`, `SLOPD_PIDS_LIMIT` and `SLOPD_VERSION`; see
[Sidecar mode](../installation/sidecar.md#lifecycle).

[^paths]: Use absolute paths and the same roots for processes sharing an installation.
    The sidecar's compose file mounts the default roots; see
    [Sidecar mode](../installation/sidecar.md).

[^connection]: The daemon publishes the local descriptor; `slopctl endpoint add` stores
    named endpoints without changing the default `local` endpoint. `--endpoint NAME` overrides environment
    connection settings for one client invocation. Otherwise, `SLOPD_URL` and
    `SLOPD_TOKEN` override the CLI connection together; they do not configure the
    daemon listener, and `slopctl --sidecar` refuses them. Workers receive a scoped URL/token pair automatically.
    See [Agent collaboration](../agents/agent-collaboration.md).

`XDG_CONFIG_HOME`, `XDG_DATA_HOME`, and `XDG_CACHE_HOME` supply directory defaults.
The daemon's `PATH` determines which tools it can find. Desktop and audio
integrations use the host session environment, including `DISPLAY`,
`WAYLAND_DISPLAY`, `XDG_RUNTIME_DIR`, `DBUS_SESSION_BUS_ADDRESS`, and `PULSE_SERVER`.

Sandboxed agents inherit the daemon's environment, minus credential and socket
variables the default presets hide. The daemon supplies terminal settings and the
configured agent `SHELL`. See [Sandbox environment](../sandbox/sandbox-presets.md#environment)
for hiding variables with preset `hide_env`, re-exposing them with `env` and setting
values with `setenv`.
