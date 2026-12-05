"""Update the vendored file icons from upstream.

Usage: uv run --locked python -m tools.assets.fileicons

Downloads every icon named in assets/fileicons/manifest.toml into
assets/fileicons/svg. The web client imports those SVG files directly, so builds
never need network access. Review licenses/material-icon-theme/LICENSE.txt when
you update the SVG files.
"""

import sys
import tomllib
import urllib.request

from tools import ROOT

SRC = ROOT / 'assets' / 'fileicons' / 'svg'
MANIFEST = ROOT / 'assets' / 'fileicons' / 'manifest.toml'

UPSTREAM = 'https://raw.githubusercontent.com/material-extensions/vscode-material-icon-theme/main/icons/{}.svg'


def names() -> list[str]:
    with MANIFEST.open('rb') as f:
        return list(tomllib.load(f).keys())


def fetch(icons: list[str]) -> bool:
    SRC.mkdir(parents=True, exist_ok=True)
    failed = False
    for name in icons:
        url = UPSTREAM.format(name)
        try:
            with urllib.request.urlopen(url, timeout=30) as r:
                body = r.read()
        except (OSError, ValueError) as e:
            print(f'  {name}: {e}', file=sys.stderr)
            failed = True
            continue
        with (SRC / f'{name}.svg').open('wb') as f:
            f.write(body)
        print(f'  {name}')
    return not failed


def main() -> int:
    icons = names()
    print(f'fetching {len(icons)} icons')
    return 0 if fetch(icons) else 1


if __name__ == '__main__':
    sys.exit(main())
