"""Standalone release installer; uses only Python's standard library.

Package managers own dependency resolution and system changes. After installing
slopd, the installer brings up the user's service: it reloads and starts the unit,
offers lingering, and prints the pairing link. Before removing slopd it stops the
service. Release packaging copies this file to install.py, so it must not import
checkout modules.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import pwd
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from curses import window

REPOSITORY = 'droserasprout/slopworld'
COMPONENTS = {
    'slopd': 'Native agent daemon (requires slopctl)',
    'slopctl': 'Command-line client',
    'slopworld': 'Desktop app',
}
MANAGERS = {'debian': 'apt', 'fedora': 'dnf', 'arch': 'pacman'}
DOCS = 'https://slopworld.space/docs'
TMUX_MINIMUM = (3, 7)
# The unit starts at once; the API answers after the daemon has opened its stores.
READY_TIMEOUT = 30.0
# Arch mirrors drop a package as soon as a newer one replaces it, so older lists name missing files.
STALE_LISTS_DAYS = 7
PACMAN_LISTS = Path('/var/lib/pacman/sync')
# Where every package puts slopd.service. A source install has its own copy under ~/.config.
PACKAGED_UNITS = ('/usr/lib/systemd/user/', '/lib/systemd/user/')


@dataclass(frozen=True)
class Host:
    distribution: str
    architecture: str
    name: str

    def asset(self, component: str, version: str) -> str:
        machine = 'x86_64' if self.architecture == 'amd64' else 'aarch64'
        suffix = {'debian': f'{self.architecture}.deb', 'fedora': f'{machine}.rpm', 'arch': f'{machine}.pkg.tar.zst'}
        return f'{component}-{version}-{suffix[self.distribution]}'

    def components(self) -> list[str]:
        # Arch Linux packages are x86_64 only; Debian and Fedora also ship arm64.
        shipped = self.architecture == 'amd64' or self.distribution != 'arch'
        return list(COMPONENTS) if shipped else []


def detect_host() -> Host:
    if (system := platform.system()) != 'Linux':
        raise ValueError(
            f'The SlopWorld daemon runs only on Linux, and this installer installs Linux packages; this is {system}.\n'
            'Run the daemon on a Linux machine you can reach, such as a server, a VM or a tailnet host,\n'
            'and use the web client in your browser here:\n'
            f'  {DOCS}/installation/linux.html#remote-connection'
        )
    release = platform.freedesktop_os_release()
    identifier = release.get('ID', '')
    families = {'debian': 'debian', 'ubuntu': 'debian', 'fedora': 'fedora', 'arch': 'arch'}
    # Prefer declared ancestry when several package managers are installed.
    identities = [identifier, *release.get('ID_LIKE', '').split()]
    distribution = next((families[name] for name in identities if name in families), None)
    if distribution is None:
        available = [family for family, manager in MANAGERS.items() if shutil.which(manager)]
        if len(available) != 1:
            raise ValueError('Cannot determine package manager: expected exactly one of apt, dnf, or pacman.')
        distribution = available[0]
    architecture = {'x86_64': 'amd64', 'aarch64': 'arm64', 'arm64': 'arm64'}.get(platform.machine())
    if architecture is None:
        raise ValueError(f'Unsupported architecture: {platform.machine()}')
    host = Host(distribution, architecture, release.get('PRETTY_NAME', identifier))
    if not host.components():
        raise ValueError('No release packages are available for this OS/architecture.')
    for executable in (
        MANAGERS[distribution],
        {'debian': 'dpkg-query', 'fedora': 'rpm', 'arch': 'pacman'}[distribution],
    ):
        if shutil.which(executable) is None:
            raise ValueError(f'Required command is missing: {executable}')
    return host


def installed_versions(host: Host) -> dict[str, str]:
    versions = {}
    for component in COMPONENTS:
        commands = {
            'debian': ['dpkg-query', '-W', '-f=${db:Status-Status}\t${Version}', component],
            'fedora': ['rpm', '-q', '--qf', '%{VERSION}-%{RELEASE}', component],
            'arch': ['pacman', '-Q', component],
        }
        result = subprocess.run(commands[host.distribution], capture_output=True, text=True, check=False)
        if result.returncode == 1:
            continue
        result.check_returncode()
        value = result.stdout.strip()
        if host.distribution == 'debian':
            status, value = value.split('\t', 1)
            if status != 'installed':
                continue
        elif host.distribution == 'arch':
            value = value.split(' ', 1)[1]
        versions[component] = value
    return versions


def release_version(requested: str | None) -> str:
    if requested is None:
        request = urllib.request.Request(
            f'https://api.github.com/repos/{REPOSITORY}/releases/latest',
            headers={'Accept': 'application/vnd.github+json', 'User-Agent': 'slopworld-installer'},
        )
        with urllib.request.urlopen(request, timeout=60) as response:
            requested = str(json.load(response)['tag_name'])
    version = requested.removeprefix('v')
    if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', version):
        raise ValueError('Expected a stable release version, such as 1.2.3 or v1.2.3.')
    return version


def component_action(component: str, selected: set[str], installed: dict[str, str]) -> str:
    if component in installed:
        action = 'install/update' if component in selected else 'REMOVE'
        return f'{action} (installed {installed[component]})'
    return 'install' if component in selected else 'not installed'


@dataclass(frozen=True)
class Plan:
    install: list[str]
    remove: list[str]


def plan_changes(host: Host, installed: dict[str, str], install: list[str], remove: list[str]) -> Plan:
    wanted, unwanted = set(install), set(remove)
    if wanted & unwanted:
        raise ValueError('A component cannot be both installed and removed.')
    if 'slopd' in wanted:
        if 'slopctl' in unwanted:
            raise ValueError('slopd requires slopctl; cannot remove its CLI.')
        wanted.add('slopctl')
    if wanted - set(host.components()):
        raise ValueError('Selected components have no release package for this architecture.')
    remaining = (set(installed) | wanted) - unwanted
    if 'slopd' in remaining and 'slopctl' in unwanted:
        raise ValueError('Remove slopd too before removing its required slopctl.')
    return Plan(
        [name for name in COMPONENTS if name in wanted],
        [name for name in COMPONENTS if name in unwanted and name in installed],
    )


def refresh_package_lists(host: Host, noninteractive: bool = False) -> bool:
    """Refresh apt's lists before anything reads them; return False when apt could not.

    dnf refreshes expired metadata by itself. pacman must not refresh alone: installing
    from new lists on an old system is a partial upgrade, which Arch does not support.
    """
    if host.distribution != 'debian':
        return True
    try:
        run_package_manager(['apt', 'update'], noninteractive)
    except subprocess.CalledProcessError as error:
        # 100 is apt's own failure, such as one broken third-party source; the lists
        # may still do. Anything else, such as a refused sudo, would fail again later.
        if error.returncode != 100:
            raise
        print('apt could not refresh its package lists; continuing with the lists on this machine.', flush=True)
        return False
    return True


def pacman_lists_age(directory: Path = PACMAN_LISTS) -> int | None:
    """Days since the newest repository change these lists know; None when there are no lists."""
    # pacman gives each list the server's modification time, not the download time.
    changed = [path.stat().st_mtime for path in directory.glob('*.db')]
    return max(0, int((time.time() - max(changed)) / 86400)) if changed else None


def stale_lists_notice(host: Host, directory: Path = PACMAN_LISTS) -> str | None:
    """Warn before a pacman transaction that old lists will probably break."""
    if host.distribution != 'arch':
        return None
    age = pacman_lists_age(directory)
    if age is not None and age < STALE_LISTS_DAYS:
        return None
    state = 'missing' if age is None else f'{age} days old'
    return (
        f"pacman's package lists are {state}, so it may not find or download what SlopWorld needs.\n"
        'If that happens, nothing is installed. Update the system, then run this installer again:\n'
        '  sudo pacman -Syu'
    )


def install_failure(host: Host, error: subprocess.CalledProcessError, refreshed: bool) -> str | None:
    """Say what to do about a failed install that old package lists may explain, else None."""
    if host.distribution == 'arch':
        return (
            f'pacman did not install the packages (exit status {error.returncode}).\n'
            'If it could not find or download a package above (for example "404" or "could not satisfy\n'
            'dependencies"), the package lists on this machine are out of date. Update the whole system,\n'
            'then run this installer again:\n'
            '  sudo pacman -Syu\n'
            'Do not use pacman -Sy alone: Arch does not support partial upgrades.'
        )
    if host.distribution == 'debian' and not refreshed:
        return (
            f'apt did not install the packages (exit status {error.returncode}), and it could not refresh its'
            ' package lists before that.\n'
            'Fix what this command reports, then run the installer again:\n'
            '  sudo apt update'
        )
    return None


def version_prefix(version: str) -> tuple[int, int] | None:
    """Read major.minor from a package version, past any Debian epoch."""
    match = re.match(r'(?:[0-9]+:)?([0-9]+)\.([0-9]+)', version.strip())
    return (int(match[1]), int(match[2])) if match else None


def tmux_problem(host: Host) -> str | None:
    """Explain where to get tmux 3.7 when apt cannot satisfy slopd's dependency, else None."""
    if host.distribution != 'debian':
        return None
    query = subprocess.run(
        ['dpkg-query', '-W', '-f=${db:Status-Status}\t${Version}', 'tmux'], capture_output=True, text=True, check=False
    )
    status, _, installed = query.stdout.partition('\t')
    if query.returncode == 0 and status == 'installed' and (version_prefix(installed) or (0, 0)) >= TMUX_MINIMUM:
        return None
    # apt resolves dependencies from candidates only; a lower-priority suite such
    # as backports needs an explicit install first.
    policy = subprocess.run(['apt-cache', 'policy', 'tmux'], capture_output=True, text=True, check=False)
    match = re.search(r'^\s*Candidate:\s*(\S+)', policy.stdout, re.MULTILINE)
    candidate = match[1] if match and match[1] != '(none)' else None
    if candidate and (version_prefix(candidate) or (0, 0)) >= TMUX_MINIMUM:
        return None
    lines = [f'slopd needs tmux 3.7 or newer; apt offers {candidate or "no tmux package"}.']
    if platform.freedesktop_os_release().get('VERSION_CODENAME') == 'trixie':
        lines += [
            'Debian 13 has it in trixie-backports. Install it from there, then run this installer again:',
            (
                "  echo 'deb https://deb.debian.org/debian trixie-backports main'"
                ' | sudo tee /etc/apt/sources.list.d/backports.list'
            ),
            '  sudo apt update',
            '  sudo apt install tmux/trixie-backports',
        ]
    else:
        lines.append(
            'Debian 13 has it in trixie-backports; Ubuntu 26.10, Debian testing and unstable have it in their'
            ' normal repositories. Older releases have no tmux 3.7 package.'
        )
    lines.append(f'See {DOCS}/installation/linux.html#debian--ubuntu (skip this check with --no-tmux-check).')
    return '\n'.join(lines)


def toggle_component(selected: set[str], component: str) -> None:
    if component == 'slopctl' and 'slopd' in selected:
        return
    if component in selected:
        selected.remove(component)
    else:
        selected.add(component)
    if 'slopd' in selected:
        selected.add('slopctl')


def select_components(host: Host, installed: dict[str, str], version: str) -> list[str] | None:
    if sys.stdin.isatty() and sys.stdout.isatty():
        try:
            import curses
        except ImportError:
            pass
        else:
            try:
                # wrapper restores terminal modes before downloads or errors.
                return curses.wrapper(select_terminal, host, installed, version)
            except curses.error:
                pass
    return select_numbered(host, installed, version)


def select_terminal(screen: window, host: Host, installed: dict[str, str], version: str) -> list[str] | None:
    import curses

    available = host.components()
    selected = set(installed).intersection(available)
    if 'slopd' in selected:
        selected.add('slopctl')
    cursor = 0
    screen.keypad(True)
    try:
        curses.curs_set(0)
    except curses.error:
        pass
    while True:
        screen.erase()
        height, width = screen.getmaxyx()
        lines = [f'{host.name} ({host.architecture}) - release {version}', '']
        for component in available:
            mark = 'x' if component in selected else ' '
            state = component_action(component, selected, installed)
            lines.append(f'[{mark}] {component}: {state} - {COMPONENTS[component]}')
        lines.extend(
            [
                '',
                'Up/Down: move  Space: toggle  Enter: apply  Q/Esc: cancel',
                'Unchecking installed components REMOVES them. slopd requires slopctl.',
            ]
        )
        for component in installed.keys() - set(available):
            lines.append(f'{component}: installed {installed[component]}; unavailable on this architecture')
        # Require enough room to keep every checkbox visible. Resize events redraw
        # without losing selection; tiny terminals still allow cancellation.
        fits = height >= len(lines) + 1 and width >= 40
        visible = lines if fits else ['Terminal too small; resize or press Q/Esc to cancel.']
        for row, line in enumerate(visible[: max(0, height - 1)]):
            if width > 1:
                screen.addnstr(row, 0, line, width - 1, curses.A_REVERSE if fits and row == cursor + 2 else 0)
        screen.refresh()
        key = screen.getch()
        if key in (27, ord('q'), ord('Q')):
            return None
        if not fits:
            continue
        if key == curses.KEY_UP:
            cursor = (cursor - 1) % len(available)
        elif key == curses.KEY_DOWN:
            cursor = (cursor + 1) % len(available)
        elif key == ord(' '):
            toggle_component(selected, available[cursor])
        elif key in (10, 13, curses.KEY_ENTER):
            return [component for component in available if component in selected]


def select_numbered(host: Host, installed: dict[str, str], version: str) -> list[str] | None:
    available = host.components()
    selected = set(installed).intersection(available)
    while True:
        if 'slopd' in selected:
            selected.add('slopctl')
        print(f'\n{host.name} ({host.architecture}) — release {version}')
        for index, component in enumerate(available, 1):
            mark = 'x' if component in selected else ' '
            state = component_action(component, selected, installed)
            print(f' {index}. [{mark}] {component:10} {COMPONENTS[component]} — {state}')
        for component in installed.keys() - set(available):
            print(f'     [-] {component}: installed {installed[component]}; no release package for this architecture')
        print('Enter component numbers to toggle; Enter to apply; q to cancel.')
        print('Unchecking installed components REMOVES them. Uncheck slopd before slopctl.')
        answer = input('> ').strip()
        if answer.lower() == 'q':
            return None
        if not answer:
            return [component for component in available if component in selected]
        numbers = answer.split()
        if not all(number.isdecimal() and 1 <= int(number) <= len(available) for number in numbers):
            print('Choose numbers from the list, separated by spaces.')
            continue
        for number in numbers:
            component = available[int(number) - 1]
            toggle_component(selected, component)


def download(url: str, destination: Path) -> None:
    request = urllib.request.Request(url, headers={'User-Agent': 'slopworld-installer'})
    with urllib.request.urlopen(request, timeout=60) as response, destination.open('wb') as output:
        shutil.copyfileobj(response, output)


def fetch_packages(host: Host, version: str, components: list[str], directory: Path) -> list[Path]:
    base = f'https://github.com/{REPOSITORY}/releases/download/v{version}'
    checksum_file = directory / 'SHA256SUMS'
    download(f'{base}/SHA256SUMS', checksum_file)
    checksums = {}
    for line in checksum_file.read_text().splitlines():
        digest, name = line.split('  ', 1)
        if not re.fullmatch(r'[a-f0-9]{64}', digest) or name in checksums:
            raise ValueError('Invalid release checksums.')
        checksums[name] = digest
    packages = []
    for component in components:
        name = host.asset(component, version)
        if name not in checksums:
            raise ValueError(f'Release has no checksum for {name}.')
        path = directory / name
        print(f'Downloading {name}…', flush=True)
        download(f'{base}/{name}', path)
        actual = hashlib.sha256()
        with path.open('rb') as stream:
            for chunk in iter(lambda: stream.read(1024 * 1024), b''):
                actual.update(chunk)
        if actual.hexdigest() != checksums[name]:
            raise ValueError(f'Checksum verification failed: {name}')
        packages.append(path)
    return packages


def run_package_manager(command: list[str], noninteractive: bool) -> None:
    if noninteractive:
        manager = command[0]
        command.append('--noconfirm' if manager == 'pacman' else '-y')
        if manager == 'apt':
            command.extend(['-o', 'Dpkg::Options::=--force-confdef', '-o', 'Dpkg::Options::=--force-confold'])
            command = ['env', 'DEBIAN_FRONTEND=noninteractive', *command]
    if os.geteuid() != 0:
        if shutil.which('sudo') is None:
            raise ValueError('sudo is required to change system packages.')
        command = ['sudo', *(['-n'] if noninteractive else []), *command]
    print(f'Running {shlex.join(command)}', flush=True)
    if noninteractive:
        subprocess.run(command, check=True, stdin=subprocess.DEVNULL)
    else:
        subprocess.run(command, check=True)


def install_packages(host: Host, packages: list[Path], noninteractive: bool = False) -> None:
    if packages:
        command = {'debian': ['apt', 'install'], 'fedora': ['dnf', 'install'], 'arch': ['pacman', '-U']}[
            host.distribution
        ]
        run_package_manager([*command, *map(str, packages)], noninteractive)


def remove_packages(host: Host, components: list[str], noninteractive: bool = False) -> None:
    if components:
        # Keep user configuration; no purge, recursive removal, or autoremove.
        command = {
            'debian': ['apt', 'remove'],
            'fedora': ['dnf', 'remove', '--setopt=clean_requirements_on_remove=False'],
            'arch': ['pacman', '-R'],
        }[host.distribution]
        run_package_manager([*command, *components], noninteractive)


@dataclass(frozen=True)
class Setup:
    """Post-install choices for slopd; each step can be skipped."""

    service: bool = True
    # None asks in the menu mode and only prints the command in CLI mode.
    linger: bool | None = None
    pair: bool = True
    interactive: bool = False


def setup_daemon(setup: Setup, updated: bool, linger_directory: Path = Path('/var/lib/systemd/linger')) -> bool:
    """Start, keep and pair the user's slopd; return False when a step failed.

    Every step is safe to repeat: a fresh install enables and starts the unit, an
    update restarts it when it runs and finishes a setup that failed before, and
    lingering and pairing are offered only while missing.
    """
    if os.geteuid() == 0:
        # A user service belongs to the account that runs it, never to root.
        print('Running as root, so the user service was not set up. As your normal user, run:')
        print('  systemctl --user daemon-reload\n  systemctl --user enable --now slopd.service')
        return True
    started = start_service(updated, setup.interactive) if setup.service else True
    ok = offer_linger(setup, linger_directory) and started
    if not started:
        print_next_steps(failed=True)
        return False
    running = systemctl('is-active', '--quiet', 'slopd.service').returncode == 0
    paired = running and setup.pair and pair_browser(updated)
    if running and setup.pair:
        ok = paired and ok
    print_next_steps(running, paired)
    return ok


def remove_daemon(host: Host, components: list[str], manage_service: bool, noninteractive: bool) -> bool:
    """Remove packages that include slopd, and its user service with them; return False on failure.

    The daemon stops first: once the unit file is gone, a reload by the package manager
    drops KillMode=process, and stopping slopd could then kill agents with it. Enablement
    changes only after the removal, so a failed one needs nothing but a start to undo.
    """
    root = os.geteuid() == 0
    manage_service = manage_service and not root
    unit = systemctl('show', '--property=FragmentPath', '--value', 'slopd.service') if manage_service else None
    if unit and unit.stdout.strip() and not unit.stdout.startswith(PACKAGED_UNITS):
        print(f'slopd.service is {unit.stdout.strip()}, not from the package, so it was left as it is.')
        manage_service = False
    state = service_state('is-active') if manage_service else ''
    stopped = state in ('active', 'activating', 'reloading')
    if stopped:
        print('Stopping slopd before its package is removed. Agents and shells keep running in tmux.')
        result = systemctl('stop', 'slopd.service')
        if result.returncode != 0:
            print(f'slopd did not stop: {result.stderr.strip() or result.returncode}', file=sys.stderr)
            print('Nothing was removed. Stop it with systemctl --user stop slopd.service first.', file=sys.stderr)
            return False
    try:
        remove_packages(host, components, noninteractive)
    except (KeyboardInterrupt, subprocess.CalledProcessError) as error:
        if stopped and systemctl('start', 'slopd.service').returncode == 0:
            print('slopd was stopped for the removal and is running again.')
        elif stopped:
            print('slopd was stopped for the removal and did not start again.')
            print_service_help()
        if isinstance(error, KeyboardInterrupt):
            raise
        print(f'The packages were not removed: exit status {error.returncode}.', file=sys.stderr)
        return False
    print('Package changes completed.')
    if root:
        print("Running as root, so the user's service was not touched. As the user who ran slopd, run:")
        print_service_cleanup()
    elif manage_service:
        remove_dangling_links()
        # No answer means no user manager to ask, for example in a shell opened with su.
        if not state or systemctl('daemon-reload').returncode != 0:
            print('Could not reach your systemd user manager. If slopd still runs, run in a login session:')
            print_service_cleanup()
            return False
    print_remaining_sessions()
    return True


def print_service_cleanup() -> None:
    # `systemctl disable` refuses a unit whose file is gone, so name the link.
    print('  systemctl --user stop slopd.service')
    print('  rm -f ~/.config/systemd/user/default.target.wants/slopd.service')
    print('  systemctl --user daemon-reload')


def remove_dangling_links() -> None:
    """Undo `systemctl --user enable` for a unit file that no longer exists."""
    units = Path(os.environ.get('XDG_CONFIG_HOME') or Path.home() / '.config') / 'systemd/user'
    for link in units.glob('*.wants/slopd.service'):
        if link.is_symlink() and not link.exists():
            link.unlink()
            print(f'Removed {link}')


def print_remaining_sessions() -> None:
    """Agents outlive the daemon in tmux; stopping them stays the user's decision."""
    socket = os.environ.get('SLOPD_TMUX_SOCKET') or 'slopworld'
    command = ['tmux', '-L', socket]
    if os.geteuid() == 0:
        print('Agents and shells keep running in tmux until that user stops them:')
    else:
        if shutil.which('tmux') is None:
            return
        sessions = subprocess.run([*command, 'list-sessions'], capture_output=True, text=True, check=False)
        if sessions.returncode != 0 or not (count := len(sessions.stdout.splitlines())):
            return
        print(f'Agents and shells still running in tmux: {count}. To stop them all:')
    print(f'  {shlex.join([*command, "kill-server"])}')


def systemctl(*arguments: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(['systemctl', '--user', *arguments], capture_output=True, text=True, check=False)


def service_state(query: str) -> str:
    """Answer `is-active` or `is-enabled` with systemd's word; empty when it gave none."""
    return systemctl(query, 'slopd.service').stdout.strip()


def daemon_ran_before() -> bool:
    """Whether slopd ever started for this user, or may have where this installer cannot see."""
    home = Path.home()
    config = Path(os.environ.get('XDG_CONFIG_HOME') or home / '.config') / 'slopworld'
    data = Path(os.environ.get('XDG_DATA_HOME') or home / '.local/share') / 'slopworld'
    # The daemon writes config.toml at its first start. slopctl alone writes only endpoints/.
    if (config / 'config.toml').exists() or data.exists():
        return True
    # Drop-ins and SLOPD_ variables can move both directories, and only a user who
    # already arranged this service has them.
    drop_ins = systemctl('show', '--property=DropInPaths', '--value', 'slopd.service').stdout.strip()
    return bool(drop_ins) or 'SLOPD_' in systemctl('show-environment').stdout or 'SLOPD_CONFIG_ROOT' in os.environ


def should_start(interactive: bool) -> bool:
    """Decide whether an update starts a daemon that is not running.

    A setup that never finished is finished. A daemon that has run and is now off was
    probably turned off on purpose, which looks the same from here, so ask or say how.
    """
    enabled, active = service_state('is-enabled'), service_state('is-active')
    if enabled.startswith('masked'):
        print('slopd is masked, so it was left off.')
        return False
    # systemd was told to run it and could not: the start failed, nobody stopped it.
    if enabled.startswith('enabled') and active in ('failed', 'activating'):
        return True
    if not daemon_ran_before():
        return True
    state = 'stopped' if enabled.startswith('enabled') else 'disabled'
    if interactive:
        return input(f'slopd is {state}. Enable and start it? [y/N] ').strip().lower() in ('y', 'yes')
    print(f'slopd is {state}, so it was left off. To enable and start it:')
    print('  systemctl --user enable --now slopd.service')
    return False


def run_service_step(*arguments: str) -> bool:
    print(f'Running systemctl --user {shlex.join(arguments)}', flush=True)
    result = systemctl(*arguments)
    if result.returncode != 0:
        print(f'systemctl failed: {result.stderr.strip() or result.returncode}')
        print_service_help()
    return result.returncode == 0


def start_service(updated: bool, interactive: bool = False) -> bool:
    """Start or restart slopd and wait for its answer; a daemon that is off on purpose is no failure."""
    if not run_service_step('daemon-reload'):
        return False
    since = int(time.time())
    if updated and service_state('is-active') in ('active', 'reloading'):
        # Only moves the daemon to the new binary; whether it is enabled stays as it was.
        if not run_service_step('try-restart', 'slopd.service') or not wait_until_ready(since):
            return False
        print('slopd restarted on the new version.')
        return True
    if updated and not should_start(interactive):
        return True
    if not run_service_step('enable', '--now', 'slopd.service') or not wait_until_ready(since):
        return False
    print('slopd is enabled and started; it starts again at each login.')
    return True


def wait_until_ready(since: int) -> bool:
    """Wait until the daemon that systemd just started answers; otherwise say why it did not.

    The unit is Type=simple, so systemd reports a start before slopd has opened its port,
    and Restart=on-failure keeps trying a daemon that exits. Another slopd that holds the
    port may answer in its place. So the same process must be there for two answers.
    """
    print('Waiting for slopd to answer…', flush=True)
    deadline = time.monotonic() + READY_TIMEOUT
    answered, error = '', ''
    processes = set()
    restarting = False
    while True:
        shown = systemctl('show', '--property=ActiveState', '--property=MainPID', 'slopd.service').stdout
        unit = dict(line.split('=', 1) for line in shown.splitlines() if '=' in line)
        state, process = unit.get('ActiveState', ''), unit.get('MainPID', '')
        # systemd gave up, or slopd exited without an error: no restart will follow.
        if state in ('failed', 'inactive'):
            print('slopd did not start: it exited.')
            break
        # A simple service is activating only while it waits for its next restart.
        restarting = restarting or state == 'activating'
        previous, answered = answered, ''
        if state == 'active':
            processes.add(process)
            output, error = run_slopctl('web', 'list')
            if output is not None:
                if process == previous:
                    return True
                answered = process
        if time.monotonic() >= deadline:
            if state == 'active' and not restarting and len(processes) == 1:
                print(f'slopd did not answer within {READY_TIMEOUT:.0f} seconds{f": {error}" if error else "."}')
            elif restarting or processes:
                print(f'slopd did not start within {READY_TIMEOUT:.0f} seconds: it keeps exiting.')
            else:
                print(f'slopd did not start within {READY_TIMEOUT:.0f} seconds.')
            break
        time.sleep(1)
    if reason := daemon_error(since):
        print(f'Its last error: {reason}')
    print_service_help()
    return False


def daemon_error(since: int) -> str | None:
    """The error slopd last exited with, from the user journal; None where that is not readable."""
    query = ['journalctl', '--user', '--unit', 'slopd.service', '--since', f'@{since}']
    try:
        journal = subprocess.run(
            [*query, '--output', 'cat', '--quiet', '--no-pager', '--lines', '100'],
            capture_output=True,
            text=True,
            check=False,
            timeout=5,
        ).stdout.splitlines()
    except (OSError, subprocess.TimeoutExpired):
        return None
    # slopd prints "Error: ...", then "Caused by:" with one indented line for each cause.
    start = max((index for index, line in enumerate(journal) if line.startswith('Error: ')), default=None)
    if start is None:
        return None
    parts = [journal[start].removeprefix('Error: ').strip()]
    for line in journal[start + 1 :]:
        if line.startswith(' ') and line.strip():
            parts.append(re.sub(r'^[0-9]+: ', '', line.strip()))
        elif line.strip() and line.strip() != 'Caused by:':
            break
    return ': '.join(parts)


def print_service_help() -> None:
    print('Find out why with:\n  slopctl logs\n  journalctl --user -u slopd.service')
    print('Start it yourself with:\n  systemctl --user daemon-reload\n  systemctl --user enable --now slopd.service')


def offer_linger(setup: Setup, directory: Path) -> bool:
    hint = linger_hint(directory)
    if hint is None or setup.linger is False:
        return True
    if setup.linger is None:
        if not setup.interactive:
            print(hint)
            return True
        # A machine without a graphical session is most likely reached over SSH,
        # where agents should outlive the connection.
        headless = not (os.environ.get('DISPLAY') or os.environ.get('WAYLAND_DISPLAY'))
        print(hint.split('\n', 1)[0])
        answer = input(f'Keep slopd and its agents running after you log out? [{"Y/n" if headless else "y/N"}] ')
        answer = answer.strip().lower()
        if not (answer in ('y', 'yes') if answer else headless):
            return True
    user = pwd.getpwuid(os.getuid()).pw_name
    # Polkit lets many users enable their own lingering; otherwise ask sudo.
    commands = [['loginctl', '--no-ask-password', 'enable-linger', user]]
    if shutil.which('sudo') is not None:
        commands.append(['sudo', *([] if setup.interactive else ['-n']), 'loginctl', 'enable-linger', user])
    for command in commands:
        print(f'Running {shlex.join(command)}', flush=True)
        if (
            subprocess.run(command, check=False, stdin=None if setup.interactive else subprocess.DEVNULL).returncode
            == 0
        ):
            print('Lingering is on: slopd starts at boot and keeps running after you log out.')
            return True
    print(f'Could not enable lingering. Run:\n  sudo loginctl enable-linger {shlex.quote(user)}')
    return False


def linger_hint(directory: Path = Path('/var/lib/systemd/linger')) -> str | None:
    """Explain lingering while it is off; enabling it needs privileges and stays the user's choice."""
    user = pwd.getpwuid(os.getuid()).pw_name
    if (directory / user).exists():
        return None
    # slopd and its tmux servers are user services: logind stops the user manager
    # shortly after the last session ends and does not start it at boot.
    return (
        'Lingering is off: slopd and its agents stop when you log out and start only at your next login.\n'
        'On a headless or remote host, keep them running with:\n'
        f'  sudo loginctl enable-linger {shlex.quote(user)}'
    )


def run_slopctl(*arguments: str) -> tuple[str | None, str]:
    """Ask this machine's daemon once; return slopctl's output, or None and its error."""
    # These two select another daemon, and a shell may export them for a remote one.
    environment = {name: value for name, value in os.environ.items() if name not in ('SLOPD_URL', 'SLOPD_TOKEN')}
    try:
        result = subprocess.run(
            ['slopctl', *arguments], capture_output=True, text=True, check=False, env=environment, timeout=10
        )
    except subprocess.TimeoutExpired:
        return None, 'no reply'
    return (result.stdout.strip(), '') if result.returncode == 0 else (None, result.stderr.strip())


def ask_daemon(*arguments: str, timeout: float = READY_TIMEOUT) -> tuple[str | None, str]:
    """Run slopctl until the API answers; return its output, or None and the last error."""
    deadline = time.monotonic() + timeout
    while True:
        output, error = run_slopctl(*arguments)
        if output is not None or time.monotonic() >= deadline:
            return output, error
        time.sleep(1)


def pair_browser(updated: bool = False) -> bool:
    """Print a pairing link once the API answers; a failed attempt issues no code.

    An update prints one only while no browser is paired: the run before it may have
    failed before it got here.
    """
    output, error = ask_daemon('web', 'list') if updated else ('', '')
    if output:
        return True
    if output is not None:
        output, error = ask_daemon('web', 'pair')
    if output is None:
        print(f'slopd did not answer within {READY_TIMEOUT:.0f} seconds: {error}')
        print_service_help()
        return False
    print('\nPair a browser: open this link within five minutes, or enter the code in the client.')
    print(output)
    return True


def print_next_steps(running: bool = False, paired: bool = False, failed: bool = False) -> None:
    print('\nNext steps:')
    if failed:
        print('  Fix the problem above, then run this installer again to finish the setup')
    else:
        if not running:
            print('  Start slopd: systemctl --user enable --now slopd.service')
        if not (running and paired):
            print('  Pair a browser: slopctl web pair, then open the printed link')
    print(f'  Quickstart: {DOCS}/getting-started/quickstart.html')
    print('  Daemon logs: slopctl logs')


def main() -> None:
    parser = argparse.ArgumentParser(
        description='Install, update, or remove SlopWorld components.',
        epilog='After installing slopd, the installer starts its user service, offers lingering and prints a '
        'pairing link. Setup flags apply with --install; the menu asks about lingering instead.',
    )
    parser.add_argument('--version', help='Release version (default: latest stable release)')
    parser.add_argument(
        '--install',
        nargs='+',
        choices=COMPONENTS,
        action='extend',
        default=[],
        help='Install/update these components without the menu; other components stay unchanged',
    )
    parser.add_argument(
        '--remove',
        nargs='+',
        choices=COMPONENTS,
        action='extend',
        default=[],
        help='Remove these components without the menu',
    )
    parser.add_argument('--no-tui', action='store_true', help='Require explicit --install or --remove actions')
    parser.add_argument(
        '--no-tmux-check',
        action='store_true',
        help='Do not check for tmux 3.7 before installing slopd on Debian/Ubuntu',
    )
    parser.add_argument(
        '--no-service', action='store_true', help='Do not reload, start, restart or stop the slopd user service'
    )
    linger = parser.add_mutually_exclusive_group()
    linger.add_argument(
        '--linger', action='store_true', default=None, help='Enable lingering so slopd runs without a login'
    )
    linger.add_argument(
        '--no-linger', dest='linger', action='store_false', default=None, help='Leave lingering unchanged'
    )
    parser.add_argument('--no-pair', action='store_true', help='Do not print a browser pairing link')
    args = parser.parse_args()
    explicit = len(sys.argv) > 1
    if explicit and not (args.install or args.remove):
        parser.error('CLI mode requires --install or --remove; run without arguments for the menu')
    host = detect_host()
    installed = installed_versions(host)
    version = ''
    if explicit:
        plan = plan_changes(host, installed, args.install, args.remove)
    else:
        version = release_version(args.version)
        selected = select_components(host, installed, version)
        if selected is None:
            print('Cancelled. Nothing changed.')
            return
        remove = [name for name in host.components() if name in installed and name not in selected]
        plan = plan_changes(host, installed, selected, remove)
    if not plan.install and not plan.remove:
        print('Nothing to change.')
        return
    print('Install/update: ' + (', '.join(plan.install) or 'none'))
    print('Remove: ' + (', '.join(plan.remove) or 'none'))
    # The tmux check and the installation both read the package lists, so refresh them first.
    refreshed = refresh_package_lists(host, explicit) if plan.install else True
    # Preflight before any download, so an unsatisfiable dependency installs nothing.
    if 'slopd' in plan.install and not args.no_tmux_check and (problem := tmux_problem(host)):
        if not refreshed:
            problem += '\napt could not refresh its package lists, so this may be wrong. Fix: sudo apt update'
        raise ValueError(problem)
    if plan.install and (notice := stale_lists_notice(host)):
        print(notice)
    # Verify and install before removing anything. Failed downloads/installations
    # must not trigger removals. Package transactions are not jointly atomic.
    if plan.install:
        version = version or release_version(args.version)
        with tempfile.TemporaryDirectory(prefix='slopworld-', dir='/tmp') as temporary:
            packages = fetch_packages(host, version, plan.install, Path(temporary))
            try:
                install_packages(host, packages, explicit)
            except subprocess.CalledProcessError as error:
                if (advice := install_failure(host, error, refreshed)) is None:
                    raise
                raise ValueError(advice) from error
    if 'slopd' in plan.remove:
        if not remove_daemon(host, plan.remove, not args.no_service, explicit):
            sys.exit(1)
    else:
        remove_packages(host, plan.remove, explicit)
        print('Package changes completed.')
    if 'slopd' in plan.install:
        setup = Setup(not args.no_service, args.linger, not args.no_pair, not explicit)
        if not setup_daemon(setup, updated='slopd' in installed):
            print('Packages are installed, but daemon setup did not finish.', file=sys.stderr)
            sys.exit(1)
    else:
        print(f'{DOCS}/installation/linux.html')


def connect_piped_terminal() -> None:
    # Python has consumed the script from the pipe. Reconnect fd 0 as well as
    # Python input so curses and package-manager subprocesses share the terminal.
    if sys.argv == ['-']:
        with Path('/dev/tty').open(encoding='utf-8') as terminal:
            os.dup2(terminal.fileno(), 0)


if __name__ == '__main__':
    try:
        connect_piped_terminal()
        main()
    except (KeyboardInterrupt, EOFError):
        print('\nCancelled.', file=sys.stderr)
        sys.exit(130)
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        print(f'Installation failed: {error}', file=sys.stderr)
        sys.exit(1)
