"""Protect the client bundle that release slopd builds embed."""

import subprocess
from pathlib import Path
from typing import Any

import pytest

from tools.release import staging


def test_bundle_is_rebuilt_from_empty_without_stale_assets(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    bundle = tmp_path / staging.WEB_BUNDLE
    (bundle / 'assets').mkdir(parents=True)
    (bundle / 'assets/index-stale.js').write_text('old build')
    monkeypatch.setenv('JUST_CMD', 'just')
    calls: list[list[str]] = []

    def run(arguments: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
        calls.append(arguments)
        assert not bundle.exists()
        (bundle / 'assets').mkdir(parents=True)
        (bundle / 'index.html').write_text('<!doctype html>')
        return subprocess.CompletedProcess(arguments, 0)

    monkeypatch.setattr(staging, 'run', run)
    assert staging.build_web_bundle(tmp_path, '1.0.0') == bundle
    assert calls == [['just', 'VERSION=1.0.0', 'client-install', 'client-bundle', str(bundle)]]
    assert not (bundle / 'assets/index-stale.js').exists()


def test_bundle_without_index_is_rejected(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv('JUST_CMD', 'just')
    monkeypatch.setattr(staging, 'run', lambda arguments, **kwargs: subprocess.CompletedProcess(arguments, 0))
    with pytest.raises(ValueError, match=r'index\.html'):
        staging.build_web_bundle(tmp_path, '1.0.0')
