# Linux

This page installs the daemon on the machine where your agents will work. If that is not the
machine you sit at, install it there and then set up a [remote
connection](remote.md).

## Requirements

- x86_64 or ARM64 Linux with systemd. A server without a desktop is fine.
- Arch, Debian 13 or later, Ubuntu 26.10 or later, Fedora 43, or a distribution based on one
  of them, such as CachyOS.

There are no Arch packages for ARM64. Use the [container](sidecar.md) there.

<a id="debian--ubuntu"></a>

### tmux on Debian 13

SlopWorld needs tmux 3.7, and Debian 13 has an older one. Install it from backports first:

```sh
echo 'deb https://deb.debian.org/debian trixie-backports main' | sudo tee /etc/apt/sources.list.d/backports.list
sudo apt update
sudo apt install tmux/trixie-backports
```

<a id="interactive-installer"></a>

## Install

Run this as your normal user. It needs Python 3.10 or later and uses `sudo` for the package
manager.

```sh
curl -fsSL https://slopworld.space/install.py | python3 -
```

On Arch the installer first upgrades the system with `sudo pacman -Syu`, because Arch supports
new packages only on an up-to-date system. pacman asks before it changes anything, and if you
decline, nothing is installed.

The installer shows three components. Move with Up and Down, toggle with Space, and press
Enter to install:

- `slopd` is the daemon. It brings `slopctl` with it.
- `slopctl` is the command-line client, also useful alone on other machines.
- `slopworld` is the optional [desktop app](#desktop-app).

It then starts the daemon and asks whether to keep it [running after you log
out](#start-the-daemon). Say yes on a server. At the end it prints a link that opens the
client and pairs your browser.

If the daemon does not start, the installer prints the commands that show its logs. Fix the
cause and run the installer again.

To update later, run it again too. Unchecking an installed component removes it. See [Updates
and uninstallation](../maintenance/updates.md).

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
daemon's [endpoint file](remote.md#connect-slopctl).

Continue with the [Quickstart](../getting-started/quickstart.md), or read on if you need one
of the setups below.

## Start the daemon

The installer does this for you. If you skipped it or ran the installer as root, run as your
normal user:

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

<a id="browser-access"></a>

## Remote connection

To use a daemon on another machine, connect through an SSH tunnel, an encrypted overlay network
or an HTTPS proxy. Browsers cannot pair over plain HTTP to another machine. See [Remote
connection](remote.md).

## Without the menu

To script the installer, download [install.py](https://slopworld.space/install.py) and say
what to install or remove:

```sh
sudo -v
python3 install.py --install slopd --linger
python3 install.py --remove slopd slopctl
```

Components you do not name stay as they are. `slopd` needs `slopctl`, so they are installed
together, and removing `slopctl` means removing both. `sudo -v` comes first because the
installer cannot type your password. `python3 install.py --help` lists the other options, such as
a fixed version or leaving the service alone.

<a id="after-installing-slopd"></a>

### What the installer does

- It downloads the packages from the [GitHub
  release](https://github.com/droserasprout/slopworld/releases), compares their checksums and
  passes them to your package manager. Checksums catch damage, not tampering; you can [verify a
  download](../development/releases.md#verify-a-download).
- It answers the package manager's prompts, except for the system upgrade on Arch. Without a
  terminal it skips that upgrade.
- It starts the daemon on a first installation and restarts a running one on an update.
- As root, it changes only the packages and prints the service commands for your own user.
