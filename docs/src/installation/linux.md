# Linux

Run the daemon and client on one machine, or see [Remote connection](#remote-connection)
and, for Docker, [Sidecar mode](sidecar.md).

## Requirements

x86_64 or ARM64 Linux with systemd user services and scopes; the daemon host can be
headless. Arch packages are x86_64 only (on ARM64 Arch, use the [container](sidecar.md)).
The packages pull in Bubblewrap, passt, ripgrep, Git and tmux 3.7 or newer.

## Interactive installer

```sh
curl -fsSL https://slopworld.space/install.py | python3 -
```

Or run `python3 install.py` on [install.py](https://slopworld.space/install.py) from the
[latest release](https://github.com/droserasprout/slopworld/releases/latest).
It needs Python 3.10+ only (package `python3` on apt or dnf, `python` on pacman).

- Run it as your normal user; it uses `sudo` for the package manager.
- It picks Debian/Ubuntu, Fedora or Arch packages from the distribution and its
  ancestry (so CachyOS works), else by finding exactly one of apt, dnf or pacman.
- On macOS and Windows it stops; use a [remote connection](#remote-connection).
- On Debian and Ubuntu it stops unchanged if apt cannot install tmux 3.7, and prints
  [where to get it](#debian--ubuntu).
- Packages are checked against the release checksums in a private `/tmp`
  directory, removed afterwards. Checksums catch damage, not tampering; see
  [release verification](../development/releases.md#verify-a-download).

Keys: Up/Down, Space toggles, Enter applies, Q/Esc cancels (numbered toggles without
terminal controls). Installed components start checked; unchecking one uninstalls it.
`slopd` selects `slopctl`.

Run it again to update; `--version VERSION` with [`--install`](#without-the-menu)
picks a stable release.

### After installing slopd

1. It runs `systemctl --user daemon-reload`, then `enable --now slopd.service` on a
   first install or `try-restart slopd.service` on an update (a stopped daemon stays
   stopped).
2. If [lingering](#start-the-daemon) is off, it asks to enable it, defaulting to yes
   when neither `DISPLAY` nor `WAYLAND_DISPLAY` is set, and falls back to `sudo` when
   polkit refuses.
3. On a first install, it waits up to 30 seconds for the daemon and prints a pairing
   link.

On failure it prints log commands and exits 1; a rerun repeats only what is left. As
root it prints the service commands for your user instead.

### Without the menu

```sh
python3 install.py --install slopd
python3 install.py --remove slopd slopctl
```

- Any argument but `--help` skips the menu and needs `--install` or `--remove`
  (`--no-tui` only makes that explicit). Unnamed components stay unchanged.
- `--install` installs or updates. `slopd` brings `slopctl`; removing `slopctl`
  needs `slopd` removed too.
- Removal keeps user configuration, neither purges nor removes dependencies, and
  skips GitHub.
- A mixed command installs, then removes, in separate transactions.
- Package-manager prompts are accepted, keeping existing configuration. `sudo` runs with `-n`: run `sudo -v` first.
- Lingering is not asked; while off, the command is printed.

| Flag | Effect |
| --- | --- |
| `--linger` | Enable lingering, using `sudo -n` if polkit refuses |
| `--no-linger` | Leave lingering unchanged, print nothing about it |
| `--no-service` | Skip `daemon-reload`, start and restart |
| `--no-pair` | Print no pairing link |
| `--no-tmux-check` | Skip the Debian/Ubuntu tmux 3.7 check |

```sh
sudo -v   # headless server
python3 install.py --install slopd --linger
```

## Get binaries

[Release downloads](https://github.com/droserasprout/slopworld/releases) hold three packages:

- `slopd`: daemon and user service; requires `slopctl`.
- `slopctl`: CLI for local or remote daemons, for any machine; optional on a
  [sidecar](sidecar.md) host.
- `slopworld`: the [desktop app](#desktop-app), on the daemon host.

After `just install` from source, run `just uninstall` in that checkout first: its
`~/.config/systemd/user/slopd.service` and `~/.local/bin/slopctl` shadow the packages.

The examples need `wget`. For the desktop app, add `slopworld` to both lists.

```sh
v={{#constant release_version}}
url=https://github.com/droserasprout/slopworld/releases/download/{{#constant release_tag}}
```

### Arch Linux

```sh
for p in slopd slopctl; do wget "$url/$p-$v-x86_64.pkg.tar.zst"; done
sudo pacman -U ./slopd-$v-x86_64.pkg.tar.zst ./slopctl-$v-x86_64.pkg.tar.zst
```

### Ubuntu 26.10+

Older releases lack tmux 3.7.

```sh
arch=$(dpkg --print-architecture)
for p in slopd slopctl; do wget "$url/$p-$v-$arch.deb"; done
sudo apt install ./slopd-$v-$arch.deb ./slopctl-$v-$arch.deb
```

<a id="debian--ubuntu"></a>

### Debian 13+

Install tmux 3.7 from trixie-backports, then follow the Ubuntu steps:

```sh
echo 'deb https://deb.debian.org/debian trixie-backports main' | sudo tee /etc/apt/sources.list.d/backports.list
sudo apt update
sudo apt install tmux/trixie-backports
```

### Fedora

The RPMs need Fedora 43 libraries; for another release, see
[Fedora packages](../development/releases.md#fedora-packages).

```sh
arch=$(uname -m)
for p in slopd slopctl; do wget "$url/$p-$v-$arch.rpm"; done
sudo dnf install ./slopd-$v-$arch.rpm ./slopctl-$v-$arch.rpm
```

## Optional integrations

Packages suggest these (`optdepends` on Arch, `Suggests` on Debian and Fedora):

- `rtkit`: audio scheduling.
- `procps-ng` (`procps` on Debian/Ubuntu): process inspection fallback.
- `ncspot`: Spotify playback, Arch only.

## Start the daemon

The [installer](#after-installing-slopd) does this. Otherwise, as your normal user:

```sh
systemctl --user daemon-reload
systemctl --user enable --now slopd.service
```

The daemon and agents run under your systemd user manager, which stops seconds after
your last login ends. Lingering starts it at boot instead:

```sh
sudo loginctl enable-linger "$USER"
loginctl show-user "$USER" --property=Linger   # check
```

Agents find CLIs on the user manager's `PATH` (`systemctl --user show-environment`)
plus `~/.local/bin` and `~/bin`, where user-level installers such as Claude Code's
put them. For another directory:

```sh
mkdir -p ~/.config/environment.d
echo 'PATH=$HOME/.npm-global/bin:$PATH' > ~/.config/environment.d/50-agent-clis.conf
systemctl --user daemon-reload
systemctl --user restart slopd.service
```

## Open the client

Open `http://127.0.0.1:7717` and pair the browser once with the link or six-digit
code (valid five minutes) from:

```sh
slopctl web pair
```

A pairing lasts 30 days and renews with use; after 15 to 30 idle days the client asks
for a new code in place, keeping panes and drafts. Each daemon port pairs separately. `slopctl web list` shows paired browsers; `slopctl web revoke ID` or
**Settings > General > Paired devices** signs one out. See
[Browser sessions](../reference/api.md#browser-sessions).

### Desktop app

The `slopworld` package adds a menu entry. Like `slopctl`, the app reaches the local
daemon through its endpoint descriptor without pairing; `SLOPWORLD_ENDPOINT` names
another descriptor file.

## Remote connection

Install `slopd` and `slopctl` on the server, here SSH host `tank`, then
[start the daemon](#start-the-daemon) there with lingering. The client needs `slopctl`.

The daemon speaks plain HTTP and its token runs commands on the server. Use an
encrypted transport:

- SSH tunnel: keep the loopback bind and forward a free port, here 7719 (7717 is the
  local daemon, 7718 the sidecar), to reach `http://127.0.0.1:7719`.

  ```sh
  ssh -N -L 7719:127.0.0.1:7717 tank
  ```

- Overlay network such as Tailscale or WireGuard, for `slopctl` and the desktop app:
  bind to the overlay address, then use `http://100.101.102.103:7717`. Browsers cannot
  pair at that address; see [Browser access](#browser-access).

  ```sh
  slopctl config set daemon.bind 100.101.102.103:7717   # on the server
  systemctl --user restart slopd.service
  ```

- HTTPS reverse proxy, below.

Bind to a LAN address such as `192.168.1.10` only on a fully trusted network: anyone
watching it sees the token. `slopctl endpoint add` and
`SLOPD_URL` warn about plain HTTP to another machine, except loopback, local and
Tailscale addresses.

On the client:

```sh
slopctl endpoint add tank http://127.0.0.1:7719
slopctl --endpoint tank status
```

This saves `endpoints/tank.toml` (`slopctl endpoint list` shows them). The token it
asks for is the `token` field in the server's descriptor; `slopctl paths endpoint`
there prints its [path](../reference/paths.md).

For a reverse proxy, include the path, as in `slopctl endpoint add demo
https://example.org/slopd-demo`; the proxy strips `/slopd-demo` from `/slopd-demo/api/…`
and `/slopd-demo/ws`. Its idle timeout must exceed 30 seconds (nginx: 60); see
[Pacing and liveness](../reference/api.md#pacing-and-liveness).

### Browser access

Browsers pair only over loopback or the HTTPS `SLOPD_WEB_URL`, never plain HTTP to a
LAN or overlay address. Either:

- Open `http://127.0.0.1:7719` through the SSH tunnel; for another bind address,
  forward it: `ssh -N -L 7719:100.101.102.103:7717 tank`.
- Behind an HTTPS proxy, set the daemon's `SLOPD_WEB_URL`, such as
  `https://slopworld.example.org/`, on a host name of its own: any other page or
  daemon on that origin can act as a paired browser, with root. A path such as
  `/slopworld/` works on an otherwise unused origin; the client resolves `api/`, `ws`,
  `pair` and `media/` relative to its page, so the proxy strips the prefix.

Then [pair](#open-the-client) with `slopctl --endpoint tank web pair`; the link uses
`SLOPD_WEB_URL` when set.

### Standalone CLI

An admin machine or CI runner needs only `slopctl` with `SLOPD_URL` and `SLOPD_TOKEN`
set, over an encrypted transport. Log commands read local logs.

## Next steps

<a id="updating"></a>
<a id="removing"></a>

Continue with the [Quickstart](../getting-started/quickstart.md). To update or remove
SlopWorld, see [Updates and uninstallation](../maintenance/updates.md).
