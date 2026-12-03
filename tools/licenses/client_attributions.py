"""Build the Settings About inventory from the shipped Rust and npm graphs."""

import argparse
import json
import subprocess
import tomllib
from pathlib import Path
from typing import TypedDict

from tools import ROOT


class Component(TypedDict):
    name: str
    version: str
    license: str
    url: str


TARGETS = ('x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu')
DESTINATION = ROOT / 'web/src/views/settings/attributions.json'


def rust_components(manifest: Path) -> list[Component]:
    found: dict[tuple[str, str, str], Component] = {}
    for target in TARGETS:
        metadata = json.loads(
            subprocess.check_output(
                [
                    'cargo',
                    'metadata',
                    '--locked',
                    '--format-version=1',
                    '--manifest-path',
                    str(ROOT / manifest),
                    '--filter-platform',
                    target,
                ],
                text=True,
                cwd=ROOT,
            )
        )
        graph = metadata['resolve']
        nodes = {node['id']: node for node in graph['nodes']}
        pending = [graph['root']]
        visited: set[str] = set()
        while pending:
            package_id = pending.pop()
            if package_id in visited:
                continue
            visited.add(package_id)
            pending.extend(
                dep['pkg']
                for dep in nodes[package_id]['deps']
                if any(kind['kind'] is None for kind in dep['dep_kinds'])
            )
        members = set(metadata['workspace_members'])
        for package in metadata['packages']:
            if package['id'] not in visited - members:
                continue
            name, version = package['name'], package['version']
            license_name = package['license']
            if not license_name:
                license_file = package['license_file']
                if not license_file:
                    raise ValueError(f'{name} {version} needs a license attribution')
                license_name = f'See {license_file}'
            found[(name, version, package['source'] or '')] = {
                'name': name,
                'version': version,
                'license': license_name,
                'url': f'https://crates.io/crates/{name}/{version}'
                if (package['source'] or '').startswith('registry+')
                else package['repository'] or package['homepage'] or '',
            }
    return [found[key] for key in sorted(found)]


def npm_components() -> list[Component]:
    lock = json.loads((ROOT / 'web/package-lock.json').read_text(encoding='utf-8'))
    return sorted(
        (
            {
                'name': name,
                'version': package['version'],
                'license': package['license'],
                'url': f'https://www.npmjs.com/package/{name}/v/{package["version"]}',
            }
            for location, package in lock['packages'].items()
            if location and not package.get('dev')
            for name in [package.get('name') or location.split('node_modules/')[-1]]
        ),
        key=lambda entry: (entry['name'], entry['version']),
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    manual = tomllib.loads(Path(__file__).with_name('client_components.toml').read_text(encoding='utf-8'))
    inventory = {
        'daemon': rust_components(Path('slopd/Cargo.toml')),
        'desktop': rust_components(Path('web/src-tauri/Cargo.toml')),
        'npm': npm_components(),
        **manual,
    }
    result = json.dumps(inventory, indent=2, ensure_ascii=False) + '\n'
    if args.check:
        if not DESTINATION.exists() or DESTINATION.read_text(encoding='utf-8') != result:
            parser.exit(1, 'About inventory is out of date. Run just generate-client-attributions.\n')
        return
    DESTINATION.write_text(result, encoding='utf-8')


if __name__ == '__main__':
    main()
