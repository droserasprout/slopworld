"""Own distribution product lists, common system payloads, notices, and file permissions."""

import shutil
from pathlib import Path

from tools import ROOT
from tools import cli_completions

NATIVE_PRODUCTS = ('slopd', 'slopctl')
PRODUCTS = (*NATIVE_PRODUCTS, 'slopcar')
BINARIES = NATIVE_PRODUCTS


def copy_file(source: Path, destination: Path) -> None:
    if not source.is_file() or source.stat().st_size == 0:
        raise ValueError(f'Missing or empty release input: {source}')
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, destination)


def metadata(directory: Path, revision: str, version: str) -> None:
    (directory / 'REVISION').write_text(revision + '\n')
    (directory / 'VERSION').write_text(version + '\n')


def stage_system(payload: Path, binary_dir: Path, product: str) -> None:
    """Stage one native product; no file is owned by two packages."""
    if product not in NATIVE_PRODUCTS:
        raise ValueError(f'Unsupported native product: {product}')
    target = payload / 'usr/bin' / product
    copy_file(binary_dir / product, target)
    target.chmod(0o755)
    if product != 'slopd':
        cli_completions.stage(ROOT / 'packaging/completions', payload / 'usr/share', (product,))
    if product == 'slopd':
        unit = payload / 'usr/lib/systemd/user/slopd.service'
        copy_file(ROOT / 'slopd/slopd.service', unit)
        unit.write_text(unit.read_text().replace('%h/.local/bin/slopd', '/usr/bin/slopd'))


def stage_notices(payload: Path, copyright_path: str) -> None:
    destination = payload / copyright_path
    copy_file(ROOT / 'LICENSE', destination)
    shutil.copytree(ROOT / 'licenses', destination.parent / 'third-party')


def normalize_permissions(directory: Path, binaries: Path, executables: tuple[Path, ...] = ()) -> None:
    """Make distributable files independent of source modes and the build umask."""
    for path in (directory, *directory.rglob('*')):
        path.chmod(0o755 if path.is_dir() or path.parent == binaries or path in executables else 0o644)


def stage_sidecar(payload: Path, binary_dir: Path, revision: str, version: str) -> None:
    """Stage the independent host launcher without daemon or service files."""
    copy_file(binary_dir / 'slopcar', payload / 'usr/bin/slopcar')
    cli_completions.stage(ROOT / 'packaging/completions', payload / 'usr/share', ('slopcar',))
    notices = payload / 'usr/share/licenses/slopcar'
    copy_file(ROOT / 'LICENSE', notices / 'LICENSE')
    copy_file(ROOT / 'licenses/slopcar/THIRD-PARTY-NOTICES.txt', notices / 'THIRD-PARTY-NOTICES.txt')
    documentation = payload / 'usr/share/doc/slopcar'
    copy_file(ROOT / 'slopcar/README.md', documentation / 'README.md')
    metadata(documentation, revision, version)
    normalize_permissions(payload, payload / 'usr/bin')
