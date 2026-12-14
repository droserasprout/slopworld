"""Write a product's third-party notices: every shipped crate, npm package and asset with its license texts.

Release packaging and the sidecar image install the result as THIRD_PARTY_LICENSES next to the
SlopWorld LICENSE (`tools/release/staging.py`, `tools/release/client.py`, `docker/Dockerfile`).
`client_attributions` owns the shipped dependency graphs and the asset list; this module only
collects the license files those packages carry. Crate sources come from Cargo's registry
(`cargo metadata` fetches them) and npm packages from `web/node_modules`, so run it after the
build that produced the binary.
"""

import argparse
import hashlib
import re
from dataclasses import dataclass
from dataclasses import field
from pathlib import Path

from tools import ROOT
from tools.licenses import client_attributions

DAEMON = Path('slopd/Cargo.toml')
DESKTOP = Path('web/src-tauri/Cargo.toml')
# Crate graph and whether the product embeds the web client (npm packages and artwork).
PRODUCTS = {
    'slopd': (DAEMON, True),
    'slopctl': (DAEMON, False),
    'desktop': (DESKTOP, True),
}
FILE_NAME = 'THIRD_PARTY_LICENSES'
# Top-level files that carry license terms, copyright or required notices.
LICENSE_FILE = re.compile(r'(UN)?LICEN[CS]E|COPYING|COPYRIGHT|NOTICE', re.IGNORECASE)
RULE = '=' * 78


@dataclass
class Entry:
    name: str
    version: str
    license: str
    url: str
    texts: list[tuple[str, str]] = field(default_factory=list)  # (file name, text)


def license_texts(directory: Path, declared: str | None = None) -> list[tuple[str, str]]:
    paths = {path for path in directory.iterdir() if path.is_file() and LICENSE_FILE.match(path.name)}
    if declared and (directory / declared).is_file():
        paths.add(directory / declared)
    return [(path.name, path.read_text(encoding='utf-8', errors='replace')) for path in sorted(paths)]


def rust_entries(manifest: Path) -> list[Entry]:
    entries = []
    for package in client_attributions.rust_packages(manifest):
        directory = Path(package['manifest_path']).parent
        entries.append(
            Entry(
                package['name'],
                package['version'],
                package['license'] or f'See {package["license_file"]}',
                client_attributions.rust_source(package),
                license_texts(directory, package['license_file']),
            )
        )
    return entries


def npm_entries() -> list[Entry]:
    entries = []
    for location, package in client_attributions.shipped_npm_packages().items():
        directory = ROOT / 'web' / location
        if not directory.is_dir():
            raise FileNotFoundError(f'{directory} is missing; run just client-install first')
        name = client_attributions.npm_name(location, package)
        url = client_attributions.npm_source(name, package['version'])
        entries.append(Entry(name, package['version'], package['license'], url, license_texts(directory)))
    return sorted(entries, key=lambda entry: (entry.name, entry.version))


def asset_entries() -> list[Entry]:
    return [
        Entry(
            asset['name'],
            '',
            asset['license'],
            asset['url'],
            [(Path(path).name, (ROOT / path).read_text(encoding='utf-8'))],
        )
        for asset in client_attributions.manual_components()['assets']
        for path in [asset['license_file']]
    ]


def render(product: str, sections: list[tuple[str, list[Entry]]]) -> str:
    """Index every component, then print each distinct license text once with its users.

    Hundreds of crates carry byte-identical Apache-2.0 and MIT texts; deduplication keeps
    the file readable while each component still points at its own texts.
    """
    numbers: dict[str, int] = {}
    texts: list[tuple[str, list[str]]] = []
    lines = [
        f'Third-party software distributed with {product}',
        '',
        'Each component lists its declared license, the numbers of the license texts',
        'it ships (they follow the index) and where its source is published. A',
        'component with no number ships no license file; its declared license applies.',
        '',
    ]
    for title, entries in sections:
        lines += [RULE, title, RULE, '']
        for entry in entries:
            label = f'{entry.name} {entry.version}'.strip()
            references = []
            for file_name, text in entry.texts:
                key = hashlib.sha256(text.strip().encode()).hexdigest()
                if key not in numbers:
                    numbers[key] = len(texts) + 1
                    texts.append((text.strip(), []))
                texts[numbers[key] - 1][1].append(f'{label} ({file_name})')
                references.append(f'[{numbers[key]}]')
            lines.append(f'{label}: {entry.license}' + (f'  {" ".join(references)}' if references else ''))
            # The source location also satisfies MPL-2.0's source-availability notice.
            lines.append(f'    {entry.url}')
        lines.append('')
    lines += [RULE, 'License texts', RULE, '']
    for number, (text, users) in enumerate(texts, start=1):
        if number > 1:
            lines += ['-' * 78, '']
        lines += [f'[{number}] Used by:', *(f'    {user}' for user in users), '', text, '']
    return '\n'.join(lines)


def generate(product: str) -> str:
    manifest, web = PRODUCTS[product]
    sections = [('Rust crates', rust_entries(manifest))]
    if web:
        sections += [('npm packages (web client)', npm_entries()), ('Artwork and fonts', asset_entries())]
    return render(product, sections)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('product', choices=PRODUCTS)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(generate(args.product), encoding='utf-8')


if __name__ == '__main__':
    main()
