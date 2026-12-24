# Updates and uninstallation

Sidecar: see [Update](../installation/sidecar.md#update). Source checkout: see
[Build from source](../development/build.md).

## Updating

See the [Changelog](../resources/changelog.md). Rerun the
[installer](../installation/linux.md#interactive-installer) and press Enter, or:

```sh
python3 install.py --install slopd
```

It restarts a running daemon (`--no-service` skips that). After a
[manual package install](../installation/linux.md#get-binaries), restart it yourself:

```sh
systemctl --user daemon-reload
systemctl --user try-restart slopd.service
```

Agents and shells keep running their old processes. Restart an agent with **Agent:
Restart** in the command palette, or **Stop** and **Start** in the agent list. **Stop**
a host shell and open a new one.
Open tabs mark the host in the top bar (on a phone, in the agent list) and offer
**Update available · Reload** in its menu. They reload themselves if old client code fails
to load, unless changes are unsaved.

## Removing

The daemon leaves tmux, agents and shells running. On its host, stop them from the
sidebar or end tmux (pass `SLOPD_TMUX_SOCKET` to `-L` if set), then disable it:

```sh
tmux -L slopworld kill-server
systemctl --user disable --now slopd.service
```

Remove the packages, adding `slopworld` for the desktop app:

```sh
python3 install.py --remove slopd slopctl
sudo apt remove slopd slopctl      # Debian / Ubuntu
sudo pacman -R slopd slopctl       # Arch
sudo dnf remove slopd slopctl      # Fedora
```

Then run `systemctl --user daemon-reload`. Configuration and sessions stay; see
[Paths and files](../reference/paths.md).
