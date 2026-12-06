# Updates and uninstallation

These steps apply to SlopWorld installed through your package manager.
For container updates, see [Sidecar mode](../installation/sidecar.md).
For a source checkout, see [Build from source](../development/build.md).

## Updating

See the [Changelog](../resources/changelog.md) for changes in each release.

Download the new packages for your installed components and follow the
[package installation](../installation/linux.md#get-binaries) steps. Then reload and
restart the daemon as your normal user:

```sh
systemctl --user daemon-reload
systemctl --user try-restart slopd.service
```

Your existing agent/shell sessions in tmux keep running.

## Removing

To remove the daemon, close all tmux sessions and stop the daemon.
On CLI-only machines, run only the package step:

```sh
# Disable daemon
systemctl --user disable --now slopd.service

# Uninstall package

## Debian / Ubuntu
sudo apt remove slopd slopctl

## Arch
sudo pacman -R slopd slopctl

## Fedora
sudo dnf remove slopd slopctl
```

Add `slopworld` to the package list if you installed the desktop app.

Per-user configuration and sessions are preserved; see [Paths and files](../reference/paths.md).
