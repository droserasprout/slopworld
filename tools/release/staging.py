"""Own distribution product lists, common system payloads, notices, and file permissions."""

import os
import re
import shutil
from pathlib import Path

from tools import ROOT
from tools import cli_completions
from tools.licenses import notices
from tools.utils import run

NATIVE_PRODUCTS = ('slopd', 'slopctl')
BINARIES = NATIVE_PRODUCTS
# Release slopd builds embed this bundle (SLOPWORLD_DIST). web/dist is not used:
# live deployments rebuild it in place and keep old hashed assets.
WEB_BUNDLE = 'dist/web'


def build_web_bundle(root: Path, version: str) -> Path:
    """Install locked client dependencies and build the bundle into an emptied directory."""
    bundle = root / WEB_BUNDLE
    shutil.rmtree(bundle, ignore_errors=True)
    run([os.environ['JUST_CMD'], f'VERSION={version}', 'client-install', 'client-bundle', str(bundle)])
    if not (bundle / 'index.html').is_file():
        raise ValueError(f'Client build produced no index.html in {bundle}')
    return bundle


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
        unit.write_text(packaged_unit(unit.read_text()))


def packaged_unit(contents: str) -> str:
    """Run /usr/bin/slopd and keep the source unit's PATH; packaging/arch/packages.sh matches this."""
    contents, count = re.subn(
        r'^(ExecStart=.*) %h/\.local/bin/slopd$', r'\1 /usr/bin/slopd', contents, flags=re.MULTILINE
    )
    if count != 1:
        raise ValueError('slopd.service has no ExecStart ending in %h/.local/bin/slopd')
    return contents


def stage_notices(payload: Path, copyright_path: str, product: str) -> None:
    """Install the SlopWorld license and, beside it, the product's third-party notices."""
    destination = payload / copyright_path
    copy_file(ROOT / 'LICENSE', destination)
    (destination.parent / notices.FILE_NAME).write_text(third_party_notices(product), encoding='utf-8')


def third_party_notices(product: str) -> str:
    """Generated from the build's own Cargo registry and web/node_modules; tests replace it."""
    return notices.generate(product)


def normalize_permissions(directory: Path, binaries: Path, executables: tuple[Path, ...] = ()) -> None:
    """Make distributable files independent of source modes and the build umask."""
    for path in (directory, *directory.rglob('*')):
        path.chmod(0o755 if path.is_dir() or path.parent == binaries or path in executables else 0o644)
