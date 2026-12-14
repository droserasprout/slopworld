"""Exercise native package construction and its metadata."""

import shutil
from pathlib import Path

import pytest

from tools.release import arch
from tools.release import staging
from tools.utils import run as execute


def test_local_source_snapshot_excludes_build_output_and_keeps_sources(tmp_path: Path) -> None:
    root = tmp_path / 'checkout'
    start = root / 'packaging/arch'
    staging.copy_file(Path(__file__).parents[2] / 'packaging/arch/PKGBUILD.local', start / 'PKGBUILD.local')
    staging.copy_file(Path(__file__).parents[2] / 'packaging/arch/packages.sh', start / 'packages.sh')
    excluded = (
        'slopd/target',
        'coverage',
        'web/dist',
        'web/node_modules',
    )
    kept = ('slopd/src/bin/slopctl.rs', 'web/src/main.ts', 'bench/runner.py')
    for name in (*[f'{directory}/cached-output' for directory in excluded], *kept):
        target = root / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text('fixture')
    execute(
        [
            'bash',
            '-euc',
            (
                'startdir="$1/packaging/arch"; srcdir="$startdir/src"; pkgdir="$startdir/pkg"; '
                'source "$startdir/PKGBUILD.local"; '
                'python() { printf "1.0.0\\n"; }; cargo() { :; }; uv() { :; }; just() { :; }; prepare'
            ),
            'snapshot-test',
            str(root),
        ]
    )
    snapshot = start / 'src/slopworld'
    assert all(not (snapshot / directory).exists() for directory in excluded)
    assert all((snapshot / name).read_text() == 'fixture' for name in kept)


def test_real_arch_package_metadata_and_safe_payload(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    if not all(shutil.which(tool) for tool in ('makepkg', 'pacman', 'fakeroot', 'bwrap')):
        pytest.skip('Arch packaging tools are required')
    root = tmp_path / 'checkout'
    root.mkdir()
    monkeypatch.setattr(arch, 'ROOT', root)
    monkeypatch.setattr(staging, 'ROOT', root)
    shutil.copytree(Path(__file__).parents[2] / 'packaging/completions', root / 'packaging/completions')
    for relative in (
        'packaging/arch/PKGBUILD.local',
        'packaging/arch/packages.sh',
        'README.md',
        'LICENSE',
    ):
        staging.copy_file(Path(__file__).parents[2] / relative, root / relative)
    for name in ('slopd', 'slopctl'):
        staging.copy_file(Path('/bin/true'), root / 'target/release' / name)
    (root / 'slopd').mkdir()
    (root / 'slopd/slopd.service').write_text(
        'ExecStart=/usr/bin/env "PATH=%h/.local/bin:${PATH}" %h/.local/bin/slopd\nKillMode=process\n'
    )
    output = root / 'dist/output'
    output.mkdir(parents=True)
    archive = arch.package(output, 'revision', '1.0.0', 'x86_64', product='slopctl')
    database = tmp_path / 'pacman-db'
    database.mkdir()
    result = execute(['pacman', '--dbpath', str(database), '-Qip', str(archive)], capture_output=True, text=True)
    assert '1.0.0-1' in result.stdout
    result = execute(['bsdtar', '-tf', str(archive)], capture_output=True, text=True)
    assert '.BUILDINFO' in result.stdout and '.MTREE' in result.stdout
    assert 'usr/share/doc/slopctl/VERSION' in result.stdout
    assert 'usr/share/licenses/slopctl/THIRD_PARTY_LICENSES' in result.stdout
    assert 'usr/bin/slopctl' in result.stdout
    assert 'usr/bin/slopd' not in result.stdout


def test_repeated_builds_and_failed_validation_preserve_published_package(
    tmp_path: Path,
) -> None:
    from unittest.mock import patch

    output = tmp_path / 'output'
    binary_dir = tmp_path / 'binaries'

    def build(workspace: Path, version: str, binaries: Path, **kwargs: object) -> Path:
        assert binaries == binary_dir
        archive = workspace / 'slopctl-1.0.0-x86_64.pkg.tar.zst'
        archive.write_bytes(b'package')
        return archive

    with patch.object(arch, 'build_archive', side_effect=build):
        for _ in range(2):
            result = arch.package(output, 'revision', '1.0.0', 'x86_64', binary_dir, product='slopctl')
            assert result.read_bytes() == b'package'
            assert list(output.iterdir()) == [result]
    with (
        patch.object(arch, 'build_archive', side_effect=ValueError('invalid archive')),
        pytest.raises(ValueError, match='invalid archive'),
    ):
        arch.package(output, 'revision', '1.0.0', 'x86_64', binary_dir, product='slopctl')
    assert result.read_bytes() == b'package'
    assert list(output.iterdir()) == [result]
