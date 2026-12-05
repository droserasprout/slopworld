"""Startup configures accounts before handing commands to an unprivileged process."""

import json
import os
import subprocess
from pathlib import Path

import pytest

PRIVILEGED = {
    'id': '/usr/bin/id',
    'groupmod': '/usr/sbin/groupmod',
    'usermod': '/usr/sbin/usermod',
    'chown': '/usr/bin/chown',
    'grep': '/usr/bin/grep',
    'setpriv': '/usr/bin/setpriv',
}


@pytest.fixture
def startup(tmp_path):
    # Simulate privileged tools without touching the host's accounts or ownership.
    helper = tmp_path / 'helper'
    helper.write_text(
        '#!/usr/bin/env python3\n'
        'import json, os, pathlib, sys\n'
        'name = pathlib.Path(sys.argv[0]).name\n'
        'if name == "id":\n'
        '    print(os.environ.get("TEST_UID", "0"))\n'
        '    sys.exit(0)\n'
        'if name == "grep":\n'
        '    sys.exit(0 if os.environ.get("TEST_SOCKET") else 1)\n'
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
    # Replace only absolute tool and state paths with isolated test doubles.
    script = tmp_path / 'entrypoint.sh'
    source = Path(__file__).with_name('entrypoint.sh').read_text()
    for name, path in PRIVILEGED.items():
        source = source.replace(path, str(privileged / name))
    source = source.replace('/usr/local/bin/slopd-doctor', str(tmp_path / 'slopd-doctor'))
    source = source.replace('/home/slop/.config/slopworld', str(config))
    source = source.replace('/home/slop/.local/share/slopworld', str(data))
    script.write_text(source)
    log = tmp_path / 'calls'

    def run(*command, **settings):
        env = {key: value for key, value in os.environ.items() if key not in ('PUID', 'PGID', 'SLOPD_PORT')}
        env.update(PATH=f'{tmp_path}:{env["PATH"]}', TEST_LOG=str(log), **settings)
        log.write_text('')
        result = subprocess.run(
            ['sh', str(script), *(command or ('slopd-doctor', 'argument with spaces'))],
            env=env,
            text=True,
            capture_output=True,
            check=False,
        )
        return result, [json.loads(line) for line in log.read_text().splitlines()]

    run.config = config
    return run


@pytest.mark.parametrize('settings', [{}, {'PUID': '1001', 'PGID': '1002'}, {'PUID': '12345', 'PGID': '0'}])
def test_startup_and_restart_drop_privileges_before_doctor(startup, settings):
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
        assert calls[4][0] == 'setpriv'
        for flag in (
            '--reuid=slop',
            '--regid=slop',
            '--clear-groups',
            '--bounding-set=-all',
            '--inh-caps=-all',
            '--ambient-caps=-all',
        ):
            assert flag in calls[4]
        assert calls[5:] == [['slopd-doctor', 'argument with spaces']]


def test_a_mounted_docker_socket_stops_startup(startup):
    result, calls = startup(TEST_SOCKET='1')
    assert result.returncode != 0
    assert 'Docker socket' in result.stderr
    assert calls == []


@pytest.mark.parametrize('settings', [{'PUID': '0'}, {'PUID': '000'}, {'PUID': '-1'}, {'PGID': 'bad'}])
def test_invalid_identity_stops_before_account_changes(startup, settings):
    result, calls = startup(**settings)
    assert result.returncode != 0
    assert 'slopd-entrypoint:' in result.stderr
    assert calls == []


@pytest.mark.parametrize('command', ['groupmod', 'usermod', 'chown', 'setpriv'])
def test_failed_initialization_never_launches_application(startup, command):
    result, calls = startup(TEST_FAIL=command)
    assert result.returncode == 19
    assert calls[-1][0] == command
    assert not any(call[0] == 'slopd-doctor' for call in calls)


def test_first_start_seeds_config_then_checks_the_runtime_before_the_daemon(startup):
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


def test_a_config_for_another_port_stops_startup(startup):
    (startup.config / 'config.toml').write_text('[daemon]\nbind = "0.0.0.0:7718"\ntoken = "t"\n')
    result, calls = startup('slopd', SLOPD_PORT='7719')
    assert result.returncode != 0
    assert 'another port' in result.stderr
    assert not any(call[0] == 'slopd' for call in calls)


def test_a_failed_runtime_check_never_starts_the_daemon(startup):
    result, calls = startup('slopd', TEST_FAIL='slopd-doctor')
    assert result.returncode != 0
    assert 'sandbox runtime check failed' in result.stderr
    assert not any(call[0] == 'slopd' for call in calls)
