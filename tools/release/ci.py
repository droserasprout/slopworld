"""Own hosted release build identity and the verified handoff to publication.

Gates validate tagged source; publish constructs archives and talks to GitHub.
Preview builds use the same packaging path but can never publish a release.
"""

import argparse
import hashlib
import json
import os
from dataclasses import asdict
from pathlib import Path

from tools import ROOT
from tools.release import changelog
from tools.release import gates
from tools.release import publish
from tools.utils import command
from tools.utils import log
from tools.utils import run
from tools.utils import run_main
from tools.version import product
from tools.version.metadata import package_version


def identity(preview: bool) -> gates.Release:
    if preview:
        if gates.git('status', '--porcelain', '--untracked-files=normal'):
            raise ValueError('Preview requires a clean checkout.')
        revision = gates.git('rev-parse', 'HEAD')
        version = package_version()
        product.check(version, ROOT)
        release = gates.Release(revision, '', f'{version}-preview-{revision[:12]}')
    else:
        release = gates.prepare()
    # These values come from the coordinator, not a mutable branch ref.
    for setting, actual in (('RELEASE_REVISION', release.revision), ('RELEASE_VERSION', release.version)):
        expected = os.environ.get(setting)
        if expected and actual != expected:
            raise ValueError(f'{setting} does not match this checkout.')
    return release


def validate(release: gates.Release) -> None:
    if identity(preview=not release.tag) != release:
        raise ValueError('Release identity changed during the build.')


def preflight(release: gates.Release) -> None:
    """Reject published versions before spending build time or touching image tags."""
    repository = os.environ['GITHUB_REPOSITORY']
    gh = command('GH', 'gh')
    if publish.github_json(gh, f'repos/{repository}/releases/tags/{release.tag}'):
        raise ValueError(f'Release {release.tag} already exists; published versions are not replaced.')
    remote = publish.github_json(gh, f'repos/{repository}/commits/{release.tag}')
    if not remote or remote.get('sha') != release.revision:
        raise ValueError('Remote release tag is missing or does not match the workflow commit.')


# Each architecture builds on its own native runner; one job assembles the release.
ARCHITECTURES = ('amd64', 'arm64')


def package_names(version: str) -> list[str]:
    return [name for architecture in ARCHITECTURES for name in publish.package_names(version, architecture)]


def asset_names(version: str) -> list[str]:
    return [*package_names(version), 'install.py', 'SHA256SUMS', 'release-notes.md']


def digest(path: Path) -> str:
    if path.is_symlink() or not path.is_file() or path.stat().st_size == 0:
        raise ValueError(f'Missing, empty, or symlinked release file: {path.name}')
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def manifest(output: Path, release: gates.Release) -> dict[str, object]:
    return {
        'schema': 1,
        **asdict(release),
        'files': {name: digest(output / name) for name in asset_names(release.version)},
    }


def verify(output: Path, release: gates.Release) -> list[Path]:
    expected = set(asset_names(release.version)) | {'release.json'}
    if {path.name for path in output.iterdir()} != expected:
        raise ValueError('Release bundle has missing or unexpected files.')
    digest(output / 'release.json')
    if json.loads((output / 'release.json').read_text()) != manifest(output, release):
        raise ValueError('Release manifest identity or file checksums do not match.')
    names = asset_names(release.version)
    checksums = ''.join(f'{digest(output / name)}  {name}\n' for name in names[:-2])
    if (output / 'SHA256SUMS').read_text() != checksums:
        raise ValueError('SHA256SUMS does not describe the release payload.')
    if release.tag and (output / 'release-notes.md').read_text() != changelog.description(
        ROOT / 'CHANGELOG.md', release.version
    ):
        raise ValueError('Release notes do not match the tagged changelog.')
    return [output / name for name in (*names, 'release.json')]


def build(output: Path, release: gates.Release, architecture: str) -> None:
    """Build one architecture's packages on its native runner."""
    # A fresh bundle prevents an old package or attestation from entering a new run.
    if output.exists() and any(output.iterdir()):
        raise ValueError('Release output must be empty; use a fresh directory.')
    validate(release)
    if architecture == 'amd64':
        just = [os.environ['JUST_CMD'], 'BUILD=release', f'VERSION={release.version}']
        for recipes in (
            (
                'client-install',
                'generate-check-protocol',
                'client-generate-check',
                'generate-check-client-attributions',
                'docs-build',
            ),
            ('daemon-build',),
        ):
            run([*just, *recipes])
            validate(release)
    publish.package_architecture(output, release.revision, release.version, architecture)
    validate(release)
    if {path.name for path in output.iterdir()} != set(publish.package_names(release.version, architecture)):
        raise ValueError(f'{architecture} packages are missing or unexpected.')


def assemble(output: Path, release: gates.Release) -> None:
    """Wrap every architecture's packages in the installer, checksums, notes and manifest."""
    if {path.name for path in output.iterdir()} != set(package_names(release.version)):
        raise ValueError('Package artifacts are missing or unexpected.')
    for name in package_names(release.version):
        digest(output / name)
    notes = (
        changelog.description(ROOT / 'CHANGELOG.md', release.version)
        if release.tag
        else f'Preview of {release.revision}; not a published release.\n'
    )
    publish.finish(output, package_names(release.version), notes)
    validate(release)
    (output / 'release.json').write_text(json.dumps(manifest(output, release), indent=2) + '\n')
    verify(output, release)


def upload(output: Path, release: gates.Release) -> None:
    if not release.tag:
        raise ValueError('Preview bundles cannot be published.')
    repository = os.environ['GITHUB_REPOSITORY']
    gh = command('GH', 'gh')
    assets = verify(output, release)
    # The attestation covers the exact bytes, source commit, tag and workflow.
    # Verification precedes every remote mutation, including release creation.
    for asset in assets:
        run(
            [
                *gh,
                'attestation',
                'verify',
                str(asset),
                '--repo',
                repository,
                '--signer-workflow',
                f'{repository}/.github/workflows/release.yml',
                '--source-digest',
                release.revision,
                '--source-ref',
                f'refs/tags/{release.tag}',
                '--deny-self-hosted-runners',
            ]
        )
    validate(release)
    publish.publish(gh, repository, output, release.revision, release.tag, assets, require_tag=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('prepare', 'package', 'assemble', 'verify', 'publish'))
    parser.add_argument('--preview', action='store_true')
    parser.add_argument('--arch', choices=ARCHITECTURES, default='amd64', help='Native architecture to package')
    args = parser.parse_args()
    release = identity(args.preview)
    if args.action == 'prepare':
        if release.tag:
            changelog.description(ROOT / 'CHANGELOG.md', release.version)
            preflight(release)
        values = f'commit={release.revision}\nversion={release.version}\ntag={release.tag}\n'
        if github_output := os.environ.get('GITHUB_OUTPUT'):
            with Path(github_output).open('a') as stream:
                stream.write(values)
        log(values.rstrip())
        return
    output = Path(os.environ.get('RELEASE_DIR') or 'dist/release').resolve()
    if args.action == 'package':
        build(output, release, args.arch)
    elif args.action == 'assemble':
        assemble(output, release)
    elif args.action == 'verify':
        verify(output, release)
    else:
        upload(output, release)


if __name__ == '__main__':
    run_main(main)
