"""Startup configures accounts before handing commands to an unprivileged process."""

import json
import os
import subprocess
from dataclasses import dataclass
from pathlib import Path

import pytest

PRIVILEGED = {
    'id': '/usr/bin/id',
    'groupmod': '/usr/sbin/groupmod',
    'usermod': '/usr/sbin/usermod',
    'chown': '/usr/bin/chown',
    'mountpoint': '/usr/bin/mountpoint',
    'setpriv': '/usr/bin/setpriv',
}
IMAGE_DIRECTORIES = ('.codex', '.config/gh', '.local/bin')

type Calls = list[list[str]]


@dataclass(frozen=True)
class Startup:
    """Runs the entrypoint against test doubles and returns the privileged calls it made."""

    root: Path
    script: Path
    log: Path
    config: Path
    home: Path
    mountinfo: Path

    def __call__(self, *command: str, **settings: str) -> tuple[subprocess.CompletedProcess[str], Calls]:
        env = {
            key: value
            for key, value in os.environ.items()
            if key not in ('PUID', 'PGID', 'SLOPD_PORT') and not key.startswith(('XDG_', 'SLOPD_'))
        }
        env.update(PATH=f'{self.root}:{env["PATH"]}', TEST_LOG=str(self.log), **settings)
        self.log.write_text('')
        result = subprocess.run(
            ['sh', str(self.script), *(command or ('slopd-doctor', 'argument with spaces'))],
            env=env,
            text=True,
            capture_output=True,
            check=False,
        )
        return result, [json.loads(line) for line in self.log.read_text().splitlines()]


@pytest.fixture
def startup(tmp_path: Path) -> Startup:
    # Simulate privileged tools without touching the host's accounts or ownership.
    helper = tmp_path / 'helper'
    helper.write_text(
        '#!/usr/bin/env python3\n'
        'import json, os, pathlib, sys\n'
        'name = pathlib.Path(sys.argv[0]).name\n'
        'if name == "id":\n'
        '    print(os.environ.get("TEST_UID", "0"))\n'
        '    sys.exit(0)\n'
        'if name == "mountpoint":\n'
        '    sys.exit(0 if sys.argv[-1] in os.environ.get("TEST_MOUNTS", "").split(":") else 1)\n'
        'with open(os.environ["TEST_LOG"], "a") as stream:\n'
        '    stream.write(json.dumps([name, *sys.argv[1:]]) + "\\n")\n'
        'if name == os.environ.get("TEST_FAIL"):\n'
        '    sys.exit(19)\n'
        'if name == "setpriv":\n'
        '    command = sys.argv[sys.argv.index("--") + 1:]\n'
        '    os.environ["TEST_UID"] = os.environ.get("PUID", "1000")\n'
        '    os.execv("/bin/sh", ["sh", *command])\n'
    )
    helper.chmod(0o755)
    # Privileged doubles stay off PATH so the unprivileged phase uses real tools.
    privileged = tmp_path / 'privileged'
    privileged.mkdir()
    for name in PRIVILEGED:
        (privileged / name).symlink_to(helper)
    for name in ('slopd-doctor', 'slopd'):
        (tmp_path / name).symlink_to(helper)
    config = tmp_path / 'config'
    data = tmp_path / 'data'
    config.mkdir()
    data.mkdir()
    home = tmp_path / 'home'
    for directory in IMAGE_DIRECTORIES:
        (home / directory).mkdir(parents=True)
    mountinfo = tmp_path / 'mountinfo'
    mountinfo.write_text('22 1 0:21 / / rw - overlay overlay rw\n')
    # Replace only absolute tool and state paths with isolated test doubles.
    script = tmp_path / 'entrypoint.sh'
    source = Path(__file__).with_name('entrypoint.sh').read_text()
    for name, path in PRIVILEGED.items():
        source = source.replace(path, str(privileged / name))
    source = source.replace('/usr/local/bin/slopd-doctor', str(tmp_path / 'slopd-doctor'))
    source = source.replace('/home/slop/.config/slopworld', str(config))
    source = source.replace('/home/slop/.local/share/slopworld', str(data))
    source = source.replace('home=/home/slop\n', f'home={home}\n')
    source = source.replace('/proc/self/mountinfo', str(mountinfo))
    script.write_text(source)
    return Startup(
        root=tmp_path,
        script=script,
        log=tmp_path / 'calls',
        config=config,
        home=home,
        mountinfo=mountinfo,
    )


def home_chowns(startup: Startup, calls: Calls) -> list[str]:
    prefix = f'{startup.home}/'
    return [call[-1].removeprefix(prefix) for call in calls if call[0] == 'chown' and call[-1].startswith(prefix)]


@pytest.mark.parametrize('settings', [{}, {'PUID': '1001', 'PGID': '1002'}, {'PUID': '12345', 'PGID': '54321'}])
def test_startup_and_restart_drop_privileges_before_doctor(startup: Startup, settings: dict[str, str]) -> None:
    uid, gid = settings.get('PUID', '1000'), settings.get('PGID', '1000')
    for _ in range(2):
        result, calls = startup(**settings)
        assert result.returncode == 0, result.stderr
        assert calls[:4] == [
            ['groupmod', '-o', '-g', gid, 'slop'],
            ['usermod', '-o', '-u', uid, '-g', gid, '-d', '/nonexistent', 'slop'],
            ['usermod', '-d', '/home/slop', 'slop'],
            ['chown', f'{uid}:{gid}', '/home/slop'],
        ]
        setpriv = next(index for index, call in enumerate(calls) if call[0] == 'setpriv')
        assert all(call[:2] == ['chown', f'{uid}:{gid}'] for call in calls[4:setpriv])
        for flag in (
            '--reuid=slop',
            '--regid=slop',
            '--clear-groups',
            '--bounding-set=-all',
            '--inh-caps=-all',
            '--ambient-caps=-all',
        ):
            assert flag in calls[setpriv]
        assert calls[setpriv + 1 :] == [['slopd-doctor', 'argument with spaces']]


def test_a_renumbered_account_owns_the_image_directories_but_not_mounts(startup: Startup) -> None:
    result, calls = startup(PUID='1001', TEST_MOUNTS=str(startup.home / '.local/bin'))
    assert result.returncode == 0, result.stderr
    assert home_chowns(startup, calls) == ['.codex', '.config', '.config/gh', '.local']


def test_startup_never_follows_a_symlinked_home_directory(startup: Startup, tmp_path: Path) -> None:
    outside = tmp_path / 'outside'
    (outside / 'gh').mkdir(parents=True)
    (startup.home / '.config/gh').rmdir()
    (startup.home / '.config').rmdir()
    (startup.home / '.config').symlink_to(outside)
    result, calls = startup(PUID='1001')
    assert result.returncode == 0, result.stderr
    assert home_chowns(startup, calls) == ['.codex', '.local', '.local/bin']


@pytest.mark.parametrize(
    'mount',
    [
        '/ /var/run/docker.sock rw',
        '/ /run/podman/podman.sock rw',
        '/containerd.sock /run/engine.sock rw',
        '/crio.sock /run/crio/crio.sock rw',
    ],
)
def test_a_mounted_engine_socket_stops_startup(startup: Startup, mount: str) -> None:
    startup.mountinfo.write_text(f'22 1 0:21 / / rw - overlay overlay rw\n40 22 0:5 {mount} - tmpfs tmpfs rw\n')
    result, calls = startup()
    assert result.returncode != 0
    assert 'Docker socket' in result.stderr
    assert calls == []


def test_an_ssh_agent_socket_mount_is_allowed(startup: Startup) -> None:
    startup.mountinfo.write_text('40 22 0:5 /agent.sock /run/ssh-agent.sock rw - tmpfs tmpfs rw\n')
    result, _ = startup()
    assert result.returncode == 0, result.stderr


def test_the_account_environment_is_exported_only_after_dropping_root(startup: Startup) -> None:
    result, _ = startup('sh', '-c', 'printf "%s\\n" "$HOME" "$PATH" "$XDG_CONFIG_HOME"')
    assert result.returncode == 0, result.stderr
    home, path, config = result.stdout.splitlines()[-3:]
    assert home == '/home/slop'
    assert path.startswith('/home/slop/.local/bin:')
    assert config == '/home/slop/.config'


def test_operator_xdg_directories_survive_the_account_environment(startup: Startup) -> None:
    result, _ = startup(
        'sh', '-c', 'printf "%s\\n" "$XDG_CACHE_HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"', XDG_CACHE_HOME='/x'
    )
    assert result.returncode == 0, result.stderr
    assert result.stdout.splitlines()[-3:] == ['/x', '/home/slop/.config', '/home/slop/.local/share']


def test_the_health_check_keeps_the_daemon_location_variables(tmp_path: Path) -> None:
    log = tmp_path / 'setpriv.log'
    setpriv = tmp_path / 'setpriv'
    setpriv.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$TEST_LOG"\n')
    setpriv.chmod(0o755)
    script = tmp_path / 'healthcheck.sh'
    source = Path(__file__).with_name('healthcheck.sh').read_text()
    script.write_text(source.replace('/usr/bin/setpriv', str(setpriv)))
    env = {key: value for key, value in os.environ.items() if not key.startswith(('XDG_', 'SLOPD_'))}
    env.update(
        TEST_LOG=str(log),
        SLOPD_ENDPOINT='/srv/slop endpoint.toml',
        XDG_CONFIG_HOME='/srv/config',
        SLOPD_LOG='debug',
    )
    result = subprocess.run(['sh', str(script)], env=env, text=True, capture_output=True, check=False)
    assert result.returncode == 0, result.stderr
    args = log.read_text().splitlines()
    assert args[:6] == [
        '--reuid=slop',
        '--regid=slop',
        '--clear-groups',
        '--bounding-set=-all',
        '--reset-env',
        '/usr/bin/env',
    ]
    # The health-only probe exits non-zero when the daemon does not answer.
    assert args[-3:] == ['/usr/local/bin/slopctl', 'status', '--check']
    passed = args[6:-3]
    assert 'SLOPD_ENDPOINT=/srv/slop endpoint.toml' in passed
    assert 'XDG_CONFIG_HOME=/srv/config' in passed
    assert not any(arg.startswith('SLOPD_LOG=') for arg in passed)


@pytest.mark.parametrize(
    'settings',
    [{'PUID': '0'}, {'PUID': '000'}, {'PUID': '-1'}, {'PGID': 'bad'}, {'PGID': '0'}, {'PGID': '00'}],
)
def test_invalid_identity_stops_before_account_changes(startup: Startup, settings: dict[str, str]) -> None:
    result, calls = startup(**settings)
    assert result.returncode != 0
    assert 'slopd-entrypoint:' in result.stderr
    assert calls == []


@pytest.mark.parametrize('command', ['groupmod', 'usermod', 'chown', 'setpriv'])
def test_failed_initialization_never_launches_application(startup: Startup, command: str) -> None:
    result, calls = startup(TEST_FAIL=command)
    assert result.returncode == 19
    assert calls[-1][0] == command
    assert not any(call[0] == 'slopd-doctor' for call in calls)


def test_first_start_seeds_config_then_checks_the_runtime_before_the_daemon(startup: Startup) -> None:
    result, calls = startup('slopd', SLOPD_PORT='7719')
    assert result.returncode == 0, result.stderr
    text = (startup.config / 'config.toml').read_text()
    assert 'bind = "0.0.0.0:7719"' in text
    token = text.split('token = "')[1].split('"')[0]
    assert len(token) == 64
    assert (startup.config / 'config.toml').stat().st_mode & 0o777 == 0o600
    assert [call[0] for call in calls[-2:]] == ['slopd-doctor', 'slopd']
    # A restart keeps the existing token.
    startup('slopd', SLOPD_PORT='7719')
    assert (startup.config / 'config.toml').read_text() == text


@pytest.mark.parametrize('bind', ['"0.0.0.0:7718"', "'0.0.0.0:7718'"])
def test_a_config_for_another_port_stops_startup(startup: Startup, bind: str) -> None:
    (startup.config / 'config.toml').write_text(f'[daemon]\nbind = {bind}\ntoken = "t"\n')
    result, calls = startup('slopd', SLOPD_PORT='7719')
    assert result.returncode != 0
    assert 'another port' in result.stderr
    assert not any(call[0] == 'slopd' for call in calls)


@pytest.mark.parametrize('bind', ["'0.0.0.0:7719'", '"[::]:7719"'])
def test_a_literal_or_ipv6_bind_for_the_port_starts(startup: Startup, bind: str) -> None:
    (startup.config / 'config.toml').write_text(f'[daemon]\nbind = {bind}\ntoken = "t"\n')
    result, calls = startup('slopd', SLOPD_PORT='7719')
    assert result.returncode == 0, result.stderr
    assert calls[-1][0] == 'slopd'


@pytest.mark.parametrize('bind', ['"127.0.0.1:7719"', "'localhost:7719'", '"[::1]:7719"'])
def test_a_loopback_bind_stops_startup(startup: Startup, bind: str) -> None:
    (startup.config / 'config.toml').write_text(f'[daemon]\nbind = {bind}\ntoken = "t"\n')
    result, calls = startup('slopd', SLOPD_PORT='7719')
    assert result.returncode != 0
    assert 'loopback' in result.stderr
    assert not any(call[0] == 'slopd' for call in calls)


@pytest.mark.parametrize('port', ['0', '70000', '123456', 'x'])
def test_an_invalid_port_stops_startup(startup: Startup, port: str) -> None:
    result, calls = startup('slopd', SLOPD_PORT=port)
    assert result.returncode != 0
    assert 'SLOPD_PORT' in result.stderr
    assert not any(call[0] == 'slopd' for call in calls)


def test_a_failed_runtime_check_never_starts_the_daemon(startup: Startup) -> None:
    result, calls = startup('slopd', TEST_FAIL='slopd-doctor')
    assert result.returncode != 0
    assert 'sandbox runtime check failed' in result.stderr
    assert not any(call[0] == 'slopd' for call in calls)


def test_compose_up_pulls_a_moved_tag_unless_told_to_build_or_keep_the_local_image() -> None:
    compose = Path(__file__).with_name('compose.yaml').read_text()
    assert 'pull_policy: ${SLOPD_PULL_POLICY:-always}' in compose
    example = Path(__file__).with_name('.env.example').read_text()
    assert '# SLOPD_PULL_POLICY=always' in example
