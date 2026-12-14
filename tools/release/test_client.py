"""Desktop package planning and the Arch wrapper around the Tauri payload."""

import json
import shutil
import subprocess
from pathlib import Path

import pytest

from tools.release.client import arch_bundle
from tools.release.client import build_command
from tools.release.client import release_name


def test_arch_reuses_debian_payload_from_same_build() -> None:
    arch = build_command('0.2.1', ('arch',))
    assert arch[arch.index('--bundles') + 1] == 'deb'
    all_formats = build_command('0.2.1', ('deb', 'rpm', 'arch'))
    assert all_formats[all_formats.index('--bundles') + 1] == 'deb,rpm'
    assert all_formats[-2:] == ['--', '--locked']


def test_release_build_embeds_the_prebuilt_bundle_without_rebuilding_it(tmp_path: Path) -> None:
    command = build_command('1.2.3', ('deb',), tmp_path)
    config = json.loads(command[command.index('--config') + 1])
    assert config == {'version': '1.2.3', 'build': {'frontendDist': str(tmp_path), 'beforeBuildCommand': ''}}
    # A source build keeps Tauri's own bundle step.
    plain = build_command('1.2.3', ('deb',))
    assert json.loads(plain[plain.index('--config') + 1]) == {'version': '1.2.3'}


def test_release_build_installs_license_and_notices_in_deb_and_rpm(tmp_path: Path) -> None:
    notices = tmp_path / 'THIRD_PARTY_LICENSES'
    command = build_command('1.2.3', ('deb', 'rpm'), tmp_path, notices)
    linux = json.loads(command[command.index('--config') + 1])['bundle']['linux']
    assert linux['deb']['files']['/usr/share/doc/slopworld/THIRD_PARTY_LICENSES'] == str(notices)
    assert linux['deb']['files']['/usr/share/doc/slopworld/copyright'].endswith('/LICENSE')
    assert linux['rpm']['files']['/usr/share/licenses/slopworld/THIRD_PARTY_LICENSES'] == str(notices)
    assert linux['rpm']['files']['/usr/share/licenses/slopworld/LICENSE'].endswith('/LICENSE')


@pytest.mark.parametrize(
    'kind,machine,name',
    [
        ('deb', 'x86_64', 'slopworld-1.2.3-amd64.deb'),
        ('deb', 'aarch64', 'slopworld-1.2.3-arm64.deb'),
        ('rpm', 'aarch64', 'slopworld-1.2.3-aarch64.rpm'),
        ('arch', 'x86_64', 'slopworld-1.2.3-x86_64.pkg.tar.zst'),
    ],
)
def test_release_names_match_the_daemon_and_cli_assets(kind: str, machine: str, name: str) -> None:
    assert release_name(kind, '1.2.3', machine) == name


def test_release_names_reject_unshipped_targets() -> None:
    with pytest.raises(ValueError, match='Unsupported desktop architecture'):
        release_name('deb', '1.2.3', 'riscv64')
    with pytest.raises(ValueError, match='Arch packages require amd64'):
        release_name('arch', '1.2.3', 'aarch64')


def test_version_rejects_metadata_injection() -> None:
    with pytest.raises(ValueError, match='Invalid Arch upstream version'):
        build_command('0.2.1\npkgname = injected', ('all',))


@pytest.mark.skipif(shutil.which('bsdtar') is None, reason='bsdtar is required for Arch archives')
def test_archive_keeps_executable_and_has_arch_metadata(tmp_path: Path) -> None:
    payload = tmp_path / 'staged'
    binary = payload / 'usr/bin/slopworld'
    binary.parent.mkdir(parents=True)
    binary.write_text('#!/bin/sh\n')
    binary.chmod(0o755)
    documents = payload / 'usr/share/doc/slopworld'
    documents.mkdir(parents=True)
    (documents / 'copyright').write_text('license')
    (documents / 'THIRD_PARTY_LICENSES').write_text('notices')

    archive = arch_bundle(payload, tmp_path, '0.2.1', 'x86_64', 1)
    assert archive.name == 'slopworld-0.2.1-1-x86_64.pkg.tar.zst'
    listing = subprocess.check_output(['bsdtar', '-tf', str(archive)], text=True).splitlines()
    assert '.MTREE' in listing
    assert '.PKGINFO' in listing
    assert 'usr/bin/slopworld' in listing
    metadata = subprocess.check_output(['bsdtar', '-xOf', str(archive), '.PKGINFO'], text=True)
    assert 'depend = webkit2gtk-4.1' in metadata
    assert 'builddate = 1' in metadata

    unpacked = tmp_path / 'unpacked'
    unpacked.mkdir()
    subprocess.run(['bsdtar', '-xf', str(archive)], cwd=unpacked, check=True)
    assert (unpacked / 'usr/bin/slopworld').stat().st_mode & 0o111 == 0o111
    # Arch keeps the Debian payload's licenses under its own license directory.
    assert (unpacked / 'usr/share/licenses/slopworld/LICENSE').read_text() == 'license'
    assert (unpacked / 'usr/share/licenses/slopworld/THIRD_PARTY_LICENSES').read_text() == 'notices'
    assert not (unpacked / 'usr/share/doc/slopworld').exists()
