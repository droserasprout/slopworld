"""The requirement check matches what the packages declare."""

import shutil
from pathlib import Path

import pytest

from tools.host import check_reqs

# Build tools plus the runtime dependencies the packages declare, and one agent CLI.
DECLARED = {
    'uv',
    'just',
    'cargo',
    'npm',
    'tmux',
    'bwrap',
    'pasta',
    'systemctl',
    'systemd-run',
    'rg',
    'git',
    'bash',
    'codex',
}


def test_a_headless_host_with_the_declared_dependencies_passes(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(shutil, 'which', lambda name: f'/usr/bin/{name}' if name in DECLARED else None)
    real_is_file = Path.is_file
    monkeypatch.setattr(Path, 'is_file', lambda path: path.name == 'libasound.so.2' or real_is_file(path))
    assert check_reqs.main() == 0
    output = capsys.readouterr().out
    assert 'wl-paste' not in output
    assert 'gio' in output.split('Optional: integrations', 1)[1]
