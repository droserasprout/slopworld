# Build from source

Most people should [install the packages](../installation/linux.md) or run the
[container](../installation/sidecar.md). Build from source to change SlopWorld or to run it
on a distribution without packages.

## Prerequisites

- Rust through rustup, in the version pinned in `rust-toolchain.toml`.
- A C compiler, the libc headers and `make`. On Debian and Ubuntu, that is
  `build-essential`.
- `lld`, which links the daemon on x86_64.
- pkg-config and the ALSA and D-Bus headers. On Debian and Ubuntu:
  `pkg-config libasound2-dev libdbus-1-dev`. On Fedora:
  `pkgconf-pkg-config alsa-lib-devel dbus-devel`. On Arch: `pkgconf alsa-lib dbus`.
- Node.js and npm.
- `protoc` 36.1. If your distribution does not have it, put the `bin` directory of the
  [v36.1 release](https://github.com/protocolbuffers/protobuf/releases/tag/v36.1) on your
  `PATH`.
- just 1.58 or later. `cargo install just --locked` works.
- Python 3.12 or later, and uv.
- tmux 3.7 or later. CI and the sidecar use the one from Debian Forky.
- Fontconfig (`libfontconfig.so.1`) and at least one font, for terminal font fallback.
- For the book and for releases, [mdBook](contributing.md#documentation).

## Build and install

Install the [runtime dependencies](../installation/linux.md#requirements) first. Then build
and install the daemon, which contains the browser client, `slopctl` and the systemd user
service:

```sh
git clone https://github.com/droserasprout/slopworld.git
cd slopworld
just tools-check-requirements
just client-install
just BUILD=release install
```

The service is now running, and you can [open the
client](../installation/linux.md#open-the-client). If you switch to packages later, run
`just uninstall` first, because files installed from source take precedence over them.

These recipes build single parts:

| Command | Builds |
| --- | --- |
| `just build` or `just daemon-build` | Daemon and CLI |
| `just client-build` | Client bundle in `web/dist` |
| `just client-bundle DIR` | Client bundle in an emptied `DIR`, for `SLOPWORLD_DIST` |
| `just client-tauri` | Desktop app binary and Tauri's deb and rpm bundles |
| `just client-package` | Desktop app packages in `dist/client` (run on Debian 13) |
| `just docker-image` | Sidecar image `slopworld:local` (`CONTAINER`, default `podman`) |

### Debug and release builds

Recipes make a debug build unless you set `BUILD=release`. The two find the browser client
in different places:

- A debug `slopd` serves `web/dist` from disk. Run `just client-build` first, or the page is
  a 404.
- A release `slopd` has the client embedded. It takes the bundle from `SLOPWORLD_DIST` and
  fails if there is no `index.html` in it. Without `SLOPWORLD_DIST` it takes `web/dist`, and
  warns if that is out of date.
- `just BUILD=release install` builds a fresh bundle in `target/release/web` and embeds it,
  unless `SLOPWORLD_DIST` is set.

Run `just client-install` once before you build the client.

`just clean` removes build and coverage output.

## Checks

| Command | Purpose |
| --- | --- |
| `just format` | Format Rust, Python and TypeScript, desktop shell included. |
| `just lint` | Clippy, Ruff, strict mypy, and client checks (Biome, ESLint, Knip). |
| `just test` | Unit tests, benchmark helpers included. Needs `tmux`. |
| `just ci` | CI unit checks, with Rust coverage and generated-file validation. |

`just lint` and `just test` skip the desktop shell. To check one component, run its own
recipe:

| Scope | Format | Lint | Test |
| --- | --- | --- | --- |
| Daemon | `daemon-format` | `daemon-lint` | `daemon-test` |
| Client | `client-format` | `client-lint` | `client-test` |
| Desktop shell | `desktop-format` | `desktop-lint` | `desktop-test` |
| Python tools and container entrypoint | `tools-format` | `tools-lint` | `tools-test` |

Arguments at the end go to the test runner, as in
`just tools-test tools/recipes -k failure`. Recipes without arguments can be combined, as in
`just format lint`. For the book, see [Contributing](contributing.md#documentation).

### Coverage

`just ci` and the coverage recipes need `cargo install cargo-llvm-cov --locked`. It uses
`llvm-tools-preview` from the pinned toolchain. If you use your system's Rust, set
`LLVM_COV` and `LLVM_PROFDATA`.

`just coverage` writes reports to `coverage/`, and `just coverage-summary` summarizes them.
`just tools-coverage` and `just daemon-coverage` cover one component. Daemon coverage
deletes the workspace's build artifacts and profile data, but not compiled dependencies.

<a id="dependency-maintenance"></a>
<a id="benchmarks"></a>
<a id="more-workflows"></a>
<a id="rolling-github-release"></a>
<a id="requirements"></a>
<a id="build-packages"></a>
<a id="package-contents-and-versions"></a>
<a id="publish"></a>
<a id="debian-packages"></a>

## Related guides

- [Packaging and releases](releases.md): [Arch](releases.md#arch-packages),
  [Debian/Ubuntu](releases.md#debian-packages) and [Fedora](releases.md#fedora-packages) packages.
