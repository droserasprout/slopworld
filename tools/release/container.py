"""Own release container execution and atomic artifact handoff.

Native packagers own version conversion, payload staging, and archive formats.
`tools.release.client` owns the desktop app's Tauri build and its Arch wrapper.
"""

import os
import shlex
import sys
import tempfile
from pathlib import Path

from tools import ROOT
from tools.release import staging
from tools.release.arch import arch_version
from tools.release.debian import debian_version
from tools.release.fedora import rpm_version
from tools.utils import command
from tools.utils import run
from tools.utils import run_main

DESKTOP_PRODUCT = 'slopworld'
# The desktop build's package formats, by the distribution that installs them.
DESKTOP_FORMATS = {'deb': 'debian', 'rpm': 'fedora', 'arch': 'arch'}

# Engine subcommands that take extra arguments from the environment.
# Cargo reads .cargo/config.toml from its working directory, not the manifest's, so the
# daemon's env pins and linker flags apply only when cargo runs inside slopd/.
DAEMON_CRATE = 'slopd'
EXTRA_ARGUMENTS = {'build': 'CONTAINER_BUILD_ARGS', 'run': 'CONTAINER_RUN_ARGS'}
# Every packaging image builds with rustup, which reads rust-toolchain.toml from the mounted
# checkout: installing it first makes a missing or unreachable pin fail before any compile.
TOOLCHAIN_INSTALL = 'rustup toolchain install; rustc --version; '


def engine(subcommand: str, *arguments: str) -> list[str]:
    """CONTAINER and its *_ARGS are shell words (quotes honored, nothing expanded) for recipes and tools alike."""
    extra = shlex.split(os.environ.get(EXTRA_ARGUMENTS[subcommand], ''))
    return [*command('CONTAINER', 'podman'), subcommand, *extra, *arguments]


def package(
    distribution: str,
    output: Path,
    revision: str,
    version: str,
    *,
    product: str,
    architecture: str = 'amd64',
) -> Path:
    return package_products(distribution, output, revision, version, product=product, architecture=architecture)[0]


def package_native(
    distribution: str, output: Path, revision: str, version: str, architecture: str = 'amd64'
) -> list[Path]:
    """Build once per distribution, then publish the native products together."""
    return package_products(distribution, output, revision, version, product='native', architecture=architecture)


def archive_names(distribution: str, version: str, product: str, architecture: str) -> tuple[str, str]:
    machine = 'x86_64' if architecture == 'amd64' else 'aarch64'
    if distribution == 'arch':
        if architecture != 'amd64':
            raise ValueError('Arch packages require amd64')
        arch_version(version)
        name = f'{product}-{version}-{machine}.pkg.tar.zst'
        return name, name
    if distribution == 'debian':
        return f'{product}_{debian_version(version)}_{architecture}.deb', f'{product}-{version}-{architecture}.deb'
    if distribution == 'fedora':
        return f'{product}-{rpm_version(version)}-1.{machine}.rpm', f'{product}-{version}-{machine}.rpm'
    raise ValueError(f'Unsupported distribution: {distribution}')


def package_products(
    distribution: str, output: Path, revision: str, version: str, *, product: str, architecture: str = 'amd64'
) -> list[Path]:
    if product not in ('native', *staging.NATIVE_PRODUCTS) or architecture not in ('amd64', 'arm64'):
        raise ValueError('Unsupported product or architecture')
    products = staging.NATIVE_PRODUCTS if product == 'native' else (product,)
    names = [archive_names(distribution, version, name, architecture) for name in products]
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    # Fresh output prevents stale package reuse; the same filesystem allows atomic rename.
    with tempfile.TemporaryDirectory(prefix=f'.{distribution}-container-', dir=output) as temporary:
        workspace = Path(temporary)
        # Docker preserves the host runner's UID on /output. Arch's Bubblewrap
        # maps container root to an ordinary UID, which must traverse this mount
        # to reach its own writable staging directory. TemporaryDirectory is 0700.
        workspace.chmod(0o755)
        compile_package(ROOT, distribution, workspace, revision, version, product=product, architecture=architecture)
        # Validate the whole set before replacing any previous artifact.
        for generated_name, _ in names:
            generated = workspace / generated_name
            if not generated.is_file() or generated.stat().st_size == 0:
                raise ValueError(f'Missing or empty container package: {generated_name}')
        archives = []
        for generated_name, archive_name in names:
            archive = output / archive_name
            (workspace / generated_name).replace(archive)
            archives.append(archive)
    return archives


def compile_package(
    root: Path,
    distribution: str,
    output: Path,
    revision: str,
    version: str,
    *,
    product: str,
    architecture: str = 'amd64',
) -> None:
    suffix = '' if architecture == 'amd64' else '-arm64'
    image = f'slopworld-{distribution}{suffix}-release'
    run(
        engine(
            'build',
            '--platform',
            f'linux/{architecture}',
            '-t',
            image,
            '-f',
            str(root / f'packaging/{distribution}/Dockerfile'),
            str(root / f'packaging/{distribution}'),
        )
    )
    cache = root / f'dist/{distribution}{suffix}-build'
    mounts = []
    for name, destination in (
        ('target', '/build/target'),
        ('registry', '/usr/local/cargo/registry'),
        ('git', '/usr/local/cargo/git'),
    ):
        directory = cache / name
        directory.mkdir(parents=True, exist_ok=True)
        mounts.extend(['--volume', f'{directory}:{destination}'])
    common = Path(
        run(['git', 'rev-parse', '--git-common-dir'], cwd=root, capture_output=True, text=True).stdout.strip()
    )
    if not common.is_absolute():
        common = (root / common).resolve()
    if not common.is_relative_to(root):
        mounts.extend(['--volume', f'{common}:{common}:ro'])
    # Compile against the target distribution and architecture while the checkout stays read-only.
    binary_dir = '/build/target/release'
    compile_command = TOOLCHAIN_INSTALL + f'(cd {DAEMON_CRATE} && cargo build --release --locked); '
    run(
        engine(
            'run',
            '--platform',
            f'linux/{architecture}',
            '--rm',
            # Arch's root makepkg wrapper needs nested Bubblewrap namespaces.
            *(['--privileged'] if distribution == 'arch' else []),
            # Allow SELinux access without relabeling repositories or worktree metadata.
            '--security-opt',
            'label=disable',
            '--volume',
            f'{root}:{root}:ro',
            '--volume',
            f'{output}:/output',
            *mounts,
            '--workdir',
            str(root),
            '--env',
            f'SLOPWORLD_BUILD_VERSION={version}',
            '--env',
            'CARGO_TARGET_DIR=/build/target',
            '--env',
            f'SLOPWORLD_DIST={root / staging.WEB_BUNDLE}',
            # Container and checkout owners may differ. Trust only this checkout.
            '--env',
            'GIT_CONFIG_COUNT=1',
            '--env',
            'GIT_CONFIG_KEY_0=safe.directory',
            '--env',
            f'GIT_CONFIG_VALUE_0={root}',
            image,
            'bash',
            '-euc',
            (
                compile_command
                + f'python3 -m pytest tools/release/test_{distribution}.py -q -p no:cacheprovider; '
                + f'python3 -m tools.release.native {distribution} --product {product} --stage-only --binary-dir {binary_dir} '
                '--output /output --revision "$1" --version "$2"'
            ),
            f'release-{distribution}',
            revision,
            version,
        )
    )


def desktop_names(distributions: tuple[str, ...], version: str, architecture: str) -> list[str]:
    return [archive_names(distribution, version, DESKTOP_PRODUCT, architecture)[1] for distribution in distributions]


def package_desktop(
    distributions: tuple[str, ...], output: Path, version: str, architecture: str = 'amd64'
) -> list[Path]:
    """Build the desktop app once on Debian 13 and publish one package per distribution."""
    if architecture not in ('amd64', 'arm64'):
        raise ValueError('Unsupported architecture')
    names = desktop_names(distributions, version, architecture)
    formats = [kind for kind, distribution in DESKTOP_FORMATS.items() if distribution in distributions]
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.desktop-container-', dir=output) as temporary:
        workspace = Path(temporary)
        workspace.chmod(0o755)
        compile_desktop(ROOT, workspace, version, formats, architecture)
        # Validate the whole set before replacing any previous artifact.
        for name in names:
            generated = workspace / name
            if not generated.is_file() or generated.stat().st_size == 0:
                raise ValueError(f'Missing or empty container package: {name}')
        archives = []
        for name in names:
            archive = output / name
            (workspace / name).replace(archive)
            archives.append(archive)
    return archives


def compile_desktop(root: Path, output: Path, version: str, formats: list[str], architecture: str = 'amd64') -> None:
    suffix = '' if architecture == 'amd64' else '-arm64'
    image = f'slopworld-desktop{suffix}-release'
    run(
        engine(
            'build',
            '--platform',
            f'linux/{architecture}',
            '-t',
            image,
            '-f',
            str(root / 'packaging/desktop/Dockerfile'),
            str(root / 'packaging/desktop'),
        )
    )
    cache = root / f'dist/desktop{suffix}-build'
    mounts = []
    for name, destination in (
        ('registry', '/usr/local/cargo/registry'),
        ('git', '/usr/local/cargo/git'),
        # tauri-build writes capability schemas beside the sources; the checkout is read-only.
        ('gen', str(root / 'web/src-tauri/gen')),
    ):
        directory = cache / name
        directory.mkdir(parents=True, exist_ok=True)
        mounts.extend(['--volume', f'{directory}:{destination}'])
    # The engine needs the ignored mount point to exist under the read-only checkout.
    (root / 'web/src-tauri/gen').mkdir(exist_ok=True)
    run(
        engine(
            'run',
            '--platform',
            f'linux/{architecture}',
            '--rm',
            '--security-opt',
            'label=disable',
            '--volume',
            f'{root}:{root}:ro',
            '--volume',
            f'{output}:/output',
            *mounts,
            '--workdir',
            str(root),
            image,
            'bash',
            '-euc',
            (
                TOOLCHAIN_INSTALL + 'python3 -m pytest tools/release/test_client.py -q -p no:cacheprovider; '
                'python3 -m tools.release.client "${@:3}" --version "$1" --frontend "$2" --release-names --output /output'
            ),
            'release-desktop',
            version,
            str(root / staging.WEB_BUNDLE),
            *formats,
        )
    )


def main() -> None:
    """Run `CONTAINER build|run ARGS...` for the just recipes."""
    if len(sys.argv) < 2 or sys.argv[1] not in EXTRA_ARGUMENTS:
        raise ValueError('usage: python -m tools.release.container build|run ARGS...')
    run(engine(sys.argv[1], *sys.argv[2:]), cwd=Path.cwd())


if __name__ == '__main__':
    run_main(main)
