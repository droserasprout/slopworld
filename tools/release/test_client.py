"""Desktop package planning and the Arch wrapper around the Tauri payload."""

import shutil
import subprocess
from pathlib import Path

import pytest

from tools.release.client import arch_bundle
from tools.release.client import build_command


def test_arch_reuses_debian_payload_from_same_build() -> None:
    arch = build_command('0.2.1', ('arch',))
    assert arch[arch.index('--bundles') + 1] == 'deb'
    all_formats = build_command('0.2.1', ('deb', 'rpm', 'arch'))
    assert all_formats[all_formats.index('--bundles') + 1] == 'deb,rpm'
    assert all_formats[-2:] == ['--', '--locked']


def test_version_rejects_metadata_injection() -> None:
    with pytest.raises(ValueError, match='Invalid Arch upstream version'):
        build_command('0.2.1\npkgname = injected', ('all',))


@pytest.mark.skipif(shutil.which('bsdtar') is None, reason='bsdtar is required for Arch archives')
def test_archive_keeps_executable_and_has_arch_metadata(tmp_path: Path) -> None:
    payload = tmp_path / 'staged'
    binary = payload / 'usr/bin/slopweb-next'
    binary.parent.mkdir(parents=True)
    binary.write_text('#!/bin/sh\n')
    binary.chmod(0o755)

    archive = arch_bundle(payload, tmp_path, '0.2.1', 'x86_64', 1)
    assert archive.name == 'slopworld-client-0.2.1-1-x86_64.pkg.tar.zst'
    listing = subprocess.check_output(['bsdtar', '-tf', str(archive)], text=True).splitlines()
    assert '.MTREE' in listing
    assert '.PKGINFO' in listing
    assert 'usr/bin/slopweb-next' in listing
    metadata = subprocess.check_output(['bsdtar', '-xOf', str(archive), '.PKGINFO'], text=True)
    assert 'depend = webkit2gtk-4.1' in metadata
    assert 'builddate = 1' in metadata

    unpacked = tmp_path / 'unpacked'
    unpacked.mkdir()
    subprocess.run(['bsdtar', '-xf', str(archive)], cwd=unpacked, check=True)
    assert (unpacked / 'usr/bin/slopweb-next').stat().st_mode & 0o111 == 0o111
    assert (unpacked / 'usr/share/licenses/slopworld-client/LICENSE').is_file()
