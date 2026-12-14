# Linux

For a local installation, run the daemon on the same machine as the client.
For a [remote connection](#remote-connection), install each component on the machine that runs it.
To run the daemon in Docker, see [Sidecar mode](sidecar.md).

## Requirements

- **Native daemon:** x86_64 or ARM64 Linux (Arch: x86_64 only) with systemd user services and scopes. The package manager installs Bubblewrap, passt, ripgrep, Git, and tmux 3.7 or newer. A dedicated daemon host can run headless.

## Interactive installer

Run the installer from your terminal:

```sh
curl -fsSL https://slopworld.space/install.py | python3 -
```

Alternatively, download [install.py](https://slopworld.space/install.py) or the
installer from the [latest release](https://github.com/droserasprout/slopworld/releases/latest), then run:

```sh
python3 install.py
```

The installer requires Python 3.10 or newer, with no additional Python packages.
If Python is missing, install `python3` with apt or dnf, or `python` with pacman.
It selects Debian/Ubuntu, Fedora, or Arch packages using the distribution identity
and ancestry, including derivatives such as CachyOS. For unrecognized distributions,
it detects apt, dnf, or pacman; ambiguous detection stops with an error. Package
library requirements and distribution-specific prerequisites below still apply.

Use Up/Down to move between component checkboxes and Space to toggle them.
Press Enter to apply changes, or Q/Esc to cancel. If terminal controls are
unavailable, the installer falls back to numbered toggles.
Installed components are preselected and their versions are shown alongside the
target release. **Unchecking an installed component uninstalls it.** Selecting
`slopd` also selects its required `slopctl` package. Debian and Fedora packages
are built for x86_64 and ARM64; Arch packages for x86_64 only. On ARM64 Arch, use the
[container](sidecar.md).

The installer downloads the selected packages and checksums from one GitHub release
into a private directory under `/tmp`, verifies every package, and invokes the
system package manager. Run it as your normal user; it uses `sudo` for installation.
The package manager shows its transaction and resolves runtime dependencies.
Temporary downloads are removed on completion, failure, or cancellation.
Checksums detect damaged downloads; they do not independently establish provenance.
See [release verification](../development/releases.md#verify-a-download) for attestation checks.

Run it again to update selected components. Add `--version VERSION` to an
explicit `--install` command to select a specific stable release.

The installer stops with an error on macOS and Windows; see
[Remote connection](#remote-connection) to run the daemon on a Linux machine and use
the client from there. On Debian and Ubuntu, before downloading `slopd`, it checks
that apt can install tmux 3.7 or newer. If it cannot, the installer stops, prints
where to get tmux (on Debian 13, the [trixie-backports](#debian--ubuntu) commands),
and changes nothing.

### After installing slopd

When `slopd` is installed or updated, the installer sets up the daemon as your
normal user and prints each step:

1. On a first install, it runs `systemctl --user daemon-reload` and
   `systemctl --user enable --now slopd.service`, as in
   [Start the daemon](#start-the-daemon). On an update, it reloads and runs
   `systemctl --user try-restart slopd.service`, which restarts a running daemon
   on the new version and leaves a stopped or disabled one as it is.
2. If [lingering](#start-the-daemon) is off, the menu asks whether to keep the
   daemon and agents running after you log out. The default is yes when no
   graphical session is present (neither `DISPLAY` nor `WAYLAND_DISPLAY` is set).
   It runs `loginctl enable-linger`, and falls back to `sudo` when polkit refuses.
3. On a first install, it waits up to 30 seconds for the daemon to answer, then
   runs `slopctl web pair` and prints the pairing link. Open it to
   [pair your browser](#open-the-client). Next steps follow.

If a step fails, the installer prints the log commands and exits with status 1;
the installed packages stay. Running it again repeats only what is still needed.
Run as root, it installs the packages and prints the service commands to run as
your user instead.

### Without the menu

Explicit actions skip the menu and leave unmentioned components unchanged:

```sh
python3 install.py --install slopd
python3 install.py --remove slopd slopctl
```

`--install` installs or updates; selecting `slopd` also installs/updates `slopctl`.
To remove `slopctl` while `slopd` is installed, remove both. Removal preserves user
configuration and does not request dependency cleanup or purge.

Running without arguments opens the menu. Any arguments select noninteractive
mode and require `--install` or `--remove` (except `--help`). Package-manager
prompts are accepted automatically; existing configuration is retained. Sudo uses
`-n` and fails if authentication is needed, so authenticate beforehand with
`sudo -v` or run with sufficient privileges. `--no-tui` is an optional explicit
marker for this mode. Removal-only commands do not contact GitHub. Mixed commands verify and
install downloads before removing packages. These are separate transactions: if
removal fails, successful installations remain applied.

In this mode the installer does not ask about lingering; it prints the command
while lingering is off. These flags control the setup steps after installing `slopd`:

| Flag | Effect |
| --- | --- |
| `--linger` | Enable lingering without asking, using `sudo -n` if polkit refuses |
| `--no-linger` | Leave lingering unchanged and print nothing about it |
| `--no-service` | Skip `daemon-reload`, starting and restarting the service |
| `--no-pair` | Do not print a pairing link |
| `--no-tmux-check` | Skip the Debian/Ubuntu tmux 3.7 check |

For example, on a headless server:

```sh
sudo -v
python3 install.py --install slopd --linger
```

## Get binaries

Install a Linux binary package from the
[release downloads](https://github.com/droserasprout/slopworld/releases).

| Package | Contents | Install on |
| --- | --- | --- |
| `slopd` | Daemon and user service; requires `slopctl` | Native agent server |
| `slopctl` | CLI for local or remote daemons | Server, administration machine, or CI |
| `slopworld` | Desktop app, an alternative to the browser client | Machine that runs the daemon |

For a local daemon, install `slopd` and `slopctl` together. Add `slopworld` for the
[desktop app](#desktop-app). To run the daemon in
Docker instead, see [sidecar mode](sidecar.md); `slopctl` is optional on that host.

If you installed from source with `just install`, run `just uninstall` in that
checkout first. Its `~/.config/systemd/user/slopd.service` overrides the packaged
unit, and its `~/.local/bin/slopctl` comes first on agents' `PATH`.
These examples require `wget` and use version {{#constant release_version}}.

### Arch Linux

Download and install the Arch packages:

```sh
for package in slopd slopctl; do
  wget "https://github.com/droserasprout/slopworld/releases/download/{{#constant release_tag}}/${package}-{{#constant release_version}}-x86_64.pkg.tar.zst"
done
sudo pacman -U ./slopd-{{#constant release_version}}-x86_64.pkg.tar.zst ./slopctl-{{#constant release_version}}-x86_64.pkg.tar.zst
```

The desktop app is `slopworld-{{#constant release_version}}-x86_64.pkg.tar.zst`.

### Ubuntu 26.10+

Download and install the deb packages:

```sh
arch=$(dpkg --print-architecture)
for package in slopd slopctl; do
  wget "https://github.com/droserasprout/slopworld/releases/download/{{#constant release_tag}}/${package}-{{#constant release_version}}-${arch}.deb"
done
sudo apt install "./slopd-{{#constant release_version}}-${arch}.deb" "./slopctl-{{#constant release_version}}-${arch}.deb"
```

The desktop app is `slopworld-{{#constant release_version}}-${arch}.deb`.

Older releases don't have tmux 3.7 in repositories or backports.

<a id="debian--ubuntu"></a>

### Debian 13+

Download and install the deb packages:

```sh
echo 'deb https://deb.debian.org/debian trixie-backports main' | sudo tee /etc/apt/sources.list.d/backports.list
sudo apt update
sudo apt install tmux/trixie-backports

arch=$(dpkg --print-architecture)
for package in slopd slopctl; do
  wget "https://github.com/droserasprout/slopworld/releases/download/{{#constant release_tag}}/${package}-{{#constant release_version}}-${arch}.deb"
done
sudo apt install "./slopd-{{#constant release_version}}-${arch}.deb" "./slopctl-{{#constant release_version}}-${arch}.deb"
```

The desktop app is `slopworld-{{#constant release_version}}-${arch}.deb`.

### Fedora

Download and install the Fedora packages:

```sh
arch=$(uname -m)
for package in slopd slopctl; do
  wget "https://github.com/droserasprout/slopworld/releases/download/{{#constant release_tag}}/${package}-{{#constant release_version}}-${arch}.rpm"
done
sudo dnf install "./slopd-{{#constant release_version}}-${arch}.rpm" "./slopctl-{{#constant release_version}}-${arch}.rpm"
```

The desktop app is `slopworld-{{#constant release_version}}-${arch}.rpm`.

The daemon and CLI RPMs require Fedora 43 library versions. To build for another Fedora release, see [Fedora packages](../development/releases.md#fedora-packages).

## Optional integrations

Packages list these as optional dependencies (`optdepends` on Arch, `Suggests`
on Debian and Fedora). Install the tools for the features you use:

| Feature | Arch | Debian/Ubuntu | Fedora |
| --- | --- | --- | --- |
| Audio scheduling | `rtkit` | `rtkit` | `rtkit` |
| Process inspection fallback | `procps-ng` | `procps` | `procps-ng` |
| Spotify playback | `ncspot` | not packaged | not packaged |

## Start the daemon

The [installer](#after-installing-slopd) runs these steps for you. After installing
packages another way, run these commands as your normal user:

```sh
systemctl --user daemon-reload
systemctl --user enable --now slopd.service
```

The daemon and every agent run under your systemd user manager. systemd stops it
seconds after your last login session ends, desktop or SSH, and starts it again
only at your next login. On a headless or remote host, or to keep agents working
after you log out, enable lingering once so the user manager starts at boot and
keeps running:

```sh
sudo loginctl enable-linger "$USER"
```

`loginctl show-user "$USER" --property=Linger` shows the setting. The installer
offers to enable it when it installs `slopd` and lingering is off.

The packaged service puts `~/.local/bin` and `~/bin` ahead of the systemd user
manager's `PATH`, so agent CLIs from user-level installers, such as the Claude Code
native installer, need no setup. Agents launch only CLIs the daemon can find on this
`PATH`. For a CLI in another directory, add that directory to the user manager's
environment:

```sh
mkdir -p ~/.config/environment.d
echo 'PATH=$HOME/.npm-global/bin:$PATH' > ~/.config/environment.d/50-agent-clis.conf
systemctl --user daemon-reload
systemctl --user restart slopd.service
```

`systemctl --user show-environment` shows the user manager's `PATH`; the service
adds `~/.local/bin` and `~/bin` in front of it.

## Open the client

The daemon serves the web client at `http://127.0.0.1:7717`. A browser pairs once
before it can connect:

```sh
slopctl web pair
```

Open the printed link, or open the client and enter the six-digit code within five
minutes. The browser keeps a session cookie; `slopctl web list` shows paired browsers
and `slopctl web revoke ID` signs one out. A pairing lasts 30 days and renews itself
while the browser uses the client, so a browser in regular use stays paired. One left
unused for 15 to 30 days, depending on when it last renewed, must pair again: the
client then asks for a new code in place, so open panes and unsaved drafts stay. Each daemon port pairs on its own: a browser can stay
paired with a native daemon, the sidecar and a tunnelled remote at once. **Settings > General > Paired devices**
shows the same list with a **Revoke** button. Pairing codes come only from `slopctl`.

### Desktop app

The `slopworld` package adds a SlopWorld entry to the application menu. The app
connects to the daemon on the same machine through its endpoint descriptor, as
`slopctl` does, so it needs no pairing. To use another descriptor, start it with
`SLOPWORLD_ENDPOINT` set to that file's path.

## Remote connection

Install `slopd` and `slopctl` on the server, and `slopctl` on the client. The
remote server runs `slopd` and your agents. This example uses SSH host `tank`.
Replace it with your server's hostname.

On the remote server, start the daemon and enable lingering, so it keeps running
after you disconnect and starts when the server boots:

```sh
# On remote server
systemctl --user daemon-reload
systemctl --user enable --now slopd.service
sudo loginctl enable-linger "$USER"
```

The daemon serves plain HTTP. Every request from `slopctl` and the desktop app
carries its token, and the root token can run commands on the server, so reach the
daemon through an encrypted transport:

- **SSH tunnel.** The daemon keeps its default loopback address. Forward it to a
  free local port, here 7719 (a local native daemon uses 7717, the sidecar 7718),
  and keep the tunnel open while you use the remote daemon:

  ```sh
  ssh -N -L 7719:127.0.0.1:7717 tank
  ```

  The daemon's address for the client is then `http://127.0.0.1:7719`.

- **Private overlay network**, such as Tailscale or WireGuard, which encrypts the
  traffic itself. Bind the daemon to the server's overlay address, for example
  `100.101.102.103`, then use `http://100.101.102.103:7717`:

  ```sh
  # On remote server
  slopctl config set daemon.bind 100.101.102.103:7717
  systemctl --user restart slopd.service
  ```

- **HTTPS reverse proxy.** See below for a daemon under a path.

Binding the daemon to a LAN address such as `192.168.1.10` sends the token in
cleartext to anyone who can watch that network, such as shared Wi-Fi or a
compromised device. Do that only on a network you fully trust. `slopctl endpoint add`
and `SLOPD_URL` warn about plain HTTP to another machine; loopback, local and
Tailscale addresses are exempt.

On the server, run `slopctl paths endpoint` to locate the endpoint descriptor.
Read its `token` field and enter that value at the client’s hidden key prompt below.
See [Paths and files](../reference/paths.md) if you use custom configuration roots.

On the client, register the daemon at its address, here through the SSH tunnel:

```sh
slopctl endpoint add tank http://127.0.0.1:7719
slopctl --endpoint tank status
```

The first command saves the connection as `endpoints/tank.toml`. Use
`slopctl endpoint list` to list saved peers.

For a daemon mounted under a reverse proxy, include its path when registering
the peer, for example `slopctl endpoint add demo https://example.org/slopd-demo`.
The clients send HTTP requests to `/slopd-demo/api/…` and open the WebSocket at
`/slopd-demo/ws`. Configure the proxy to strip `/slopd-demo` when forwarding both
routes to the daemon.

The daemon sends a heartbeat on a WebSocket that has been quiet for 20 seconds, and
the client answers it. Any proxy idle timeout above 30 seconds, such as nginx's
default 60-second `proxy_read_timeout`, keeps the socket open. Both ends close a
socket that has been silent for about 50 seconds and the client reconnects, so a
connection that died on a network change recovers without a reload.

### Browser access

Browsers pair only through a loopback address or the HTTPS address in
`SLOPD_WEB_URL`. Pairing at a LAN or overlay address over plain HTTP, such as
`http://100.101.102.103:7717`, is refused. Use one of these:

- **SSH tunnel.** With the tunnel from [Remote connection](#remote-connection)
  running, open `http://127.0.0.1:7719`. For a daemon bound to another address,
  forward that address instead, for example `ssh -N -L 7719:100.101.102.103:7717 tank`.

- **HTTPS reverse proxy.** Set `SLOPD_WEB_URL` in the daemon's environment to the
  public address, for example `https://slopworld.example.org/`. Give SlopWorld a host
  name (origin) of its own. A paired browser keeps its pairing proof in storage that
  every page on the origin can read, and the session cookie's path does not keep
  other pages out. Any other app on the same origin, or a script injected into one,
  can therefore act as a paired browser, which has root on the daemon. Two daemons
  under one origin can act as each other's browsers the same way.

  The client may live under a path, such as `https://slopworld.example.org/slopworld/`,
  when nothing else is served on that origin. It resolves `api/`, `ws`, `pair` and
  `media/` relative to its page, so strip the path prefix when forwarding to the daemon.

Then [pair](#open-the-client) with `slopctl --endpoint tank web pair`. With
`SLOPD_WEB_URL` set, the printed link points at the public address.

### Standalone CLI

Install only `slopctl` on an administration machine or CI runner. Set `SLOPD_URL`
and `SLOPD_TOKEN` for the remote daemon, then use commands such as `slopctl status`
and `slopctl task wait ID`. Reach it through one of the encrypted transports in
[Remote connection](#remote-connection); `slopctl` warns on each command when
`SLOPD_URL` is plain HTTP to another machine. No local daemon is required. Local log commands
still read that machine's logs.

## Next steps

Continue with [Quickstart](../getting-started/quickstart.md) to prepare your agent CLI, add a project,
and run your first task.

<a id="updating"></a>
<a id="removing"></a>

See [Updates and uninstallation](../maintenance/updates.md) to update or remove SlopWorld.
