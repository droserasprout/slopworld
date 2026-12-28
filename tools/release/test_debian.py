"""Protect Debian system layout and publication when staging or tools fail."""

import shutil
import subprocess
from pathlib import Path
from typing import Any

import pytest

from tools.release import debian
from tools.release import staging as release_staging
from tools.release.conftest import NOTICES
from tools.utils import run as execute


@pytest.fixture
def package_inputs(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    root = tmp_path / 'checkout'
    monkeypatch.setattr(debian, 'ROOT', root)
    monkeypatch.setattr(release_staging, 'ROOT', root)
    shutil.copytree(Path(__file__).parents[2] / 'packaging/completions', root / 'packaging/completions')
    for source in ('slopctl.control', 'README.Debian'):
        target = root / 'packaging/debian' / source
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text((Path(__file__).parents[2] / 'packaging/debian' / source).read_text())
    files = {
        'slopd/slopd.service': 'ExecStart=/usr/bin/env "PATH=%h/.local/bin:${PATH}" %h/.local/bin/slopd\nKillMode=process\n',
        'LICENSE': 'license',
    }
    for binary in release_staging.NATIVE_PRODUCTS:
        files[f'target/release/{binary}'] = 'binary fixture'
    for name, content in files.items():
        target = root / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content)
    return root


@pytest.mark.parametrize('architecture', ['amd64', 'arm64'])
def test_package_system_paths_permissions_dependencies_and_metadata(
    package_inputs: Path, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, architecture: str
) -> None:
    def run(arguments: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str] | None:
        if arguments[0] == 'dpkg-shlibdeps':
            assert (kwargs['cwd'] / 'debian/control').is_file()
            assert all(Path(binary).is_file() for binary in arguments[2:])
            return subprocess.CompletedProcess(arguments, 0, 'shlibs:Depends=libasound2t64 (>= 1.0), libc6 (>= 2.38)\n')
        assert arguments[:3] == ['dpkg-deb', '--root-owner-group', '--build']
        staging = Path(arguments[3])
        control = (staging / 'DEBIAN/control').read_text()
        assert f'Architecture: {architecture}\n' in control
        assert 'Version: 0.1.0-20261005-abcdef-1\n' in control
        assert 'libasound2t64 (>= 1.0), libc6 (>= 2.38)' in control
        assert 'Suggests: systemd\n' in control
        assert 'passt' not in control and 'tmux' not in control
        assert (staging / 'usr/bin/slopctl').stat().st_mode & 0o777 == 0o755
        assert (staging / 'usr/share/bash-completion/completions/slopctl').is_file()
        assert (staging / 'usr/share/zsh/site-functions/_slopctl').is_file()
        assert (staging / 'usr/share/fish/vendor_completions.d/slopctl.fish').is_file()
        assert not (staging / 'usr/lib/systemd').exists()
        documentation = staging / 'usr/share/doc/slopctl'
        assert (documentation / 'VERSION').read_text() == '0.1.0-20261005-abcdef\n'
        assert (documentation / 'REVISION').read_text() == 'revision\n'
        assert (documentation / 'copyright').is_file()
        assert (documentation / 'THIRD_PARTY_LICENSES').read_text() == NOTICES
        assert all(p.stat().st_mode & 0o777 == 0o644 for p in documentation.rglob('*') if p.is_file())
        Path(arguments[4]).write_bytes(b'deb archive fixture')
        return None

    monkeypatch.setattr(debian, 'run', run)
    result = debian.package(
        tmp_path / 'output with spaces', 'revision', '0.1.0-20261005-abcdef', architecture, product='slopctl'
    )
    assert result.name == f'slopctl_0.1.0-20261005-abcdef-1_{architecture}.deb'
    assert result.read_bytes() == b'deb archive fixture'


@pytest.mark.parametrize('failure', ['input', 'scan', 'build', 'empty-dependencies'])
def test_failed_package_preserves_previous_output(
    package_inputs: Path, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, failure: str
) -> None:
    output = tmp_path / 'output'
    output.mkdir()
    previous = output / 'slopctl_1.0.0-1_amd64.deb'
    previous.write_bytes(b'previous package')
    if failure == 'input':
        (package_inputs / 'target/release/slopctl').unlink()

    def run(arguments: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str] | None:
        if arguments[0] == 'dpkg-shlibdeps' and failure != 'scan':
            return subprocess.CompletedProcess(
                arguments, 0, '' if failure == 'empty-dependencies' else 'shlibs:Depends=libc6\n'
            )
        raise subprocess.CalledProcessError(1, arguments)

    monkeypatch.setattr(debian, 'run', run)
    with pytest.raises((ValueError, subprocess.CalledProcessError)):
        debian.package(output, 'revision', '1.0.0', 'amd64', product='slopctl')
    assert previous.read_bytes() == b'previous package'
    assert list(output.iterdir()) == [previous]


@pytest.mark.parametrize('version', ['snapshot', '1.0\nDepends: injected', '1:2.0', '', '../1'])
def test_invalid_upstream_versions_are_rejected(version: str) -> None:
    with pytest.raises(ValueError, match='version'):
        debian.debian_version(version)


def test_real_debian_archive_round_trip(package_inputs: Path, tmp_path: Path) -> None:
    import shutil

    if not all(shutil.which(tool) for tool in ('dpkg', 'dpkg-deb', 'dpkg-shlibdeps')):
        pytest.skip('Debian packaging tools are required for archive integration')
    architecture = execute(['dpkg', '--print-architecture'], capture_output=True, text=True).stdout.strip()
    if architecture not in ('amd64', 'arm64'):
        pytest.skip('Unsupported native Debian architecture')
    # Native ELF fixtures exercise the installed library database and archive tools
    # without compiling Rust.
    for binary in release_staging.NATIVE_PRODUCTS:
        shutil.copyfile('/bin/true', package_inputs / 'target/release' / binary)
    archive = debian.package(tmp_path / 'output', 'revision', '1.0.0', architecture, product='slopctl')
    result = execute(['dpkg-deb', '--field', str(archive), 'Depends'], capture_output=True, text=True)
    assert 'libc6' in result.stdout
    extracted = tmp_path / 'extracted'
    execute(['dpkg-deb', '--extract', str(archive), str(extracted)])
    assert (extracted / 'usr/share/doc/slopctl/VERSION').read_text() == '1.0.0\n'
    assert (extracted / 'usr/bin/slopctl').stat().st_mode & 0o111
    tar_result = execute(['dpkg-deb', '--fsys-tarfile', str(archive)], capture_output=True)
    import io
    import tarfile

    with tarfile.open(fileobj=io.BytesIO(tar_result.stdout)) as contents:
        assert all(member.uid == 0 and member.gid == 0 for member in contents.getmembers())


def test_the_daemon_requires_the_cli_from_the_same_release() -> None:
    template = (Path(__file__).parents[2] / 'packaging/debian/slopd.control').read_text()
    control = template.format(version='1.2.3-1', architecture='amd64', shared_libraries='libc6')
    assert 'slopctl (= 1.2.3-1),' in control
