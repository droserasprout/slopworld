# Linux

This page installs the daemon on the machine where your agents will work. If that is not the
machine you sit at, install it there and then set up a [remote
connection](#remote-connection).

## Requirements

- x86_64 or ARM64 Linux with systemd. A server without a desktop is fine.
- Arch, Debian 13 or later, Ubuntu 26.10 or later, Fedora 43, or a distribution based on one
  of them, such as CachyOS.
- On Debian 13, tmux from backports. [Install it first](#debian--ubuntu).

There are no Arch packages for ARM64. Use the [container](sidecar.md) there.

<a id="interactive-installer"></a>

## Install

Run this as your normal user. It needs Python 3.10 or later and uses `sudo` for the package
manager.

```sh
curl -fsSL https://slopworld.space/install.py | python3 -
```

On Arch the installer first runs `sudo pacman -Syu`, because Arch supports new packages only on
an up-to-date system. pacman shows the upgrades and asks before it changes anything. On Debian
and Ubuntu the installer refreshes the package lists, and dnf does so on Fedora.

The installer shows three components. Move with Up and Down, toggle with Space, and press
Enter to install:

- `slopd` is the daemon. It brings `slopctl` with it.
- `slopctl` is the command-line client, also useful alone on other machines.
- `slopworld` is the optional [desktop app](#desktop-app).

It then starts the daemon and asks whether to keep it [running after you log
out](#start-the-daemon). Say yes on a server. At the end it prints a link that opens the
client and pairs your browser.

If the daemon does not start, the installer prints the commands that show its logs and start
it by hand. When you have fixed the cause, you can also run the installer again: it starts the
daemon and prints the link.

Run the installer again to update. Installed components are checked, and unchecking one
removes it.

You can also [run it without the menu](#without-the-menu) or [install the packages
yourself](#get-binaries).

## Open the client

The client is at `http://127.0.0.1:7717`. A browser has to be paired once. If you missed the
installer's link, get a new one, with a six-digit code you can type instead:

```sh
slopctl web pair
```

The link and the code work once, within five minutes. Pairing lasts 30 days and renews while
you use it. After 15 to 30 days without use the client asks for a new code, and your panes
and drafts stay where they were.

To sign a browser out, use **Settings > General > Paired devices**, or `slopctl web list`
and `slopctl web revoke ID`. Each daemon port has its own pairings.

### Desktop app

The `slopworld` package adds the app to your desktop menu. On the daemon's machine it
connects without pairing. To use it with another daemon, point `SLOPWORLD_ENDPOINT` at that
daemon's [endpoint file](#remote-connection).

Continue with the [Quickstart](../getting-started/quickstart.md), or read on if you need one
of the setups below.

## Start the daemon

The installer does this for you. After a manual installation, run as your normal user:

```sh
systemctl --user daemon-reload
systemctl --user enable --now slopd.service
```

### Keep it running after you log out

The daemon and the agents belong to your login. When your last session ends, systemd stops
them seconds later. Lingering prevents that and also starts the daemon at boot:

```sh
sudo loginctl enable-linger "$USER"
loginctl show-user "$USER" --property=Linger   # check
```

### Help it find your agent CLIs

The daemon looks in `~/.local/bin`, `~/bin` and the `PATH` of your systemd user session,
which may differ from your shell's. Print it with `systemctl --user show-environment`. To
add a directory, for example npm's:

```sh
mkdir -p ~/.config/environment.d
echo 'PATH=$HOME/.npm-global/bin:$PATH' > ~/.config/environment.d/50-agent-clis.conf
systemctl --user daemon-reload
systemctl --user restart slopd.service
```

## Remote connection

Install `slopd` and `slopctl` on the server and [start the daemon](#start-the-daemon) there
with lingering on. The examples call the server `tank`.

The daemon speaks plain HTTP, and its token lets the holder run commands on the server.
Never send it over a network you do not fully trust. The simplest safe way is an SSH tunnel.

### SSH tunnel

Forward a free local port to the daemon. Here it is 7719, because 7717 is a local daemon's
port and 7718 the sidecar's:

```sh
ssh -N -L 7719:127.0.0.1:7717 tank
```

While the tunnel is up, open `http://127.0.0.1:7719` and pair with the code from
`slopctl web pair` on the server.

### Tailscale or WireGuard

`slopctl` and the desktop app can also connect over an encrypted overlay network. Make the
daemon listen on the server's overlay address:

```sh
slopctl config set daemon.bind 100.101.102.103:7717   # on the server
systemctl --user restart slopd.service
```

Browsers cannot pair at that address. Tunnel to it with
`ssh -N -L 7719:100.101.102.103:7717 tank`, or use a proxy.

### HTTPS proxy

Put the daemon behind an HTTPS reverse proxy and set the public address in its
[`SLOPD_WEB_URL`](../reference/environment.md), such as `https://slopworld.example.org/`.
Pairing links then use it.

- Give SlopWorld a host name of its own. Any other page on the same origin can act as a
  paired browser and fully control the daemon.
- On an otherwise unused origin, a path such as `/slopworld/` works if the proxy strips it.
- Set the proxy's idle timeout above 30 seconds, for example 60 in nginx. See [Pacing and
  liveness](../reference/api.md#pacing-and-liveness).

### Browser access

Browsers pair over loopback, which includes an SSH tunnel, or at the HTTPS `SLOPD_WEB_URL`.
Plain HTTP to a LAN or overlay address is always refused.

### Connect slopctl

Save the server under a name on your own machine:

```sh
slopctl endpoint add tank http://127.0.0.1:7719
slopctl --endpoint tank status
```

The first command asks for a token. It is the `token` field in the server's endpoint file,
and `slopctl paths endpoint` on the server prints where that file is. Your copy is saved as
`endpoints/tank.toml`, and `slopctl endpoint list` shows all of them.

Behind a proxy with a path, include the path in the address, as in
`slopctl endpoint add demo https://example.org/slopd-demo`. The proxy must strip it.

`slopctl` warns when an address would send the token over plain HTTP to another machine. It
does not warn for loopback, local and Tailscale addresses.

### Standalone CLI

On a CI runner or an admin machine, install only `slopctl` and set `SLOPD_URL` and
`SLOPD_TOKEN`. The same transport rules apply. Commands that show logs read the local
machine's logs, not the server's.

## Get binaries

The [release downloads](https://github.com/droserasprout/slopworld/releases) contain the
three packages. If you installed SlopWorld from source before, run `just uninstall` in that
checkout first, because its files take precedence over the packages.

Set the version once. The commands below use it, and need `wget`. For the desktop app, add
`slopworld` to both lists.

```sh
v={{#constant release_version}}
url=https://github.com/droserasprout/slopworld/releases/download/{{#constant release_tag}}
```

### Arch Linux

Update the system first. Do not refresh the lists alone with `pacman -Sy`: Arch does not
support partial upgrades.

```sh
sudo pacman -Syu
for p in slopd slopctl; do wget "$url/$p-$v-x86_64.pkg.tar.zst"; done
sudo pacman -U ./slopd-$v-x86_64.pkg.tar.zst ./slopctl-$v-x86_64.pkg.tar.zst
```

### Ubuntu 26.10+

Older releases do not have tmux 3.7.

```sh
arch=$(dpkg --print-architecture)
for p in slopd slopctl; do wget "$url/$p-$v-$arch.deb"; done
sudo apt update
sudo apt install ./slopd-$v-$arch.deb ./slopctl-$v-$arch.deb
```

<a id="debian--ubuntu"></a>

### Debian 13+

Debian 13 has an older tmux. Install 3.7 from backports:

```sh
echo 'deb https://deb.debian.org/debian trixie-backports main' | sudo tee /etc/apt/sources.list.d/backports.list
sudo apt update
sudo apt install tmux/trixie-backports
```

Then run the installer, or follow the Ubuntu steps.

### Fedora

The packages are built for Fedora 43. For another release, see [Fedora
packages](../development/releases.md#fedora-packages).

```sh
arch=$(uname -m)
for p in slopd slopctl; do wget "$url/$p-$v-$arch.rpm"; done
sudo dnf install ./slopd-$v-$arch.rpm ./slopctl-$v-$arch.rpm
```

After installing, [start the daemon](#start-the-daemon) and [open the
client](#open-the-client).

### Optional packages

`rtkit` improves audio scheduling, and `procps-ng` (`procps` on Debian and Ubuntu) is a
fallback for inspecting processes. On Arch, `ncspot` adds Spotify playback.

## Without the menu

To script the installer, download [install.py](https://slopworld.space/install.py) and say
what to install or remove:

```sh
sudo -v
python3 install.py --install slopd --linger
python3 install.py --remove slopd slopctl
```

Components you do not name stay as they are. `slopd` needs `slopctl`, so installing it
installs both, and removing `slopctl` means removing both. Removal keeps your configuration
and the dependencies. It stops the daemon, but [not your
agents](../maintenance/updates.md#removing).

The installer answers the package manager's prompts itself, except for the system upgrade on
Arch, and keeps existing configuration files. It cannot type your password, which is why `sudo -v` comes first.

| Flag | Effect |
| --- | --- |
| `--version VERSION` | Install this stable release instead of the latest |
| `--linger` | Turn lingering on |
| `--no-linger` | Leave lingering as it is and do not mention it |
| `--no-service` | Do not reload, start, restart or stop the service |
| `--no-pair` | Do not print a pairing link |
| `--no-tmux-check` | Skip the tmux version check on Debian and Ubuntu |

Without either lingering flag, the installer prints the command to turn it on. With both
`--install` and `--remove`, it installs first, in a separate transaction.

<a id="after-installing-slopd"></a>

### What the installer does

- It picks the package format from the distribution, or from the package manager if exactly
  one of apt, dnf and pacman is present. On macOS and Windows it stops.
- It downloads packages to a private directory in `/tmp`, checks them against the release's
  checksums, and deletes them afterwards. Checksums catch damage, not tampering; you can
  [verify a download](../development/releases.md#verify-a-download).
- On Debian and Ubuntu it runs `apt update` first, and stops before installing anything if
  apt cannot install tmux 3.7. If apt cannot refresh its lists, it continues with the old ones.
- On Arch it upgrades the system with `sudo pacman -Syu` before it installs. If you decline or
  the upgrade fails, it stops and installs nothing. Without a terminal it skips the upgrade.
- On a first installation it enables and starts `slopd.service`, then waits up to 30 seconds
  for it. On an update it restarts the daemon if it was running.
- If an earlier run did not finish, the next one does: it enables and starts a daemon that
  failed to start or never ran, and prints a link while no browser is paired. A daemon that
  has run before and is now stopped or disabled stays off. The menu asks whether to start it,
  and without the menu the installer prints the command.
- Before it removes `slopd`, it stops the daemon, and starts it again if the packages cannot
  be removed. After that it clears the link that starts the service at login. Agents and
  shells keep running in tmux; it prints how many there are and the command to stop them. A
  service that a source installation set up is left alone.
- If you run it as root, it changes only the packages and prints the service commands for you
  to run as your own user.
- If any step fails, it exits with status 1.

<a id="updating"></a>
<a id="removing"></a>

## Update or remove

See [Updates and uninstallation](../maintenance/updates.md).
