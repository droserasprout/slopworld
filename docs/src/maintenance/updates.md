# Updates and uninstallation

These steps cover the installer and distribution packages. For the container
daemon, see [Update](../installation/sidecar.md#update) in the sidecar guide; for a
source checkout, see [Build from source](../development/build.md).

## Updating

See the [Changelog](../resources/changelog.md) for changes in each release.

If you installed with the [installer](../installation/linux.md#interactive-installer),
run it again. Installed components are preselected; press Enter to update them.
Without the menu, name the components to update:

```sh
python3 install.py --install slopd
```

The installer then reloads the user units and restarts the daemon if it is
running; a stopped daemon stays stopped. Add `--no-service` to skip this.

Otherwise, download the new packages and follow the
[package installation](../installation/linux.md#get-binaries) steps. The package
manager does not restart the daemon; do it as your normal user:

```sh
systemctl --user daemon-reload
systemctl --user try-restart slopd.service
```

Agent and shell sessions in tmux keep running their current processes. Restart an
agent from the sidebar to start it under the updated daemon.

A browser tab left open across the update shows **Update available · Reload** in the
status bar. If the tab then fails to load a part of the old client, such as the code
editor, it reloads by itself, unless something holds unsaved changes; then save them
and click **Reload**.

## Removing

Stopping or removing the daemon leaves tmux, and every agent and shell in it,
running. Stop them first: stop each agent and shell from the sidebar, or end the
SlopWorld tmux server with:

```sh
tmux -L slopworld kill-server
```

If the daemon runs with `SLOPD_TMUX_SOCKET`, pass that name to `-L` instead.
On CLI-only machines, skip this and the next step.

Then disable the daemon:

```sh
systemctl --user disable --now slopd.service
```

Remove the packages with the installer
([without the menu](../installation/linux.md#without-the-menu)):

```sh
python3 install.py --remove slopd slopctl
```

Or with your package manager:

```sh
# Debian / Ubuntu
sudo apt remove slopd slopctl

# Arch
sudo pacman -R slopd slopctl

# Fedora
sudo dnf remove slopd slopctl
```

Add `slopworld` to the package list if you installed the desktop app. After
removal, run `systemctl --user daemon-reload`.

Per-user configuration and sessions are preserved; see [Paths and files](../reference/paths.md).
