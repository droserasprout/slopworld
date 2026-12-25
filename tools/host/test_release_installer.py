"""Exercise installer boundaries without network access or system installation."""

import contextlib
import hashlib
import io
import os
import shlex
import subprocess
import sys
import time
from collections.abc import Iterator
from contextlib import AbstractContextManager
from pathlib import Path
from unittest.mock import patch

import pytest

from tools.host import release_installer as installer


def test_piped_menu_reconnects_subprocess_input_to_terminal() -> None:
    with (
        patch.object(sys, 'argv', ['-']),
        patch.object(Path, 'open') as terminal,
        patch('tools.host.release_installer.os.dup2') as duplicate,
    ):
        terminal.return_value.__enter__.return_value.fileno.return_value = 7
        installer.connect_piped_terminal()
    terminal.assert_called_once_with(encoding='utf-8')
    duplicate.assert_called_once_with(7, 0)


@pytest.mark.parametrize('arguments', [['install.py'], ['-', '--install', 'slopctl'], ['-', '--help']])
def test_file_and_explicit_invocations_preserve_input(arguments: list[str]) -> None:
    with patch.object(sys, 'argv', arguments), patch.object(Path, 'open') as terminal:
        installer.connect_piped_terminal()
    terminal.assert_not_called()


@pytest.mark.parametrize(
    'identifier,machine,distribution,components',
    [
        ('ubuntu', 'x86_64', 'debian', list(installer.COMPONENTS)),
        ('arch', 'x86_64', 'arch', list(installer.COMPONENTS)),
        ('debian', 'aarch64', 'debian', list(installer.COMPONENTS)),
        ('fedora', 'aarch64', 'fedora', list(installer.COMPONENTS)),
    ],
)
def test_host_selects_only_shipped_components(
    identifier: str, machine: str, distribution: str, components: list[str]
) -> None:
    with (
        patch('tools.host.release_installer.platform.system', return_value='Linux'),
        patch('tools.host.release_installer.platform.machine', return_value=machine),
        patch('tools.host.release_installer.platform.freedesktop_os_release', return_value={'ID': identifier}),
        patch('tools.host.release_installer.shutil.which', return_value='/usr/bin/tool'),
    ):
        host = installer.detect_host()
    assert host.distribution == distribution
    assert host.components() == components


@pytest.mark.parametrize(
    'system,identifier,machine',
    [
        ('Darwin', 'arch', 'x86_64'),
        ('Linux', 'arch', 'aarch64'),
        ('Linux', 'unknown', 'x86_64'),
        ('Linux', 'debian', 'riscv64'),
    ],
)
def test_unsupported_hosts_fail_before_package_queries(system: str, identifier: str, machine: str) -> None:
    with (
        patch('tools.host.release_installer.platform.system', return_value=system),
        patch('tools.host.release_installer.platform.machine', return_value=machine),
        patch('tools.host.release_installer.platform.freedesktop_os_release', return_value={'ID': identifier}),
        patch('tools.host.release_installer.shutil.which', return_value=None),
        pytest.raises(ValueError),
    ):
        installer.detect_host()


@pytest.mark.parametrize(
    'distribution,output', [('debian', 'installed\t1.2.3-1'), ('fedora', '1.2.3-1'), ('arch', 'slopd 1.2.3-1')]
)
def test_installed_and_absent_packages(distribution: str, output: str) -> None:
    results = [subprocess.CompletedProcess([], 0, output)] + [subprocess.CompletedProcess([], 1, '')] * (
        len(installer.COMPONENTS) - 1
    )
    with patch('tools.host.release_installer.subprocess.run', side_effect=results):
        assert installer.installed_versions(installer.Host(distribution, 'amd64', 'Host')) == {'slopd': '1.2.3-1'}


def test_removed_debian_package_is_not_installed() -> None:
    result = subprocess.CompletedProcess([], 0, 'config-files\t1.2.3-1')
    with patch('tools.host.release_installer.subprocess.run', return_value=result):
        assert installer.installed_versions(installer.Host('debian', 'amd64', 'Host')) == {}


def test_query_failure_is_not_treated_as_absence() -> None:
    with (
        patch('tools.host.release_installer.subprocess.run', return_value=subprocess.CompletedProcess([], 2, '')),
        pytest.raises(subprocess.CalledProcessError),
    ):
        installer.installed_versions(installer.Host('debian', 'amd64', 'Host'))


@pytest.mark.parametrize(
    'answers,expected',
    [(['1', ''], ['slopd', 'slopctl']), (['2', ''], ['slopctl']), (['invalid', '99', 'q'], None), ([''], [])],
)
def test_checkboxes_and_required_cli(answers: list[str], expected: list[str] | None) -> None:
    with patch('builtins.input', side_effect=answers):
        assert installer.select_components(installer.Host('debian', 'amd64', 'Host'), {}, '1.2.3') == expected


def test_installed_components_can_all_be_unchecked() -> None:
    with patch('builtins.input', side_effect=['2', '']):
        assert (
            installer.select_components(installer.Host('debian', 'amd64', 'Host'), {'slopctl': '1.0.0'}, '1.2.3') == []
        )


@pytest.mark.parametrize('version', ['../../bad', 'v1.2.3/extra', 'latest', '1.2.3-preview'])
def test_version_cannot_inject_paths(version: str) -> None:
    with pytest.raises(ValueError):
        installer.release_version(version)


@pytest.mark.parametrize('damage', ['', 'missing', 'corrupt', 'network'])
def test_download_failures_prevent_any_install_and_clean_temporary_files(damage: str) -> None:
    host = installer.Host('debian', 'amd64', 'Host')
    names = [host.asset(component, '1.2.3') for component in ('slopd', 'slopctl')]
    payload = b'package bytes'
    digest = hashlib.sha256(payload).hexdigest()
    paths: list[Path] = []

    def download(url: str, path: Path) -> None:
        assert '/releases/download/v1.2.3/' in url
        paths.append(path)
        if path.name == 'SHA256SUMS':
            path.write_text(''.join(f'{digest}  {name}\n' for name in (names[:1] if damage == 'missing' else names)))
        elif path.name == names[-1] and damage == 'network':
            raise OSError('connection lost')
        else:
            path.write_bytes(b'corrupted' if damage == 'corrupt' else payload)

    with (
        patch('tools.host.release_installer.sys.argv', ['install.py']),
        patch.object(installer, 'release_version', return_value='1.2.3'),
        patch.object(installer, 'detect_host', return_value=host),
        patch.object(installer, 'installed_versions', return_value={}),
        patch.object(installer, 'select_components', return_value=['slopd', 'slopctl']),
        patch.object(installer, 'download', side_effect=download),
        patch.object(installer, 'install_packages') as install,
        patch.object(installer, 'refresh_package_lists', return_value=True),
        patch.object(installer, 'tmux_problem', return_value=None),
        patch.object(installer, 'setup_daemon', return_value=True),
    ):
        if damage:
            with pytest.raises((ValueError, OSError)):
                installer.main()
            install.assert_not_called()
        else:
            installer.main()
            assert [path.name for path in install.call_args.args[1]] == names
    assert paths and all(not path.parent.exists() for path in paths)


@pytest.mark.parametrize(
    'distribution,command', [('debian', ['apt', 'install']), ('fedora', ['dnf', 'install']), ('arch', ['pacman', '-U'])]
)
def test_all_packages_install_in_one_interactive_transaction(distribution: str, command: list[str]) -> None:
    packages = [Path('/tmp/download/slopd'), Path('/tmp/download/slopctl')]
    with (
        patch('tools.host.release_installer.os.geteuid', return_value=1000),
        patch('tools.host.release_installer.shutil.which', return_value='/usr/bin/sudo'),
        patch('tools.host.release_installer.subprocess.run') as run,
    ):
        installer.install_packages(installer.Host(distribution, 'amd64', 'Host'), packages)
    run.assert_called_once_with(['sudo', *command, *map(str, packages)], check=True)


def test_cancel_does_not_download_or_install() -> None:
    with (
        patch('tools.host.release_installer.sys.argv', ['install.py']),
        patch.object(installer, 'release_version', return_value='1.2.3'),
        patch.object(installer, 'detect_host', return_value=installer.Host('debian', 'amd64', 'Host')),
        patch.object(installer, 'installed_versions', return_value={}),
        patch('builtins.input', return_value='q'),
        patch.object(installer, 'fetch_packages') as fetch,
        patch.object(installer, 'install_packages') as install,
    ):
        installer.main()
    fetch.assert_not_called()
    install.assert_not_called()


def test_latest_release_resolves_once_to_a_stable_version() -> None:
    with patch(
        'tools.host.release_installer.urllib.request.urlopen', return_value=io.BytesIO(b'{"tag_name":"v1.2.3"}')
    ) as request:
        assert installer.release_version(None) == '1.2.3'
    assert request.call_args.args[0].full_url.endswith('/releases/latest')


def test_download_streams_response_to_file(tmp_path: Path) -> None:
    destination = tmp_path / 'package'
    with patch('tools.host.release_installer.urllib.request.urlopen', return_value=io.BytesIO(b'package')):
        installer.download('https://github.com/example', destination)
    assert destination.read_bytes() == b'package'


def test_failed_install_cleans_downloads_and_propagates_failure(tmp_path: Path) -> None:
    directories: list[Path] = []

    def fetch(host: installer.Host, version: str, components: list[str], directory: Path) -> list[Path]:
        directories.append(directory)
        package = directory / 'package.deb'
        package.write_bytes(b'package')
        return [package]

    with (
        patch('tools.host.release_installer.sys.argv', ['install.py']),
        patch.object(installer, 'release_version', return_value='1.2.3'),
        patch.object(installer, 'detect_host', return_value=installer.Host('debian', 'amd64', 'Host')),
        patch.object(installer, 'installed_versions', return_value={}),
        patch.object(installer, 'select_components', return_value=['slopctl']),
        patch.object(installer, 'fetch_packages', side_effect=fetch),
        patch.object(installer, 'refresh_package_lists', return_value=True),
        patch.object(installer, 'install_packages', side_effect=subprocess.CalledProcessError(1, ['apt'])),
        pytest.raises(subprocess.CalledProcessError),
    ):
        installer.main()
    assert directories and not directories[0].exists()


def test_release_entry_point_runs_without_checkout_or_site_packages(tmp_path: Path) -> None:
    script = tmp_path / 'install.py'
    script.write_bytes(Path(installer.__file__).read_bytes())
    result = subprocess.run(
        [sys.executable, '-I', '-S', str(script), '--help'],
        cwd=tmp_path,
        capture_output=True,
        text=True,
        check=True,
    )
    assert '--version' in result.stdout


@pytest.mark.parametrize(
    'release,commands,expected',
    [
        ({'ID': 'cachyos', 'ID_LIKE': 'arch'}, ['pacman', 'apt'], 'arch'),
        ({'ID': 'cachyos'}, ['pacman'], 'arch'),
        ({'ID': 'derivative', 'ID_LIKE': 'ubuntu debian'}, ['apt', 'dpkg-query', 'pacman'], 'debian'),
        ({'ID': 'derivative'}, ['dnf', 'rpm'], 'fedora'),
        ({'ID': 'derivative'}, ['apt', 'dpkg-query'], 'debian'),
    ],
)
def test_derivatives_use_ancestry_or_available_package_manager(
    release: dict[str, str], commands: list[str], expected: str
) -> None:
    with (
        patch('tools.host.release_installer.platform.system', return_value='Linux'),
        patch('tools.host.release_installer.platform.machine', return_value='x86_64'),
        patch('tools.host.release_installer.platform.freedesktop_os_release', return_value=release),
        patch(
            'tools.host.release_installer.shutil.which',
            side_effect=lambda name: f'/usr/bin/{name}' if name in commands else None,
        ),
    ):
        assert installer.detect_host().distribution == expected


@pytest.mark.parametrize('commands', [[], ['apt', 'dnf'], ['apt']])
def test_unknown_hosts_require_unambiguous_manager_and_query_tool(commands: list[str]) -> None:
    with (
        patch('tools.host.release_installer.platform.system', return_value='Linux'),
        patch('tools.host.release_installer.platform.machine', return_value='x86_64'),
        patch('tools.host.release_installer.platform.freedesktop_os_release', return_value={'ID': 'unknown'}),
        patch(
            'tools.host.release_installer.shutil.which',
            side_effect=lambda name: f'/usr/bin/{name}' if name in commands else None,
        ),
        pytest.raises(ValueError),
    ):
        installer.detect_host()


@pytest.mark.parametrize(
    'keys,expected',
    [
        (['space', 'enter'], ['slopd', 'slopctl']),
        (['down', 'space', 'enter'], ['slopctl']),
        (['up', 'space', 'enter'], ['slopworld']),
        (['down', 'space', 'space', 'enter'], []),
        (['space', 'escape'], None),
    ],
)
def test_terminal_navigation_selection_and_cancellation(keys: list[str], expected: list[str] | None) -> None:
    import curses
    from unittest.mock import MagicMock

    codes = {'down': curses.KEY_DOWN, 'up': curses.KEY_UP, 'space': ord(' '), 'enter': 10, 'escape': 27}
    screen = MagicMock()
    screen.getmaxyx.return_value = (24, 120)
    screen.getch.side_effect = [codes[key] for key in keys]
    with patch('curses.curs_set'):
        assert installer.select_terminal(screen, installer.Host('arch', 'amd64', 'CachyOS'), {}, '1.2.3') == expected
    screen.keypad.assert_called_once_with(True)


def test_terminal_resize_preserves_selection_and_blocks_hidden_confirmation() -> None:
    import curses
    from unittest.mock import MagicMock

    screen = MagicMock()
    screen.getmaxyx.side_effect = [(24, 120), (2, 10), (24, 120)]
    screen.getch.side_effect = [ord(' '), 10, curses.KEY_ENTER]
    with patch('curses.curs_set'):
        assert installer.select_terminal(screen, installer.Host('arch', 'amd64', 'CachyOS'), {}, '1.2.3') == [
            'slopd',
            'slopctl',
        ]


def test_terminal_initialization_failure_uses_numbered_fallback() -> None:
    import curses

    with (
        patch('tools.host.release_installer.sys.stdin.isatty', return_value=True),
        patch('tools.host.release_installer.sys.stdout.isatty', return_value=True),
        patch('curses.wrapper', side_effect=curses.error('no terminal')),
        patch('builtins.input', side_effect=['1', '']),
    ):
        assert installer.select_components(installer.Host('arch', 'amd64', 'CachyOS'), {}, '1.2.3') == [
            'slopd',
            'slopctl',
        ]


@pytest.mark.parametrize('answer,removed', [('2', ['slopctl']), ('q', [])])
def test_unchecking_installed_package_removes_it_but_cancel_does_not(answer: str, removed: list[str]) -> None:
    with (
        patch('tools.host.release_installer.sys.argv', ['install.py']),
        patch.object(installer, 'release_version', return_value='1.2.3'),
        patch.object(installer, 'detect_host', return_value=installer.Host('arch', 'amd64', 'Host')),
        patch.object(installer, 'installed_versions', return_value={'slopctl': '1.0.0'}),
        patch('builtins.input', side_effect=[answer, '']),
        patch.object(installer, 'fetch_packages') as fetch,
        patch.object(installer, 'remove_packages') as remove,
    ):
        installer.main()
    fetch.assert_not_called()
    if removed:
        assert remove.call_args.args[1] == removed
    else:
        remove.assert_not_called()


@pytest.mark.parametrize(
    'wanted,unwanted,expected',
    [
        (['slopd'], [], installer.Plan(['slopd', 'slopctl'], [])),
        ([], ['slopd', 'slopctl'], installer.Plan([], ['slopd', 'slopctl'])),
    ],
)
def test_cli_plan_dependencies_and_absent_removals(
    wanted: list[str], unwanted: list[str], expected: installer.Plan
) -> None:
    assert (
        installer.plan_changes(
            installer.Host('arch', 'amd64', 'Host'), {'slopd': '1', 'slopctl': '1'}, wanted, unwanted
        )
        == expected
    )


@pytest.mark.parametrize('wanted,unwanted', [(['slopd'], ['slopctl']), ([], ['slopctl']), (['slopctl'], ['slopctl'])])
def test_invalid_dependency_or_conflicting_actions_fail(wanted: list[str], unwanted: list[str]) -> None:
    with pytest.raises(ValueError):
        installer.plan_changes(
            installer.Host('arch', 'amd64', 'Host'), {'slopd': '1', 'slopctl': '1'}, wanted, unwanted
        )


@pytest.mark.parametrize('arguments', [['--no-tui'], ['--version', '1.2.3'], ['--yes']])
def test_noninteractive_mode_requires_explicit_actions(arguments: list[str]) -> None:
    with patch('tools.host.release_installer.sys.argv', ['install.py', *arguments]), pytest.raises(SystemExit) as error:
        installer.main()
    assert error.value.code == 2


def test_cli_removal_is_offline_and_never_opens_menu() -> None:
    with (
        patch('tools.host.release_installer.sys.argv', ['install.py', '--remove', 'slopd']),
        patch.object(installer, 'detect_host', return_value=installer.Host('arch', 'amd64', 'Host')),
        patch.object(installer, 'installed_versions', return_value={'slopd': '1.0.0', 'slopctl': '1.0.0'}),
        patch.object(installer, 'release_version') as release,
        patch.object(installer, 'select_components') as menu,
        patch.object(installer, 'remove_packages') as remove,
        patch('tools.host.release_installer.subprocess.run', side_effect=UserManager(active=False).run),
    ):
        installer.main()
    release.assert_not_called()
    menu.assert_not_called()
    assert remove.call_args.args[1:] == (['slopd'], True)


@pytest.mark.parametrize('failure', ['', 'fetch', 'install', 'remove'])
def test_mixed_cli_changes_install_before_removal_and_propagate_failure(failure: str) -> None:
    stages: list[str] = []

    def stage(name: str) -> None:
        stages.append(name)
        if failure == name:
            raise OSError(name)

    def fetch(host: installer.Host, version: str, components: list[str], directory: Path) -> list[Path]:
        stage('fetch')
        return [directory / 'package']

    with (
        patch(
            'tools.host.release_installer.sys.argv',
            ['install.py', '--install', 'slopctl', '--remove', 'slopd', '--version', '1.2.3'],
        ),
        patch.object(installer, 'detect_host', return_value=installer.Host('arch', 'amd64', 'Host')),
        patch.object(installer, 'installed_versions', return_value={'slopd': '1.0.0'}),
        patch.object(installer, 'fetch_packages', side_effect=fetch),
        patch.object(installer, 'install_packages', side_effect=lambda *args: stage('install')),
        patch.object(installer, 'remove_packages', side_effect=lambda *args: stage('remove')),
        patch('tools.host.release_installer.subprocess.run', side_effect=UserManager(active=False).run),
    ):
        if failure:
            with pytest.raises(OSError):
                installer.main()
        else:
            installer.main()
    expected = ['fetch', 'install', 'remove']
    assert stages == (expected[: expected.index(failure) + 1] if failure else expected)


@pytest.mark.parametrize(
    'distribution,command',
    [
        ('arch', ['pacman', '-R', 'slopd', 'slopctl', '--noconfirm']),
        (
            'debian',
            [
                'env',
                'DEBIAN_FRONTEND=noninteractive',
                'apt',
                'remove',
                'slopd',
                'slopctl',
                '-y',
                '-o',
                'Dpkg::Options::=--force-confdef',
                '-o',
                'Dpkg::Options::=--force-confold',
            ],
        ),
        ('fedora', ['dnf', 'remove', '--setopt=clean_requirements_on_remove=False', 'slopd', 'slopctl', '-y']),
    ],
)
def test_removal_uses_package_manager_without_purging_or_autoremoving(distribution: str, command: list[str]) -> None:
    with (
        patch('tools.host.release_installer.os.geteuid', return_value=0),
        patch('tools.host.release_installer.subprocess.run') as run,
    ):
        installer.remove_packages(
            installer.Host(distribution, 'amd64', 'Host'), ['slopd', 'slopctl'], noninteractive=True
        )
    run.assert_called_once_with(command, check=True, stdin=subprocess.DEVNULL)


def test_cli_install_never_prompts_for_sudo_or_package_input() -> None:
    with (
        patch('tools.host.release_installer.os.geteuid', return_value=1000),
        patch('tools.host.release_installer.shutil.which', return_value='/usr/bin/sudo'),
        patch('tools.host.release_installer.subprocess.run') as run,
    ):
        installer.install_packages(installer.Host('arch', 'amd64', 'Host'), [Path('/tmp/package')], noninteractive=True)
    run.assert_called_once_with(
        ['sudo', '-n', 'pacman', '-U', '/tmp/package', '--noconfirm'], check=True, stdin=subprocess.DEVNULL
    )


def test_linger_hint_names_the_command_only_while_lingering_is_off(tmp_path: Path) -> None:
    with patch('tools.host.release_installer.pwd.getpwuid') as user:
        user.return_value.pw_name = 'ada'
        hint = installer.linger_hint(tmp_path)
        assert hint is not None
        assert 'sudo loginctl enable-linger ada' in hint
        (tmp_path / 'ada').touch()
        assert installer.linger_hint(tmp_path) is None


def test_non_linux_hosts_learn_the_remote_route() -> None:
    with (
        patch('tools.host.release_installer.platform.system', return_value='Darwin'),
        pytest.raises(ValueError, match='Darwin') as error,
    ):
        installer.detect_host()
    assert 'installation/linux.html#remote-connection' in str(error.value)


@contextlib.contextmanager
def _patches(*patches: AbstractContextManager[object]) -> Iterator[None]:
    with contextlib.ExitStack() as stack:
        for item in patches:
            stack.enter_context(item)
        yield


def tmux_host(installed: str, candidate: str, codename: str = 'trixie') -> AbstractContextManager[None]:
    def run(command: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
        if command[0] == 'dpkg-query':
            return subprocess.CompletedProcess(command, 0 if installed else 1, installed, '')
        return subprocess.CompletedProcess(command, 0, f'tmux:\n  Installed: (none)\n  Candidate: {candidate}\n', '')

    return _patches(
        patch('tools.host.release_installer.subprocess.run', side_effect=run),
        patch(
            'tools.host.release_installer.platform.freedesktop_os_release', return_value={'VERSION_CODENAME': codename}
        ),
    )


@pytest.mark.parametrize(
    'installed,candidate',
    [('installed\t3.7-1', '3.5a-3'), ('installed\t1:3.8-1', '3.5a-3'), ('', '3.7-1~bpo13+1'), ('', '3.10-1')],
)
def test_sufficient_installed_or_candidate_tmux_passes(installed: str, candidate: str) -> None:
    with tmux_host(installed, candidate):
        assert installer.tmux_problem(installer.Host('debian', 'amd64', 'Host')) is None


@pytest.mark.parametrize(
    'installed,candidate,codename,expected',
    [
        ('installed\t3.5a-3', '3.5a-3', 'trixie', 'sudo apt install tmux/trixie-backports'),
        ('', '(none)', 'trixie', 'apt offers no tmux package'),
        ('config-files\t3.8-1', '3.4-1', 'noble', 'Ubuntu 26.10'),
    ],
)
def test_old_debian_tmux_says_where_to_get_it(installed: str, candidate: str, codename: str, expected: str) -> None:
    with tmux_host(installed, candidate, codename):
        problem = installer.tmux_problem(installer.Host('debian', 'amd64', 'Host'))
    assert problem is not None and expected in problem


def test_tmux_check_applies_only_to_debian() -> None:
    with patch('tools.host.release_installer.subprocess.run') as run:
        assert installer.tmux_problem(installer.Host('fedora', 'amd64', 'Host')) is None
    run.assert_not_called()


def cli_install(*arguments: str, installed: dict[str, str] | None = None) -> AbstractContextManager[None]:
    return _patches(
        patch('tools.host.release_installer.sys.argv', ['install.py', '--install', *arguments, '--version', '1.2.3']),
        patch.object(installer, 'detect_host', return_value=installer.Host('debian', 'amd64', 'Host')),
        patch.object(installer, 'installed_versions', return_value=installed or {}),
        patch.object(installer, 'refresh_package_lists', return_value=True),
        patch.object(installer, 'fetch_packages', return_value=[]),
        patch.object(installer, 'install_packages'),
        patch.object(installer, 'remove_packages'),
    )


@pytest.mark.parametrize(
    'arguments,checked', [(['slopd'], True), (['slopd', '--no-tmux-check'], False), (['slopctl'], False)]
)
def test_tmux_preflight_stops_before_any_download(arguments: list[str], checked: bool) -> None:
    with (
        cli_install(*arguments),
        patch.object(installer, 'tmux_problem', return_value='OLD TMUX') as check,
        patch.object(installer, 'setup_daemon', return_value=True),
    ):
        if checked:
            with pytest.raises(ValueError, match='OLD TMUX'):
                installer.main()
            installer.fetch_packages.assert_not_called()  # type: ignore[attr-defined]
        else:
            installer.main()
    assert check.called == checked


@pytest.mark.parametrize(
    'arguments,installed,expected',
    [
        (['slopd'], {}, installer.Setup(True, None, True, False)),
        (['slopd', '--no-service', '--no-pair', '--linger'], {}, installer.Setup(False, True, False, False)),
        (['slopd', '--no-linger'], {'slopd': '1.0.0'}, installer.Setup(True, False, True, False)),
    ],
)
def test_installing_the_daemon_runs_setup_with_flags(
    arguments: list[str], installed: dict[str, str], expected: installer.Setup
) -> None:
    with (
        cli_install(*arguments, '--no-tmux-check', installed=installed),
        patch.object(installer, 'setup_daemon', return_value=True) as setup,
    ):
        installer.main()
    setup.assert_called_once_with(expected, updated=bool(installed))


def test_cli_only_install_skips_setup_and_failed_setup_exits_nonzero() -> None:
    with cli_install('slopctl'), patch.object(installer, 'setup_daemon') as setup:
        installer.main()
    setup.assert_not_called()
    with (
        cli_install('slopd', '--no-tmux-check'),
        patch.object(installer, 'setup_daemon', return_value=False),
        pytest.raises(SystemExit) as error,
    ):
        installer.main()
    assert error.value.code == 1


def test_linger_flags_are_exclusive() -> None:
    with cli_install('slopd', '--linger', '--no-linger'), pytest.raises(SystemExit) as error:
        installer.main()
    assert error.value.code == 2


def package_manager_run(
    distribution: str, *arguments: str, failing: str = '', status: int = 100
) -> tuple[list[str], AbstractContextManager[None]]:
    """Run main() as root against fake package managers; return the commands they saw."""
    commands: list[str] = []

    def run(command: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
        text = shlex.join(word for word in command if word not in ('env', 'DEBIAN_FRONTEND=noninteractive'))
        commands.append(text)
        failed = bool(failing) and text.startswith(failing)
        if failed and kwargs.get('check'):
            raise subprocess.CalledProcessError(status, command)
        return subprocess.CompletedProcess(command, status if failed else 0, '  Candidate: 3.7-1\n', '')

    return commands, _patches(
        patch('tools.host.release_installer.sys.argv', ['install.py', *arguments, '--version', '1.2.3']),
        patch('tools.host.release_installer.os.geteuid', return_value=0),
        patch('tools.host.release_installer.subprocess.run', side_effect=run),
        patch.object(installer, 'detect_host', return_value=installer.Host(distribution, 'amd64', 'Host')),
        patch.object(installer, 'installed_versions', return_value={}),
        patch.object(installer, 'fetch_packages', return_value=[Path('/tmp/x/slopd')]),
        patch.object(installer, 'stale_lists_notice', return_value=None),
    )


def test_apt_lists_are_refreshed_before_the_tmux_check_and_the_installation() -> None:
    commands, host = package_manager_run('debian', '--install', 'slopd')
    with host:
        installer.main()
    names = [' '.join(command.split()[:2]) for command in commands]
    assert names == ['apt update', 'dpkg-query -W', 'apt-cache policy', 'apt install']


@pytest.mark.parametrize('distribution,manager', [('arch', 'pacman'), ('fedora', 'dnf')])
def test_other_package_managers_only_run_the_installation(distribution: str, manager: str) -> None:
    commands, host = package_manager_run(distribution, '--install', 'slopd')
    with host:
        installer.main()
    # Above all, no pacman -Sy and no unasked system upgrade.
    assert [command.split()[0] for command in commands] == [manager]
    assert '-S' not in commands[0]


def test_a_removal_does_not_refresh_lists() -> None:
    commands, host = package_manager_run('debian', '--remove', 'slopctl')
    with host, patch.object(installer, 'installed_versions', return_value={'slopctl': '1.0.0'}):
        installer.main()
    assert [' '.join(command.split()[:2]) for command in commands] == ['apt remove']


def test_a_broken_apt_source_does_not_stop_the_installation(capsys: pytest.CaptureFixture[str]) -> None:
    commands, host = package_manager_run('debian', '--install', 'slopd', failing='apt update')
    with host:
        installer.main()
    assert commands[-1].startswith('apt install')
    assert 'continuing with the lists on this machine' in capsys.readouterr().out


def test_a_refused_sudo_stops_at_the_refresh() -> None:
    commands, host = package_manager_run('debian', '--install', 'slopd', failing='apt update', status=1)
    with host, pytest.raises(subprocess.CalledProcessError):
        installer.main()
    assert len(commands) == 1


def test_failures_after_a_failed_refresh_name_the_refresh() -> None:
    host = installer.Host('debian', 'amd64', 'Host')
    error = subprocess.CalledProcessError(100, ['apt'])
    advice = installer.install_failure(host, error, refreshed=False)
    assert advice is not None and 'sudo apt update' in advice
    assert installer.install_failure(host, error, refreshed=True) is None
    with (
        cli_install('slopd'),
        patch.object(installer, 'refresh_package_lists', return_value=False),
        patch.object(installer, 'tmux_problem', return_value='OLD TMUX'),
        pytest.raises(ValueError, match='sudo apt update'),
    ):
        installer.main()


def test_a_failed_pacman_transaction_says_to_upgrade_and_rerun() -> None:
    _, host = package_manager_run('arch', '--install', 'slopd', failing='pacman -U', status=1)
    with host, pytest.raises(ValueError, match=r'sudo pacman -Syu\n') as error:
        installer.main()
    assert 'run this installer again' in str(error.value)


@pytest.mark.parametrize('days,expected', [(None, 'missing'), (10, '10 days old'), (1, None)])
def test_old_or_missing_pacman_lists_are_announced(tmp_path: Path, days: int | None, expected: str | None) -> None:
    if days is not None:
        # A repository that is no longer enabled leaves an old list behind.
        for name, age in (('core.db', days), ('community.db', 900)):
            (tmp_path / name).touch()
            changed = time.time() - age * 86400 - 60
            os.utime(tmp_path / name, (changed, changed))
    notice = installer.stale_lists_notice(installer.Host('arch', 'amd64', 'Host'), tmp_path)
    if expected is None:
        assert notice is None
    else:
        assert notice is not None and expected in notice and 'sudo pacman -Syu' in notice
    assert installer.stale_lists_notice(installer.Host('fedora', 'amd64', 'Host'), tmp_path) is None


class UserManager:
    """Record user-manager commands and answer them like a fresh host."""

    def __init__(
        self,
        failing: str = '',
        active: bool = True,
        pair_failures: int = 0,
        state: str = '',
        enabled: str = 'enabled',
        browsers: str = '',
        drop_ins: str = '',
        environment: str = '',
        unit: str = '',
        sessions: str = '',
        after_start: tuple[str, ...] = ('active',),
        journal: str = '',
    ) -> None:
        self.now = 0.0
        # What systemd reports, look after look, once a start or restart returned 0. Each
        # "active" after another state is a new process.
        self.after_start = after_start
        self.looks = 0
        self.process = 1
        self.journal = journal
        self.commands: list[list[str]] = []
        self.failing = failing
        self.state = state or ('active' if active else 'inactive')
        self.pair_failures = pair_failures
        self.sessions = sessions
        self.answers = {
            'is-enabled': enabled,
            '--property=FragmentPath': unit,
            '--property=DropInPaths': drop_ins,
            'show-environment': environment,
            'web list': browsers,
        }

    def run(self, command: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
        self.commands.append(command)
        text = shlex.join(command)
        if self.failing and self.failing in text:
            return subprocess.CompletedProcess(command, 1, '', 'refused')
        if 'is-active' in command:
            return subprocess.CompletedProcess(command, 0 if self.state == 'active' else 3, self.state + '\n', '')
        if 'list-sessions' in command:
            return subprocess.CompletedProcess(command, 0 if self.sessions else 1, self.sessions, '')
        if command[-3:] == ['enable', '--now', 'slopd.service'] or 'try-restart' in command:
            self.state = self.after_start[0]
        if '--property=ActiveState' in command:
            previous, self.state = self.state, self.after_start[self.looks % len(self.after_start)]
            self.looks += 1
            self.process += self.state == 'active' != previous
            shown = f'ActiveState={self.state}\nMainPID={self.process if self.state == "active" else 0}\n'
            return subprocess.CompletedProcess(command, 0, shown, '')
        if command[0] == 'journalctl':
            return subprocess.CompletedProcess(command, 0, self.journal, '')
        for query, answer in self.answers.items():
            if query in command or text == f'slopctl {query}':
                return subprocess.CompletedProcess(command, 0, answer + '\n', '')
        if command[:3] == ['slopctl', 'web', 'pair']:
            if self.pair_failures:
                self.pair_failures -= 1
                return subprocess.CompletedProcess(command, 1, '', 'Connection refused')
            return subprocess.CompletedProcess(command, 0, 'http://127.0.0.1:7717/pair#code=123456\n', '')
        return subprocess.CompletedProcess(command, 0, '', '')

    def sleep(self, seconds: float) -> None:
        self.now += seconds

    def ran(self, text: str) -> bool:
        return any(text in shlex.join(command) for command in self.commands)


def run_setup(
    host: UserManager,
    setup: installer.Setup,
    linger: Path,
    updated: bool = False,
    environ: dict[str, str] | None = None,
    ran_before: bool = True,
) -> bool:
    home = linger / 'home'
    if ran_before:
        (home / '.config/slopworld').mkdir(parents=True, exist_ok=True)
        (home / '.config/slopworld/config.toml').touch()
    with (
        patch.object(Path, 'home', return_value=home),
        patch('tools.host.release_installer.subprocess.run', side_effect=host.run),
        patch('tools.host.release_installer.os.geteuid', return_value=1000),
        patch('tools.host.release_installer.os.getuid', return_value=1000),
        patch('tools.host.release_installer.pwd.getpwuid') as user,
        patch('tools.host.release_installer.shutil.which', return_value='/usr/bin/sudo'),
        patch('tools.host.release_installer.time.sleep', side_effect=host.sleep),
        patch('tools.host.release_installer.time.monotonic', side_effect=lambda: host.now),
        patch.dict('tools.host.release_installer.os.environ', environ or {}, clear=True),
    ):
        user.return_value.pw_name = 'ada'
        return installer.setup_daemon(setup, updated, linger)


def test_fresh_install_enables_starts_and_pairs(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    host = UserManager()
    assert run_setup(host, installer.Setup(linger=False), tmp_path)
    assert host.commands[:2] == [
        ['systemctl', '--user', 'daemon-reload'],
        ['systemctl', '--user', 'enable', '--now', 'slopd.service'],
    ]
    output = capsys.readouterr().out
    assert 'pair#code=123456' in output
    assert output.index('pair#code') < output.index('Next steps')
    assert not host.ran('loginctl')


@pytest.mark.parametrize('enabled', ['enabled', 'disabled'])
def test_update_restarts_a_running_daemon_and_skips_pairing(tmp_path: Path, enabled: str) -> None:
    host = UserManager(enabled=enabled, browsers='4f2a  Firefox')
    assert run_setup(host, installer.Setup(linger=False), tmp_path, updated=True)
    assert host.ran('systemctl --user try-restart slopd.service')
    assert not host.ran('enable --now') and not host.ran('slopctl web pair')


@pytest.mark.parametrize(
    'state,enabled,ran_before',
    [
        # The unit was enabled, but its first start failed or is retried.
        ('failed', 'enabled', True),
        ('activating', 'enabled', True),
        # Enabling itself failed, for example without a user bus, or root installed the packages.
        ('inactive', 'disabled', False),
        ('inactive', 'enabled', False),
    ],
)
def test_rerun_finishes_a_setup_that_failed(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], state: str, enabled: str, ran_before: bool
) -> None:
    host = UserManager(state=state, enabled=enabled)
    assert run_setup(host, installer.Setup(linger=False), tmp_path, updated=True, ran_before=ran_before)
    assert host.ran('enable --now slopd.service')
    assert 'pair#code=123456' in capsys.readouterr().out


def test_rerun_after_failed_pairing_prints_a_link(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    host = UserManager()
    assert run_setup(host, installer.Setup(linger=False), tmp_path, updated=True)
    assert 'pair#code=123456' in capsys.readouterr().out


@pytest.mark.parametrize(
    'enabled,word', [('disabled', 'disabled'), ('enabled', 'stopped'), ('masked', 'masked'), ('', 'disabled')]
)
def test_update_leaves_a_daemon_the_user_turned_off(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], enabled: str, word: str
) -> None:
    host = UserManager(active=False, enabled=enabled)
    with patch('builtins.input') as prompt:
        assert run_setup(host, installer.Setup(linger=False), tmp_path, updated=True)
    prompt.assert_not_called()
    assert not host.ran('enable --now') and not host.ran('restart') and not host.ran('slopctl')
    output = capsys.readouterr().out
    assert f'slopd is {word}' in output
    assert 'systemctl --user enable --now slopd.service' in output


@pytest.mark.parametrize('trace', ['data', 'drop-in', 'environment', 'shell'])
def test_a_daemon_that_may_have_run_elsewhere_is_not_started_unasked(tmp_path: Path, trace: str) -> None:
    host = UserManager(
        active=False,
        enabled='disabled',
        drop_ins='/home/ada/.config/systemd/user/slopd.service.d/root.conf' if trace == 'drop-in' else '',
        environment='SLOPD_CONFIG_ROOT=/srv/slop' if trace == 'environment' else '',
    )
    if trace == 'data':
        (tmp_path / 'home/.local/share/slopworld').mkdir(parents=True)
    environ = {'SLOPD_CONFIG_ROOT': '/srv/slop'} if trace == 'shell' else {}
    setup = installer.Setup(linger=False)
    assert run_setup(host, setup, tmp_path, updated=True, environ=environ, ran_before=False)
    assert not host.ran('enable --now')


@pytest.mark.parametrize('answer,started', [('y', True), ('', False), ('n', False)])
def test_menu_asks_before_starting_a_daemon_that_was_off(tmp_path: Path, answer: str, started: bool) -> None:
    host = UserManager(active=False, enabled='disabled')
    with patch('builtins.input', return_value=answer) as prompt:
        assert run_setup(host, installer.Setup(linger=False, interactive=True), tmp_path, updated=True)
    assert 'slopd is disabled' in prompt.call_args.args[0]
    assert host.ran('enable --now slopd.service') == started


def test_an_update_the_daemon_does_not_survive_is_reported_once(tmp_path: Path) -> None:
    host = UserManager(failing='slopctl web list')
    assert not run_setup(host, installer.Setup(linger=False), tmp_path, updated=True)
    assert host.now == installer.READY_TIMEOUT
    assert not host.ran('slopctl web pair')


def test_skipped_service_and_pairing_run_nothing_but_the_state_check(tmp_path: Path) -> None:
    host = UserManager(active=False)
    assert run_setup(host, installer.Setup(service=False, linger=False, pair=False), tmp_path)
    assert host.commands == [['systemctl', '--user', 'is-active', '--quiet', 'slopd.service']]


def test_failed_start_reports_logs_and_skips_pairing(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    host = UserManager(failing='enable', active=False)
    assert not run_setup(host, installer.Setup(linger=False), tmp_path)
    assert 'journalctl --user -u slopd.service' in capsys.readouterr().out
    assert not host.ran('slopctl web pair')


def test_pairing_waits_for_the_api_then_gives_up(tmp_path: Path) -> None:
    host = UserManager(pair_failures=2)
    assert run_setup(host, installer.Setup(linger=False), tmp_path)
    assert sum(command[:3] == ['slopctl', 'web', 'pair'] for command in host.commands) == 3
    host = UserManager(pair_failures=10**6)
    assert not run_setup(host, installer.Setup(linger=False), tmp_path)


ADDRESS_IN_USE = """slopd.service: Scheduled restart job, restart counter is at 1.
Error: reserving daemon endpoint 127.0.0.1:7717 (127.0.0.1:7717); another daemon may already be running
Caused by:
    Address already in use (os error 98)
slopd.service: Main process exited, code=exited, status=1/FAILURE
"""


@pytest.mark.parametrize('updated', [False, True])
@pytest.mark.parametrize('pair', [False, True])
@pytest.mark.parametrize(
    'after_start,seconds,expected',
    [
        # Restart=on-failure keeps trying: systemd never calls that failed.
        (('activating',), 30, 'keeps exiting'),
        # Another slopd holds the port and answers whenever ours has just been started.
        (('active', 'activating'), 30, 'did not start within'),
        (('active', 'failed'), 1, 'did not start: it exited'),
        (('failed',), 0, 'did not start: it exited'),
        (('inactive',), 0, 'did not start: it exited'),
    ],
)
def test_a_start_that_systemd_accepts_but_the_daemon_does_not_survive_fails(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
    after_start: tuple[str, ...],
    seconds: int,
    expected: str,
    pair: bool,
    updated: bool,
) -> None:
    host = UserManager(after_start=after_start, journal=ADDRESS_IN_USE)
    assert not run_setup(host, installer.Setup(linger=False, pair=pair), tmp_path, updated=updated)
    assert host.ran('try-restart' if updated else 'enable --now')
    # systemd's word ends the wait early only when no restart will follow.
    assert int(host.now) == seconds
    output = capsys.readouterr().out
    assert expected in output and 'journalctl --user -u slopd.service' in output
    assert 'another daemon may already be running: Address already in use (os error 98)\n' in output
    assert 'is enabled and started' not in output and 'restarted on the new version' not in output
    steps = output.split('Next steps:')[1]
    assert 'run this installer again' in steps
    assert 'Start slopd' not in steps and 'Pair a browser' not in steps
    assert not host.ran('slopctl web pair')


def test_a_running_daemon_that_never_answers_fails_without_pairing(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    host = UserManager(failing='slopctl web list')
    assert not run_setup(host, installer.Setup(linger=False, pair=False), tmp_path)
    output = capsys.readouterr().out
    assert 'slopd did not answer within 30 seconds: refused' in output
    assert 'Its last error' not in output


def test_a_daemon_that_starts_at_the_second_try_succeeds(tmp_path: Path) -> None:
    host = UserManager(after_start=('activating', 'activating', *['active'] * 40))
    assert run_setup(host, installer.Setup(linger=False), tmp_path)
    assert host.now < installer.READY_TIMEOUT


@pytest.mark.parametrize(
    'journal,expected',
    [
        (ADDRESS_IN_USE + ADDRESS_IN_USE.replace('98', '99'), '(os error 99)'),
        ('Error: bad config\n\nCaused by:\n    0: line 3\n    1: expected a string\n', 'line 3: expected a string'),
        ('INFO slopd: listening\n', None),
        ('', None),
    ],
)
def test_the_last_daemon_error_comes_from_the_journal(journal: str, expected: str | None) -> None:
    with patch(
        'tools.host.release_installer.subprocess.run', return_value=subprocess.CompletedProcess([], 0, journal, '')
    ):
        error = installer.daemon_error(0)
    assert error is None if expected is None else (error is not None and error.endswith(expected))


def test_a_missing_or_stuck_journal_does_not_hide_the_failure() -> None:
    for problem in (FileNotFoundError('journalctl'), subprocess.TimeoutExpired('journalctl', 5)):
        with patch('tools.host.release_installer.subprocess.run', side_effect=problem):
            assert installer.daemon_error(0) is None


def test_the_local_daemon_is_asked_even_when_the_shell_selects_a_remote_one() -> None:
    with (
        patch.dict('tools.host.release_installer.os.environ', {'SLOPD_URL': 'https://tank', 'HOME': '/home/ada'}),
        patch(
            'tools.host.release_installer.subprocess.run', side_effect=subprocess.TimeoutExpired('slopctl', 10)
        ) as run,
    ):
        assert installer.run_slopctl('web', 'list') == (None, 'no reply')
    assert 'SLOPD_URL' not in run.call_args.kwargs['env'] and 'HOME' in run.call_args.kwargs['env']


def test_root_never_touches_a_user_manager(tmp_path: Path) -> None:
    with (
        patch('tools.host.release_installer.os.geteuid', return_value=0),
        patch('tools.host.release_installer.subprocess.run') as run,
    ):
        assert installer.setup_daemon(installer.Setup(linger=True), False, tmp_path)
    run.assert_not_called()


@pytest.mark.parametrize(
    'environ,answer,enabled',
    [
        ({}, '', True),
        ({'DISPLAY': ':0'}, '', False),
        ({'WAYLAND_DISPLAY': 'wayland-0'}, 'y', True),
        ({}, 'n', False),
    ],
)
def test_menu_asks_about_lingering_defaulting_to_yes_when_headless(
    tmp_path: Path, environ: dict[str, str], answer: str, enabled: bool
) -> None:
    host = UserManager()
    with patch('builtins.input', return_value=answer) as prompt:
        assert run_setup(host, installer.Setup(interactive=True), tmp_path, environ=environ)
    assert ('[Y/n]' if not environ else '[y/N]') in prompt.call_args.args[0]
    assert host.ran('loginctl --no-ask-password enable-linger ada') == enabled


def test_lingering_already_on_or_declined_is_not_asked(tmp_path: Path) -> None:
    (tmp_path / 'ada').touch()
    host = UserManager()
    with patch('builtins.input') as prompt:
        assert run_setup(host, installer.Setup(linger=True, interactive=True), tmp_path)
    prompt.assert_not_called()
    assert not host.ran('loginctl')


def test_cli_mode_without_a_linger_flag_prints_the_command(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    host = UserManager()
    with patch('builtins.input') as prompt:
        assert run_setup(host, installer.Setup(), tmp_path)
    prompt.assert_not_called()
    assert 'sudo loginctl enable-linger ada' in capsys.readouterr().out
    assert not host.ran('loginctl')


def test_linger_flag_falls_back_to_sudo_without_prompting(tmp_path: Path) -> None:
    host = UserManager(failing='--no-ask-password')
    assert run_setup(host, installer.Setup(linger=True), tmp_path)
    assert host.ran('sudo -n loginctl enable-linger ada')
    host = UserManager(failing='loginctl')
    assert not run_setup(host, installer.Setup(linger=True), tmp_path)


PACKAGED_UNIT = '/usr/lib/systemd/user/slopd.service'


def run_removal(
    host: UserManager,
    home: Path,
    failure: BaseException | None = None,
    manage_service: bool = True,
    uid: int = 1000,
) -> bool:
    """Remove slopd with a fake package manager that logs beside the service commands."""

    def remove(*arguments: object) -> None:
        host.commands.append(['remove-packages'])
        if failure is not None:
            raise failure
        (home / 'slopd.service').unlink(missing_ok=True)

    with (
        patch('tools.host.release_installer.subprocess.run', side_effect=host.run),
        patch('tools.host.release_installer.os.geteuid', return_value=uid),
        patch('tools.host.release_installer.shutil.which', return_value='/usr/bin/tmux'),
        patch.dict('tools.host.release_installer.os.environ', {}, clear=True),
        patch.object(Path, 'home', return_value=home),
        patch.object(installer, 'remove_packages', side_effect=remove),
    ):
        return installer.remove_daemon(
            installer.Host('debian', 'amd64', 'Host'), ['slopd', 'slopctl'], manage_service, True
        )


def enabled_unit(home: Path) -> Path:
    """An enablement link to a unit file that the fake package manager removes."""
    (home / 'slopd.service').touch()
    link = home / '.config/systemd/user/default.target.wants/slopd.service'
    link.parent.mkdir(parents=True)
    link.symlink_to(home / 'slopd.service')
    return link


def test_removal_stops_the_daemon_first_and_clears_its_link(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    link = enabled_unit(tmp_path)
    host = UserManager(unit=PACKAGED_UNIT, sessions='lead: 1 windows\nshell: 1 windows')
    assert run_removal(host, tmp_path)
    steps = [shlex.join(command) for command in host.commands]
    stop, remove = steps.index('systemctl --user stop slopd.service'), steps.index('remove-packages')
    assert stop < remove < steps.index('systemctl --user daemon-reload')
    assert not link.is_symlink()
    # Agents keep running; only the user stops them.
    assert not host.ran('kill-server')
    output = capsys.readouterr().out
    assert 'still running in tmux: 2' in output and 'tmux -L slopworld kill-server' in output


@pytest.mark.parametrize('failing,expected', [('', 'is running again'), ('start slopd.service', 'did not start again')])
def test_failed_removal_starts_the_daemon_again_or_says_it_could_not(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], failing: str, expected: str
) -> None:
    link = enabled_unit(tmp_path)
    host = UserManager(unit=PACKAGED_UNIT, failing=failing)
    assert not run_removal(host, tmp_path, subprocess.CalledProcessError(1, ['apt']))
    assert host.ran('systemctl --user start slopd.service')
    assert link.exists()
    assert expected in capsys.readouterr().out


def test_cancelled_removal_starts_the_daemon_again(tmp_path: Path) -> None:
    host = UserManager(unit=PACKAGED_UNIT)
    with pytest.raises(KeyboardInterrupt):
        run_removal(host, tmp_path, KeyboardInterrupt())
    assert host.ran('systemctl --user start slopd.service')


def test_failed_removal_leaves_a_stopped_daemon_stopped(tmp_path: Path) -> None:
    host = UserManager(unit=PACKAGED_UNIT, active=False)
    assert not run_removal(host, tmp_path, subprocess.CalledProcessError(1, ['apt']))
    assert not host.ran('start slopd.service')


def test_a_daemon_that_does_not_stop_is_not_removed(tmp_path: Path) -> None:
    host = UserManager(unit=PACKAGED_UNIT, failing='stop slopd.service')
    assert not run_removal(host, tmp_path)
    assert not host.ran('remove-packages')


def test_removal_leaves_a_source_installed_service_alone(tmp_path: Path) -> None:
    link = enabled_unit(tmp_path)
    host = UserManager(unit='/home/ada/.config/systemd/user/slopd.service')
    assert run_removal(host, tmp_path)
    assert link.is_symlink()
    assert not host.ran('stop') and not host.ran('daemon-reload')


@pytest.mark.parametrize('uid,manage_service', [(0, True), (1000, False)])
def test_removal_by_root_or_without_service_never_touches_a_user_manager(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], uid: int, manage_service: bool
) -> None:
    host = UserManager(unit=PACKAGED_UNIT)
    assert run_removal(host, tmp_path, manage_service=manage_service, uid=uid)
    assert host.ran('remove-packages') and not host.ran('systemctl')
    output = capsys.readouterr().out
    assert ('systemctl --user stop slopd.service' in output) == (uid == 0)
    assert ('kill-server' in output) == (uid == 0)


def test_removal_without_a_user_manager_clears_the_link_and_prints_the_commands(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    link = enabled_unit(tmp_path)
    host = UserManager(failing='systemctl')
    assert not run_removal(host, tmp_path)
    assert host.ran('remove-packages') and not link.is_symlink()
    assert 'systemctl --user stop slopd.service' in capsys.readouterr().out
