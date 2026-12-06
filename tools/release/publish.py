"""Package Linux releases and publish versioned GitHub releases.

Recipes own compiler settings; this module owns staging and publication ordering.
"""

import argparse
import hashlib
import json
import os
import platform
import subprocess
import tempfile
from pathlib import Path
from typing import Any

from tools import ROOT
from tools.release import changelog
from tools.release import container
from tools.release import gates
from tools.release import staging
from tools.utils import command
from tools.utils import log
from tools.utils import run
from tools.utils import run_main

# Distributions packaged on each native architecture; Arch Linux is x86_64 only.
DISTRIBUTIONS = {'amd64': ('arch', 'debian', 'fedora'), 'arm64': ('debian', 'fedora')}


def package_names(version: str, architecture: str) -> list[str]:
    return [
        container.archive_names(distribution, version, product, architecture)[1]
        for distribution in DISTRIBUTIONS[architecture]
        for product in staging.NATIVE_PRODUCTS
    ] + container.desktop_names(DISTRIBUTIONS[architecture], version, architecture)


def build_packages(workspace: Path, revision: str, version: str, architecture: str) -> list[str]:
    native = [
        path.name
        for distribution in DISTRIBUTIONS[architecture]
        for path in container.package_native(distribution, workspace, revision, version, architecture)
    ]
    desktop = container.package_desktop(DISTRIBUTIONS[architecture], workspace, version, architecture)
    return [*native, *(path.name for path in desktop)]


def finish(directory: Path, packages: list[str], notes: str) -> list[str]:
    """Add the installer, checksums and notes around built packages; returns checksummed names."""
    staging.copy_file(ROOT / 'tools/host/release_installer.py', directory / 'install.py')
    names = [*packages, 'install.py']
    checksums = []
    for name in names:
        with (directory / name).open('rb') as stream:
            checksums.append(f'{hashlib.file_digest(stream, "sha256").hexdigest()}  {name}\n')
    (directory / 'SHA256SUMS').write_text(''.join(checksums))
    (directory / 'release-notes.md').write_text(notes)
    return [*names, 'SHA256SUMS']


def replace_outputs(workspace: Path, output: Path, names: list[str]) -> list[Path]:
    for name in names:
        (workspace / name).replace(output / name)
    return [output / name for name in names]


def package_architecture(output: Path, revision: str, version: str, architecture: str) -> list[Path]:
    """Build one architecture's native packages; replace outputs only after all succeed."""
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.release-', dir=output) as temporary:
        workspace = Path(temporary)
        staging.build_web_bundle(ROOT, version)
        return replace_outputs(workspace, output, build_packages(workspace, revision, version, architecture))


def package(
    output: Path,
    revision: str,
    version: str,
    *,
    notes: str,
    architectures: tuple[str, ...] = ('amd64',),
) -> list[Path]:
    output.mkdir(parents=True, exist_ok=True)
    # Finish every native package before replacing prepared outputs.
    with tempfile.TemporaryDirectory(prefix='.release-', dir=output) as temporary:
        workspace = Path(temporary)
        staging.build_web_bundle(ROOT, version)
        packages = [
            name
            for architecture in architectures
            for name in build_packages(workspace, revision, version, architecture)
        ]
        names = finish(workspace, packages, notes)
        replace_outputs(workspace, output, ['release-notes.md'])
        return replace_outputs(workspace, output, names)


def github_json(gh: list[str], endpoint: str) -> dict[str, Any] | None:
    result = run([*gh, 'api', endpoint], capture_output=True, text=True, check=False)
    if result.returncode:
        # Authentication, network and permission failures must not look like a missing release.
        if '(HTTP 404)' in result.stderr:
            return None
        raise subprocess.CalledProcessError(result.returncode, result.args, result.stdout, result.stderr)
    document: dict[str, Any] = json.loads(result.stdout)
    return document


def publish(
    gh: list[str],
    repository: str,
    output: Path,
    revision: str,
    tag: str,
    assets: list[Path],
    *,
    require_tag: bool = False,
) -> None:
    if github_json(gh, f'repos/{repository}/releases/tags/{tag}'):
        raise ValueError(f'Release {tag} already exists; published versions are not replaced.')
    # The commits endpoint dereferences both lightweight and annotated tags.
    remote = github_json(gh, f'repos/{repository}/commits/{tag}')
    if remote and remote.get('sha') != revision:
        raise ValueError(f'Remote tag {tag} does not point to the built commit.')
    if not remote:
        if require_tag:
            raise ValueError(f'Remote release tag {tag} is missing; refusing to recreate it.')
        run(
            [
                *gh,
                'api',
                f'repos/{repository}/git/refs',
                '-X',
                'POST',
                '-f',
                f'ref=refs/tags/{tag}',
                '-f',
                f'sha={revision}',
            ]
        )
    run(
        [
            *gh,
            'release',
            'create',
            tag,
            *map(str, assets),
            '--repo',
            repository,
            '--title',
            tag,
            '--notes-file',
            str(output / 'release-notes.md'),
            '--verify-tag',
        ]
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('package', 'publish'))
    args = parser.parse_args()
    if platform.system() != 'Linux' or platform.machine() != 'x86_64':
        raise ValueError('Release recipes currently require an x86_64 Linux build host.')
    release = gates.prepare()
    notes = changelog.description(ROOT / 'CHANGELOG.md', release.version)
    gh = command('GH', 'gh')
    repository = ''
    if args.action == 'publish':
        repository = run(
            [*gh, 'repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'], capture_output=True, text=True
        ).stdout.strip()
    gates.build(release)
    version = release.version
    output = Path(os.environ.get('RELEASE_DIR') or f'dist/{version}')
    if not output.is_absolute():
        output = ROOT / output
    assets = package(output, release.revision, version, notes=notes)
    gates.validate(release)
    log(f'Release packages: {output}')
    if args.action == 'publish':
        publish(gh, repository, output, release.revision, release.tag, assets)


if __name__ == '__main__':
    run_main(main)
