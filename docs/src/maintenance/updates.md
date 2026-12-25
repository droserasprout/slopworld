# Updates and uninstallation

This page is about installed packages. For the others, see [updating a
sidecar](../installation/sidecar.md#update) and [building from
source](../development/build.md).

## Updating

Check the [Changelog](../resources/changelog.md), then run the
[installer](../installation/linux.md#interactive-installer) again and press Enter. Without
the menu:

```sh
python3 install.py --install slopd
```

It restarts the daemon if it was running. Agents and shells keep running. A daemon you stopped
or disabled stays off unless you say otherwise.

If you [install packages yourself](../installation/linux.md#get-binaries), restart the
daemon afterwards:

```sh
systemctl --user daemon-reload
systemctl --user try-restart slopd.service
```

Open browser tabs show a mark on the daemon's host in the top bar, or in the agent list on a
phone. Choose **Update available · Reload** in its menu. A tab that no longer works with the
new version reloads by itself, unless you have unsaved changes.

Agents and shells that were running still use what they were started with. Restart an agent,
or stop a host shell and open a new one, to move it to the new version.

## Removing

Stop your agents and shells first. They run in tmux and outlive the daemon, and nothing below
stops them for you. To stop them all at once:

```sh
tmux -L slopworld kill-server
```

If you set `SLOPD_TMUX_SOCKET`, use its value instead of `slopworld`.

Then run the [installer](../installation/linux.md#interactive-installer) again and uncheck the
components, or name them. If you have the desktop app, add `slopworld`.

```sh
python3 install.py --remove slopd slopctl
```

The installer also stops the daemon and removes the link that starts it at login. If you run
it as root, it cannot do that for your user and prints the commands instead.

With your package manager, disable the daemon yourself before you remove the packages:

```sh
systemctl --user disable --now slopd.service
sudo apt remove slopd slopctl      # Debian / Ubuntu
sudo pacman -R slopd slopctl       # Arch
sudo dnf remove slopd slopctl      # Fedora
systemctl --user daemon-reload
```

Your configuration, agents and boards stay on disk. To delete them too, remove the
directories listed in [Paths and files](../reference/paths.md).
