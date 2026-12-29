"""Protect suite isolation, build failure ordering, and the HTTP suite's daemon binary."""

import subprocess
from pathlib import Path
from unittest.mock import patch

import pytest

from bench import runner
from tools import ROOT


def test_release_build_preserves_command_flags_and_stops_on_failure(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv('BUILD', 'release')
    monkeypatch.setenv('CARGOFLAGS', '--release --frozen')
    with (
        patch.object(runner, 'run', side_effect=subprocess.CalledProcessError(23, ['cargo'])) as run,
    ):
        with pytest.raises(subprocess.CalledProcessError):
            runner.build()
        assert run.call_args.args[0] == [
            'cargo',
            'build',
            '--quiet',
            '--bin',
            'slopd',
            '--release',
            '--frozen',
        ]


def test_daemon_suite_uses_custom_target_and_skips_other_lanes(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv('BUILD', 'debug')
    monkeypatch.setenv('CARGO_TARGET_DIR', str(tmp_path / 'target with spaces'))
    with patch.object(runner, 'run') as run, patch.object(runner, 'run_http') as http:
        runner.run_suite('daemon')
    assert run.call_args.args[0] == [str(tmp_path / 'target with spaces/debug/slopd'), '--perf-bench']
    http.assert_not_called()


def test_http_suite_drives_the_built_daemon_into_its_output(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv('BUILD', 'release')
    monkeypatch.setenv('BENCH_HTTP_OUTPUT', str(tmp_path / 'output'))
    monkeypatch.delenv('CARGO_TARGET_DIR', raising=False)
    with patch.object(runner, 'run') as run, patch('bench.http_load.run') as http:
        runner.run_suite('http')
    run.assert_not_called()
    http.assert_called_once_with(ROOT / 'target/release/slopd', tmp_path / 'output')


@pytest.mark.parametrize('suite', ['daemon', 'http', 'all'])
def test_every_suite_builds_only_the_daemon(monkeypatch: pytest.MonkeyPatch, suite: str) -> None:
    monkeypatch.setenv('BUILD', 'debug')
    with patch.object(runner, 'run') as run:
        runner.build(suite)
    assert [call.args[0][:5] for call in run.call_args_list] == [['cargo', 'build', '--quiet', '--bin', 'slopd']]
