"""The requirement check matches what the packages declare."""

import shutil
from pathlib import Path

import pytest

from tools.host import check_reqs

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
    libraries = ('libasound.so.2', 'libfontconfig.so.1')
    monkeypatch.setattr(Path, 'is_file', lambda path: path.name in libraries or real_is_file(path))
    assert check_reqs.main() == 0
    output = capsys.readouterr().out
    assert 'wl-paste' not in output
    assert 'gio' in output.split('Optional: integrations', 1)[1]
