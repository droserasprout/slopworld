"""Check that the hand-written settings-file reference names every config.toml key.

The key tables in docs/src/reference/config.md are written by hand; this check reads the
serde structs in slopd/src/config/daemon.rs and fails when a key is missing from the page or
the page names a key the structs do not have. Types, defaults and descriptions stay manual.
"""

from __future__ import annotations

import argparse
import re

from tools import ROOT

SOURCE = ROOT / 'slopd/src/config/daemon.rs'
REFERENCE = ROOT / 'docs/src/reference/config.md'
# Each settings table and the struct that owns it (config/settings.rs).
TABLES = {'daemon': 'Daemon', 'defaults': 'Defaults'}
MAP = re.compile(r'(?:std::collections::)?BTreeMap<String,\s*(.+)>')
FIELD = re.compile(r'^\s*pub (\w+):\s*(.+?),\s*$', re.MULTILINE)
PLACEHOLDER = '<>'


def structs(source: str) -> dict[str, list[tuple[str, str]]]:
    """Public fields of each named-field struct, in declaration order."""

    found: dict[str, list[tuple[str, str]]] = {}
    for match in re.finditer(r'pub struct (\w+) \{(.*?)\n\}', source, re.DOTALL):
        found[match[1]] = FIELD.findall(match[2])
    return found


def keys(source: str) -> dict[str, list[str]]:
    """Every settable leaf per table as a dotted path; map keys read as `<>`."""

    known = structs(source)

    def leaves(type_name: str, prefix: str) -> list[str]:
        if map_match := MAP.fullmatch(type_name):
            return leaves(map_match[1], f'{prefix}.{PLACEHOLDER}')
        if type_name not in known:
            return [prefix]
        return [key for name, field in known[type_name] for key in leaves(field, f'{prefix}.{name}')]

    result: dict[str, list[str]] = {}
    for table, struct in TABLES.items():
        if struct not in known:
            raise ValueError(f'{SOURCE.relative_to(ROOT)} has no struct {struct}')
        result[table] = [key.removeprefix('.') for key in leaves(struct, '')]
    return result


def documented(text: str) -> dict[str, list[str]]:
    """Backticked keys in the first column of each `## `[table]`` section's table."""

    result: dict[str, list[str]] = {table: [] for table in TABLES}
    table: str | None = None
    for line in text.splitlines():
        if line.startswith('## '):
            heading = re.fullmatch(r'## `\[(\w+)\]`', line)
            table = heading[1] if heading and heading[1] in TABLES else None
        elif table and line.startswith('| `'):
            result[table].append(line.split('|')[1].strip().strip('`'))
    for table, entries in result.items():
        if not entries:
            raise ValueError(f'{REFERENCE.relative_to(ROOT)} has no `[{table}]` key table')
    return result


def pattern(key: str) -> re.Pattern[str]:
    """A documented key with `<name>` placeholders, matching source keys segment by segment."""

    parts = [r'(<>|\w+)' if re.fullmatch(r'<\w+>', part) else re.escape(part) for part in key.split('.')]
    return re.compile(r'\.'.join(parts))


def gaps(source: str | None = None, text: str | None = None) -> list[str]:
    """Keys the page leaves out, names without a source field, or whose names it never lists."""

    if source is None:
        source = SOURCE.read_text(encoding='utf-8')
    if text is None:
        text = REFERENCE.read_text(encoding='utf-8')
    expected = keys(source)
    found: list[str] = []
    for table, entries in documented(text).items():
        patterns = {entry: pattern(entry) for entry in entries}
        for key in expected[table]:
            matches = [match for rule in patterns.values() if (match := rule.fullmatch(key))]
            if not matches:
                found.append(f'[{table}]: missing `{key}`')
                continue
            # A placeholder that stands for a field name must still have that name on the page.
            for match in matches:
                found += [
                    f'[{table}]: `{key}` does not list `{name}`'
                    for name in match.groups()
                    if name != PLACEHOLDER and f'`{name}`' not in text
                ]
        for entry, rule in patterns.items():
            if not any(rule.fullmatch(key) for key in expected[table]):
                found.append(f'[{table}]: unknown `{entry}`')
    return found


def main(args: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.parse_args(args)
    found = gaps()
    if found:
        parser.exit(
            1,
            f'{REFERENCE.relative_to(ROOT)} differs from {SOURCE.relative_to(ROOT)}:\n' + '\n'.join(found) + '\n',
        )


if __name__ == '__main__':
    main()
