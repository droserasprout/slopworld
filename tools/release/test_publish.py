"""Protect release assets and failure ordering without GitHub access."""

import hashlib
import platform
import shutil
import subprocess
from collections.abc import Callable
from pathlib import Path
from unittest.mock import patch

import pytest

from tools.release import changelog
from tools.release import container
from tools.release import gates
from tools.release import publish
from tools.release import staging


@pytest.fixture
def inputs(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    root = tmp_path / 'checkout'
    root.mkdir()

    installer = root / 'tools/host/release_installer.py'
    installer.parent.mkdir(parents=True)
    shutil.copyfile(Path(__file__).parents[1] / 'host/release_installer.py', installer)
    monkeypatch.setattr(publish, 'ROOT', root)
    monkeypatch.setattr(staging, 'ROOT', root)
    return root


@pytest.mark.parametrize('existing_tag', [False, True])
def test_publish_preserves_matching_tags_and_creates_missing_tags(tmp_path: Path, existing_tag: bool) -> None:
    with (
        patch.object(publish, 'github_json', side_effect=[None, {'sha': 'revision'} if existing_tag else None]),
        patch.object(publish, 'run') as run,
    ):
        publish.publish(['gh'], 'owner/repo', tmp_path, 'revision', 'v0.0.1', [])
    calls = [call.args[0] for call in run.call_args_list]
    if not existing_tag:
        assert 'POST' in calls[0]
        assert 'ref=refs/tags/v0.0.1' in calls[0]
        assert 'sha=revision' in calls[0]
    assert len(calls) == (1 if existing_tag else 2)
    assert calls[-1][:4] == ['gh', 'release', 'create', 'v0.0.1']
    assert '--verify-tag' in calls[-1]
    assert not any('PATCH' in call or '--clobber' in call for call in calls)


@pytest.mark.parametrize(
    'responses, message',
    [
        ([{'id': 1}], 'already exists'),
        ([None, {'sha': 'other'}], 'does not point'),
    ],
)
def test_existing_release_or_conflicting_tag_stops_publication(
    tmp_path: Path, responses: list[dict[str, str | int] | None], message: str
) -> None:
    with patch.object(publish, 'github_json', side_effect=responses), patch.object(publish, 'run') as run:
        with pytest.raises(ValueError, match=message):
            publish.publish(['gh'], 'owner/repo', tmp_path, 'revision', 'v0.0.1', [])
        run.assert_not_called()


def test_tag_creation_failure_stops_publication(tmp_path: Path) -> None:
    with (
        patch.object(publish, 'github_json', return_value=None),
        patch.object(publish, 'run', side_effect=subprocess.CalledProcessError(1, ['gh'])) as run,
    ):
        with pytest.raises(subprocess.CalledProcessError):
            publish.publish(['gh'], 'owner/repo', tmp_path, 'revision', 'v0.0.1', [])
        assert run.call_count == 1


@pytest.mark.parametrize(
    'status, stderr', [(404, 'gh: Not Found (HTTP 404)'), (403, 'gh: Forbidden (HTTP 403)'), (1, 'connection refused')]
)
def test_only_http_404_is_treated_as_missing(status: int, stderr: str) -> None:
    result = subprocess.CompletedProcess(['gh'], status, '', stderr)
    with patch.object(publish, 'run', return_value=result):
        if status == 404:
            assert publish.github_json(['gh'], 'endpoint') is None
        else:
            with pytest.raises(subprocess.CalledProcessError):
                publish.github_json(['gh'], 'endpoint')


@pytest.mark.parametrize('action', ['package', 'publish'])
def test_failed_build_never_packages_or_publishes(monkeypatch: pytest.MonkeyPatch, action: str) -> None:
    monkeypatch.setattr('sys.argv', ['publish', action])
    with (
        patch.object(platform, 'system', return_value='Linux'),
        patch.object(platform, 'machine', return_value='x86_64'),
        patch.object(changelog, 'description', return_value='Human release notes\n'),
        patch.object(gates, 'prepare', return_value=gates.Release('revision', 'v0.0.1', '0.0.1')),
        patch.object(publish, 'run', return_value=subprocess.CompletedProcess([], 0, 'owner/repo\n')),
        patch.object(gates, 'build', side_effect=subprocess.CalledProcessError(1, ['just'])),
        patch.object(publish, 'package') as package,
        patch.object(publish, 'publish') as publish_release,
    ):
        with pytest.raises(subprocess.CalledProcessError):
            publish.main()
        package.assert_not_called()
        publish_release.assert_not_called()


@pytest.mark.parametrize('action', ['package', 'publish'])
def test_missing_changelog_stops_before_build_or_remote_access(monkeypatch: pytest.MonkeyPatch, action: str) -> None:
    monkeypatch.setattr('sys.argv', ['publish', action])
    with (
        patch.object(platform, 'system', return_value='Linux'),
        patch.object(platform, 'machine', return_value='x86_64'),
        patch.object(gates, 'prepare', return_value=gates.Release('revision', 'v0.0.1', '0.0.1')),
        patch.object(changelog, 'description', side_effect=ValueError('missing changelog')),
        patch.object(gates, 'build') as build,
        patch.object(publish, 'run') as remote,
    ):
        with pytest.raises(ValueError, match='missing changelog'):
            publish.main()
        build.assert_not_called()
        remote.assert_not_called()


@pytest.mark.parametrize('changed', [False, True])
def test_packaging_rechecks_checkout_before_publishing_changelog_notes(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, changed: bool
) -> None:
    monkeypatch.setattr('sys.argv', ['publish', 'publish'])
    monkeypatch.setenv('RELEASE_DIR', str(tmp_path))
    release = gates.Release('revision', 'v0.0.1', '0.0.1')
    with (
        patch.object(platform, 'system', return_value='Linux'),
        patch.object(platform, 'machine', return_value='x86_64'),
        patch.object(gates, 'prepare', return_value=release),
        patch.object(changelog, 'description', return_value='Human notes\n'),
        patch.object(gates, 'build'),
        patch.object(gates, 'validate', side_effect=ValueError('changed') if changed else None) as validate,
        patch.object(publish, 'run', return_value=subprocess.CompletedProcess([], 0, 'owner/repo\n')),
        patch.object(publish, 'package', return_value=[]) as package,
        patch.object(publish, 'publish') as upload,
    ):
        if changed:
            with pytest.raises(ValueError, match='changed'):
                publish.main()
            upload.assert_not_called()
        else:
            publish.main()
            assert upload.call_args.args[4] == 'v0.0.1'
        validate.assert_called_once_with(release)
        package.assert_called_once_with(tmp_path, 'revision', '0.0.1', notes='Human notes\n')


def test_native_packages_are_included_in_checksums_and_outputs(inputs: Path, tmp_path: Path) -> None:
    output = tmp_path / 'release'

    def native(name: str) -> Callable[..., Path]:
        def build(staging: Path, *args: object, **kwargs: object) -> Path:
            path = staging / name
            path.write_bytes(name.encode())
            return path

        return build

    with (
        patch('tools.release.staging.build_web_bundle'),
        patch(
            'tools.release.container.package_native',
            side_effect=lambda distribution, directory, *args: [
                native(
                    f'{product}-1.0.0-'
                    + {'arch': 'x86_64.pkg.tar.zst', 'debian': 'amd64.deb', 'fedora': 'x86_64.rpm'}[distribution]
                )(directory)
                for product in staging.NATIVE_PRODUCTS
            ],
        ),
        patch(
            'tools.release.container.package_desktop',
            side_effect=lambda distributions, directory, version, architecture: [
                native(name)(directory) for name in container.desktop_names(distributions, version, architecture)
            ],
        ),
    ):
        assets = publish.package(output, 'revision', '1.0.0', notes='Release notes\n')
    names = [path.name for path in assets]
    assert names[:6] == [
        f'{product}-1.0.0-{suffix}'
        for suffix in ('x86_64.pkg.tar.zst', 'amd64.deb', 'x86_64.rpm')
        for product in staging.NATIVE_PRODUCTS
    ]
    # The desktop app follows the daemon and CLI: one package per distribution.
    assert names[6:9] == [f'slopworld-1.0.0-{suffix}' for suffix in ('x86_64.pkg.tar.zst', 'amd64.deb', 'x86_64.rpm')]
    assert names[-2:] == ['install.py', 'SHA256SUMS']
    # Local releases package the build host's architecture; hosted releases add arm64.
    assert names == [*publish.package_names('1.0.0', 'amd64'), 'install.py', 'SHA256SUMS']
    assert (output / 'install.py').read_bytes() == (inputs / 'tools/host/release_installer.py').read_bytes()
    assert len(assets[-1].read_text().splitlines()) == 10
    for line in assets[-1].read_text().splitlines():
        digest, name = line.split('  ')
        assert digest == hashlib.sha256((output / name).read_bytes()).hexdigest()


@pytest.mark.parametrize('failed_package', ['arch', 'debian', 'fedora'])
def test_native_package_failure_preserves_entire_previous_release(
    inputs: Path, tmp_path: Path, failed_package: str
) -> None:
    output = tmp_path / 'release'

    def native(name: str) -> Callable[..., Path]:
        def build(directory: Path, *args: object, **kwargs: object) -> Path:
            path = directory / name
            path.write_bytes(b'native archive')
            return path

        return build

    failing = False

    def container_package(distribution: str, directory: Path, *args: object) -> list[Path]:
        if failing and distribution == failed_package:
            raise ValueError('native build failed')
        return [native(distribution + f'-{product}.archive')(directory) for product in staging.NATIVE_PRODUCTS]

    def desktop_package(distributions: tuple[str, ...], directory: Path, *args: object) -> list[Path]:
        return [native(f'{distribution}-desktop.archive')(directory) for distribution in distributions]

    with (
        patch('tools.release.staging.build_web_bundle'),
        patch('tools.release.container.package_native', side_effect=container_package),
        patch('tools.release.container.package_desktop', side_effect=desktop_package),
    ):
        assets = publish.package(output, 'revision', '1.0.0', notes='Previous notes\n')
        previous = {path.name: path.read_bytes() for path in (*assets, output / 'release-notes.md')}
        failing = True
        with pytest.raises(ValueError, match='native build failed'):
            publish.package(output, 'new revision', '1.0.0', notes='New notes\n')
    assert {path.name: path.read_bytes() for path in output.iterdir()} == previous
