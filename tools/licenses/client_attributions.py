"""Build the Settings About inventory from the shipped Rust and npm graphs."""

import argparse
import json
import re
import subprocess
import tomllib
from pathlib import Path
from typing import Any
from typing import TypedDict

from tools import ROOT


class Component(TypedDict):
    name: str
    version: str
    license: str
    url: str


# A cargo metadata package or a package-lock entry, as parsed JSON.
Package = dict[str, Any]

TARGETS = ('x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu')
DESTINATION = ROOT / 'web/src/views/settings/attributions.json'
MANUAL = Path(__file__).with_name('client_components.toml')


def rust_packages(manifest: Path) -> list[Package]:
    """Cargo metadata packages linked into the shipped binaries for any release target.

    Only normal dependencies count; build and dev dependencies are not distributed.
    The notices generator reads the same graph for license texts.
    """
    found: dict[tuple[str, str, str], Package] = {}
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
            if package['id'] in visited - members:
                found[(package['name'], package['version'], package['source'] or '')] = package
    return [found[key] for key in sorted(found)]


def rust_source(package: Package) -> str:
    if (package['source'] or '').startswith('registry+'):
        return f'https://crates.io/crates/{package["name"]}/{package["version"]}'
    return package['repository'] or package['homepage'] or ''


def npm_source(name: str, version: str) -> str:
    return f'https://www.npmjs.com/package/{name}/v/{version}'


def rust_components(manifest: Path) -> list[Component]:
    components: list[Component] = []
    for package in rust_packages(manifest):
        name, version = package['name'], package['version']
        license_name = package['license']
        if not license_name:
            license_file = package['license_file']
            if not license_file:
                raise ValueError(f'{name} {version} needs a license attribution')
            license_name = f'See {license_file}'
        components.append(
            {
                'name': name,
                'version': version,
                'license': license_name,
                'url': rust_source(package),
            }
        )
    return components


def shipped_npm_packages() -> dict[str, Package]:
    """Lock entries by node_modules location for the packages bundled into the client."""
    lock = json.loads((ROOT / 'web/package-lock.json').read_text(encoding='utf-8'))
    return {location: package for location, package in lock['packages'].items() if location and not package.get('dev')}


def npm_name(location: str, package: Package) -> str:
    return package.get('name') or location.split('node_modules/')[-1]


def npm_components() -> list[Component]:
    return sorted(
        (
            {
                'name': name,
                'version': package['version'],
                'license': package['license'],
                'url': npm_source(name, package['version']),
            }
            for location, package in shipped_npm_packages().items()
            for name in [npm_name(location, package)]
        ),
        key=lambda entry: (entry['name'], entry['version']),
    )


def allowed_licenses() -> set[str]:
    return set(tomllib.loads((ROOT / 'deny.toml').read_text(encoding='utf-8'))['licenses']['allow'])


def license_allowed(expression: str, allow: set[str]) -> bool:
    """Evaluate an SPDX expression (AND, OR, WITH, parentheses; `/` as OR) against an allow-list.

    cargo-deny checks the Rust graphs with the same list; npm has no equivalent gate.
    """
    tokens = re.findall(r'\(|\)|/|[^\s()/]+', expression)
    position = 0

    def term() -> bool:
        nonlocal position
        token = tokens[position]
        position += 1
        if token == '(':
            result = disjunction()
            position += 1  # ')'
            return result
        if position < len(tokens) and tokens[position] == 'WITH':
            token = f'{token} WITH {tokens[position + 1]}'
            position += 2
        return token in allow

    def conjunction() -> bool:
        nonlocal position
        result = term()
        while position < len(tokens) and tokens[position] == 'AND':
            position += 1
            result = term() and result
        return result

    def disjunction() -> bool:
        nonlocal position
        result = conjunction()
        while position < len(tokens) and tokens[position] in ('OR', '/'):
            position += 1
            result = conjunction() or result
        return result

    return disjunction()


def manual_components() -> dict[str, list[dict[str, str]]]:
    return tomllib.loads(MANUAL.read_text(encoding='utf-8'))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    npm = npm_components()
    # The About page shows name, license and link; vendored license texts go to the notices file.
    manual = {
        section: [{key: value for key, value in entry.items() if key != 'license_file'} for entry in entries]
        for section, entries in manual_components().items()
    }
    allow = allowed_licenses()
    denied = [
        f'{entry["name"]} {entry["version"]}: {entry["license"]}'
        for entry in npm
        if not license_allowed(entry['license'], allow)
    ]
    if denied:
        parser.exit(1, 'npm packages outside the deny.toml license allow-list:\n' + '\n'.join(denied) + '\n')
    inventory = {
        'daemon': rust_components(Path('slopd/Cargo.toml')),
        'desktop': rust_components(Path('web/src-tauri/Cargo.toml')),
        'npm': npm,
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
