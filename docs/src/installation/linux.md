# Linux

For a local installation, run the daemon on the same machine as the client.
For a [remote connection](#remote-connection), install each component on the machine that runs it.
To run the daemon in Docker, see [Sidecar mode](sidecar.md).

## Requirements

The native daemon needs x86_64 or ARM64 Linux (Arch packages are x86_64 only; on
ARM64 Arch, use the [container](sidecar.md)) with systemd user services and scopes.
The package manager installs Bubblewrap, passt, ripgrep, Git, and tmux 3.7 or newer.
The daemon host can be headless.

## Interactive installer

```sh
curl -fsSL https://slopworld.space/install.py | python3 -
```

Alternatively, download [install.py](https://slopworld.space/install.py) or the
installer from the [latest release](https://github.com/droserasprout/slopworld/releases/latest), then run:

```sh
python3 install.py
```

The installer needs Python 3.10 or newer and no other Python packages. If Python is
missing, install `python3` with apt or dnf, or `python` with pacman. It picks
Debian/Ubuntu, Fedora, or Arch packages from the distribution's identity and
ancestry, so derivatives such as CachyOS work. Otherwise it looks for apt, dnf, or
pacman, and stops if it finds none or several. The distribution prerequisites
below still apply.

Use Up/Down to move between component checkboxes and Space to toggle them.
Press Enter to apply changes, or Q/Esc to cancel. If terminal controls are
unavailable, the installer falls back to numbered toggles.
Installed components are preselected, with their versions beside the target
release. **Unchecking an installed component uninstalls it.** Selecting `slopd` also
selects `slopctl`, which it requires.

Run it as your normal user; it uses `sudo` for the package manager. It downloads
the selected packages and their checksums from one GitHub release into a private
directory under `/tmp`, verifies every package, and hands them to the system package
manager, which shows its transaction and resolves dependencies. The downloads are
removed afterwards, whether the run succeeds, fails, or is cancelled. Checksums
catch damaged downloads but do not prove provenance; see
[release verification](../development/releases.md#verify-a-download) for attestation checks.

Run it again to update. For a specific stable release, add `--version VERSION` to an
[`--install` command](#without-the-menu).

On macOS and Windows the installer stops with an error; run the daemon on a Linux
machine and connect to it as in [Remote connection](#remote-connection). On Debian
and Ubuntu, before downloading `slopd`, it checks that apt can install tmux 3.7 or
newer. If it cannot, it prints where to get tmux (on Debian 13, the
[trixie-backports](#debian--ubuntu) commands) and stops without changing anything.

### After installing slopd

After installing or updating `slopd`, the installer sets up the daemon and prints
each step:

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
   [pair your browser](#open-the-client).

If a step fails, the installer prints the log commands and exits with status 1;
the packages stay installed, and running it again repeats only what is still needed.
Run as root, it installs the packages and prints the service commands for you to run
as your user.

### Without the menu

Explicit actions skip the menu and leave unmentioned components unchanged:

```sh
python3 install.py --install slopd
python3 install.py --remove slopd slopctl
```

`--install` installs or updates, and `slopd` brings `slopctl` with it; to remove
`slopctl`, remove `slopd` too. Removal keeps user configuration and neither purges
nor removes unused dependencies.

Any argument other than `--help` selects noninteractive mode, which needs `--install`
or `--remove`; `--no-tui` only marks the mode explicitly. Package-manager prompts are
accepted and existing configuration is kept. `sudo` runs with `-n` and fails if it
needs a password, so run `sudo -v` first or run as root. Removal alone does not
contact GitHub. A mixed command installs before it removes, in separate transactions:
if removal fails, the installations stay.

This mode does not ask about lingering; it prints the command while lingering is
off. These flags control the setup after installing `slopd`:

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
checkout first: its `~/.config/systemd/user/slopd.service` overrides the packaged
unit, and its `~/.local/bin/slopctl` comes first on agents' `PATH`.
The examples below need `wget` and use version {{#constant release_version}}.

### Arch Linux

```sh
for package in slopd slopctl; do
  wget "https://github.com/droserasprout/slopworld/releases/download/{{#constant release_tag}}/${package}-{{#constant release_version}}-x86_64.pkg.tar.zst"
done
sudo pacman -U ./slopd-{{#constant release_version}}-x86_64.pkg.tar.zst ./slopctl-{{#constant release_version}}-x86_64.pkg.tar.zst
```

The desktop app is `slopworld-{{#constant release_version}}-x86_64.pkg.tar.zst`.

### Ubuntu 26.10+

```sh
arch=$(dpkg --print-architecture)
for package in slopd slopctl; do
  wget "https://github.com/droserasprout/slopworld/releases/download/{{#constant release_tag}}/${package}-{{#constant release_version}}-${arch}.deb"
done
sudo apt install "./slopd-{{#constant release_version}}-${arch}.deb" "./slopctl-{{#constant release_version}}-${arch}.deb"
```

The desktop app is `slopworld-{{#constant release_version}}-${arch}.deb`.

Older Ubuntu releases have no tmux 3.7 in their repositories or backports.

<a id="debian--ubuntu"></a>

### Debian 13+

tmux 3.7 comes from trixie-backports:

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
on Debian and Fedora):

| Feature | Arch | Debian/Ubuntu | Fedora |
| --- | --- | --- | --- |
| Audio scheduling | `rtkit` | `rtkit` | `rtkit` |
| Process inspection fallback | `procps-ng` | `procps` | `procps-ng` |
| Spotify playback | `ncspot` | not packaged | not packaged |

## Start the daemon

The [installer](#after-installing-slopd) does this for you. After installing
packages another way, run as your normal user:

```sh
systemctl --user daemon-reload
systemctl --user enable --now slopd.service
```

The daemon and every agent run under your systemd user manager, which stops
seconds after your last login session ends, desktop or SSH, and starts again only
at your next login. On a headless or remote host, or to keep agents working after
you log out, enable lingering once so the user manager starts at boot:

```sh
sudo loginctl enable-linger "$USER"
```

`loginctl show-user "$USER" --property=Linger` shows the setting.

Agents launch only CLIs the daemon finds on its `PATH`: the user manager's `PATH`
(`systemctl --user show-environment`) with `~/.local/bin` and `~/bin` in front, so
CLIs from user-level installers, such as the Claude Code native installer, need no
setup. For a CLI in another directory, add it to the user manager's environment:

```sh
mkdir -p ~/.config/environment.d
echo 'PATH=$HOME/.npm-global/bin:$PATH' > ~/.config/environment.d/50-agent-clis.conf
systemctl --user daemon-reload
systemctl --user restart slopd.service
```

## Open the client

The daemon serves the web client at `http://127.0.0.1:7717`. A browser pairs once
before it can connect:

```sh
slopctl web pair
```

Open the printed link, or open the client and enter the six-digit code within five
minutes. Pairing codes come only from `slopctl`.

A pairing lasts 30 days and renews itself while the browser uses the client. A
browser left unused for 15 to 30 days, depending on when it last renewed, must pair
again; the client asks for a new code in place, so open panes and unsaved drafts
stay. Each daemon port pairs on its own, so a browser can stay paired with a native
daemon, the sidecar, and a tunnelled remote at once. `slopctl web list` shows paired
browsers and `slopctl web revoke ID` signs one out; **Settings > General > Paired
devices** does the same.

### Desktop app

The `slopworld` package adds a SlopWorld entry to the application menu. The app
connects to the daemon on the same machine through its endpoint descriptor, as
`slopctl` does, so it needs no pairing. To use another descriptor, start it with
`SLOPWORLD_ENDPOINT` set to that file's path.

## Remote connection

Install `slopd` and `slopctl` on the server, which runs the daemon and your agents,
and `slopctl` on the client. The examples use SSH host `tank`.

On the server, start the daemon and enable lingering, so it keeps running after you
disconnect and starts when the server boots:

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
  free local port, here 7719 (a local daemon uses 7717, the sidecar 7718), and keep
  the tunnel open while you use the remote daemon:

  ```sh
  ssh -N -L 7719:127.0.0.1:7717 tank
  ```

  The client then reaches the daemon at `http://127.0.0.1:7719`.

- **Private overlay network**, such as Tailscale or WireGuard, which encrypts the
  traffic itself. Bind the daemon to the server's overlay address, for example
  `100.101.102.103`, then use `http://100.101.102.103:7717`:

  ```sh
  # On remote server
  slopctl config set daemon.bind 100.101.102.103:7717
  systemctl --user restart slopd.service
  ```

- **HTTPS reverse proxy.** See below for mounting the daemon under a path.

Binding the daemon to a LAN address such as `192.168.1.10` exposes the token to
anyone who can watch that network, such as shared Wi-Fi or a compromised device.
Do that only on a network you fully trust. `slopctl endpoint add`
and `SLOPD_URL` warn about plain HTTP to another machine; loopback, local and
Tailscale addresses are exempt.

On the server, `slopctl paths endpoint` prints the endpoint descriptor's location.
Its `token` field is the key the client asks for below. See
[Paths and files](../reference/paths.md) for custom configuration roots.

On the client, register the daemon at its address, here through the SSH tunnel:

```sh
slopctl endpoint add tank http://127.0.0.1:7719
slopctl --endpoint tank status
```

`endpoint add` saves the connection as `endpoints/tank.toml`;
`slopctl endpoint list` lists saved peers.

For a daemon mounted under a reverse proxy, include its path when registering
the peer, for example `slopctl endpoint add demo https://example.org/slopd-demo`.
The clients then use `/slopd-demo/api/…` and the WebSocket at `/slopd-demo/ws`;
configure the proxy to strip `/slopd-demo` when forwarding both to the daemon.

The daemon sends a heartbeat on a WebSocket that has been quiet for 20 seconds,
and the client answers it, so any proxy idle timeout above 30 seconds, such as
nginx's default 60-second `proxy_read_timeout`, keeps the socket open. Both ends
close a socket silent for about 50 seconds and the client reconnects, so a
connection lost on a network change recovers without a reload.

### Browser access

Browsers pair only through a loopback address or the HTTPS address in
`SLOPD_WEB_URL`; pairing over plain HTTP at a LAN or overlay address, such as
`http://100.101.102.103:7717`, is refused. Use one of these:

- **SSH tunnel.** With the tunnel from [Remote connection](#remote-connection)
  running, open `http://127.0.0.1:7719`. For a daemon bound to another address,
  forward that address instead, for example `ssh -N -L 7719:100.101.102.103:7717 tank`.

- **HTTPS reverse proxy.** Set `SLOPD_WEB_URL` in the daemon's environment to the
  public address, for example `https://slopworld.example.org/`. Give SlopWorld a host
  name (origin) of its own: a paired browser keeps its pairing proof in storage that
  every page on the origin can read, and the session cookie's path does not keep
  other pages out. Any other app on the same origin, or a script injected into one,
  can act as a paired browser, which has root on the daemon; so can a second daemon
  under the same origin.

  The client may live under a path, such as `https://slopworld.example.org/slopworld/`,
  when nothing else is served on that origin. It resolves `api/`, `ws`, `pair` and
  `media/` relative to its page, so strip the path prefix when forwarding to the daemon.

Then [pair](#open-the-client) with `slopctl --endpoint tank web pair`. With
`SLOPD_WEB_URL` set, the printed link points at the public address.

### Standalone CLI

An administration machine or CI runner needs only `slopctl`. Set `SLOPD_URL` and
`SLOPD_TOKEN` for the remote daemon, then use commands such as `slopctl status` and
`slopctl task wait ID`. Reach it through one of the encrypted transports in
[Remote connection](#remote-connection); `slopctl` warns on each command when
`SLOPD_URL` is plain HTTP to another machine. Log commands still read the local
machine's logs.

## Next steps

Continue with the [Quickstart](../getting-started/quickstart.md).

<a id="updating"></a>
<a id="removing"></a>

See [Updates and uninstallation](../maintenance/updates.md) to update or remove SlopWorld.
