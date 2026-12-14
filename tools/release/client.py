"""Build the Tauri desktop client once on Debian 13 and publish Linux packages.

Release packaging runs this inside the `packaging/desktop` image through
`container.package_desktop`, which owns the mounts and the release file names.
"""

import argparse
import json
import os
import platform
import shlex
import tempfile
import time
import tomllib
from pathlib import Path

from tools import ROOT
from tools.licenses import notices
from tools.release import container
from tools.release.arch import arch_version
from tools.utils import log
from tools.utils import run
from tools.utils import run_main

CLIENT = ROOT / 'web'
FORMATS = ('deb', 'rpm', 'arch')
MACHINES = {'x86_64': 'amd64', 'aarch64': 'arm64'}
ARCH_DEPENDENCIES = ('webkit2gtk-4.1', 'gtk3', 'fontconfig', 'xdg-utils')


def build_command(
    version: str, formats: tuple[str, ...], frontend: Path | None = None, notices: Path | None = None
) -> list[str]:
    arch_version(version)
    bundles = [kind for kind in ('deb', 'rpm') if kind in formats or (kind == 'deb' and 'arch' in formats)]
    config: dict[str, object] = {'version': version}
    if frontend is not None:
        # Embed the bundle the release already built; the checkout may be read-only.
        config['build'] = {'frontendDist': str(frontend.resolve()), 'beforeBuildCommand': ''}
    if notices is not None:
        config['bundle'] = {'linux': {kind: {'files': license_files(kind, notices)} for kind in ('deb', 'rpm')}}
    return [
        'npm',
        'exec',
        '--no',
        '--',
        'tauri',
        'build',
        '--ci',
        '--bundles',
        ','.join(bundles),
        '--config',
        json.dumps(config),
        '--',
        '--locked',
    ]


def license_files(kind: str, notices: Path) -> dict[str, str]:
    """Package path to source for the SlopWorld license and the third-party notices."""
    if kind == 'deb':
        return {
            f'/usr/share/doc/{container.DESKTOP_PRODUCT}/copyright': str(ROOT / 'LICENSE'),
            f'/usr/share/doc/{container.DESKTOP_PRODUCT}/{notices.name}': str(notices),
        }
    return {
        f'/usr/share/licenses/{container.DESKTOP_PRODUCT}/LICENSE': str(ROOT / 'LICENSE'),
        f'/usr/share/licenses/{container.DESKTOP_PRODUCT}/{notices.name}': str(notices),
    }


def arch_metadata(payload: Path, version: str, architecture: str, epoch: int) -> str:
    size = sum(path.stat().st_size for path in payload.rglob('*') if path.is_file() and not path.is_symlink())
    return '\n'.join(
        [
            'pkgname = slopworld',
            'pkgbase = slopworld',
            f'pkgver = {arch_version(version)}-1',
            'pkgdesc = SlopWorld desktop client',
            'url = https://github.com/droserasprout/slopworld',
            f'builddate = {epoch}',
            'packager = SlopWorld',
            f'size = {size}',
            f'arch = {architecture}',
            'license = MIT',
            *(f'depend = {dependency}' for dependency in ARCH_DEPENDENCIES),
            '',
        ]
    )


def arch_bundle(payload: Path, output: Path, version: str, architecture: str, epoch: int) -> Path:
    # Tauri stages the executable, desktop entry, icons and licenses in its Debian payload.
    # Arch needs its own dependencies and package metadata around those same files, and
    # keeps licenses under /usr/share/licenses rather than Debian's doc copyright.
    documents = payload / 'usr/share/doc/slopworld'
    licenses = payload / 'usr/share/licenses/slopworld'
    licenses.mkdir(parents=True, exist_ok=True)
    (documents / 'copyright').replace(licenses / 'LICENSE')
    (documents / notices.FILE_NAME).replace(licenses / notices.FILE_NAME)
    if not any(documents.iterdir()):
        documents.rmdir()
    (payload / '.PKGINFO').write_text(arch_metadata(payload, version, architecture, epoch))
    archive = output / f'slopworld-{arch_version(version)}-1-{architecture}.pkg.tar.zst'
    paths = ['.PKGINFO', *sorted(path.name for path in payload.iterdir() if path.name != '.PKGINFO')]
    owners = ['--uid', '0', '--gid', '0', '--uname', 'root', '--gname', 'root']
    run(
        [
            'bsdtar',
            '--format=mtree',
            '--options=!all,use-set,type,uid,gid,mode,time,size,md5,sha256,link',
            *owners,
            '-czf',
            '.MTREE',
            *paths,
        ],
        cwd=payload,
    )
    run(['bsdtar', '--zstd', *owners, '-cf', str(archive), '.MTREE', *paths], cwd=payload)
    return archive


def require_baseline() -> None:
    release = platform.freedesktop_os_release()
    if (release.get('ID'), release.get('VERSION_ID')) != ('debian', '13'):
        raise ValueError('Build desktop packages on Debian 13 (trixie) to preserve the native library baseline.')
    run(['pkg-config', '--exists', 'webkit2gtk-4.1', 'gtk+-3.0'], cwd=CLIENT)


def release_name(kind: str, version: str, machine: str) -> str:
    """The published asset name, shared with the daemon and CLI packages."""
    if machine not in MACHINES:
        raise ValueError(f'Unsupported desktop architecture: {machine}')
    return container.desktop_names((container.DESKTOP_FORMATS[kind],), version, MACHINES[machine])[0]


def package(
    output: Path,
    version: str,
    formats: tuple[str, ...],
    *,
    frontend: Path | None = None,
    release_names: bool = False,
) -> list[Path]:
    arch_version(version)
    require_baseline()
    architecture = platform.machine()
    if 'arch' in formats and architecture not in ('x86_64', 'aarch64'):
        raise ValueError(f'Unsupported Arch architecture: {architecture}')
    epoch = int(os.environ.get('SOURCE_DATE_EPOCH', str(int(time.time()))))
    if epoch < 0:
        raise ValueError('SOURCE_DATE_EPOCH must be non-negative')
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.client-', dir=output) as work:
        workspace = Path(work)
        target = workspace / 'target'
        third_party = workspace / notices.FILE_NAME
        third_party.write_text(notices.generate('desktop'), encoding='utf-8')
        command = build_command(version, formats, frontend, third_party)
        run(command, cwd=CLIENT, env={**os.environ, 'CARGO_TARGET_DIR': str(target)})
        sources: dict[str, Path] = {}
        for kind in ('deb', 'rpm'):
            if kind not in formats and not (kind == 'deb' and 'arch' in formats):
                continue
            bundles = list((target / 'release/bundle' / kind).glob(f'*.{kind}'))
            if len(bundles) != 1:
                raise ValueError(f'Expected one fresh Tauri {kind} package, found {len(bundles)}')
            sources[kind] = bundles[0]
        if 'arch' in formats:
            payload = workspace / 'arch-payload'
            run(['dpkg-deb', '--extract', str(sources['deb']), str(payload)])
            sources['arch'] = arch_bundle(payload, workspace, version, architecture, epoch)
        results = []
        for kind in formats:
            source = sources[kind]
            destination = output / (release_name(kind, version, architecture) if release_names else source.name)
            source.replace(destination)
            results.append(destination)
        return results


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('format', choices=('all', *FORMATS), default=['all'], nargs='*')
    parser.add_argument('--version', help='Release version (defaults to the daemon version in this checkout)')
    parser.add_argument('--output', type=Path, default=ROOT / 'dist/client')
    parser.add_argument('--frontend', type=Path, help='Prebuilt client bundle to embed instead of building web/dist')
    parser.add_argument('--release-names', action='store_true', help='Name packages like the other release assets')
    parser.add_argument('--dry-run', action='store_true')
    args = parser.parse_args()
    version = args.version or tomllib.loads((ROOT / 'slopd/Cargo.toml').read_text())['package']['version']
    formats = FORMATS if 'all' in args.format else tuple(kind for kind in FORMATS if kind in args.format)
    if args.dry_run:
        log(f'Debian 13 build in {CLIENT}')
        log(shlex.join(build_command(version, formats, args.frontend)))
        if 'arch' in formats:
            log('dpkg-deb --extract <Tauri .deb> <Arch payload>')
            log('bsdtar writes .MTREE and the Arch archive from the extracted payload')
        log(f'Publish {", ".join(formats)} under {args.output.resolve()}')
        return
    for archive in package(args.output, version, formats, frontend=args.frontend, release_names=args.release_names):
        log(str(archive))


if __name__ == '__main__':
    run_main(main)
