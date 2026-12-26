"""Generate or check the public route index from the router and shared wire contract."""

from __future__ import annotations

import argparse
import re
from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from pathlib import Path

from tools import ROOT
from tools.protocol import wire_contract

OUTPUT = ROOT / 'docs/src/reference/api-routes.md'
REFERENCE = ROOT / 'docs/src/reference/api.md'
# api.md describes every WebSocket payload by hand; its tables must name each one.
WEBSOCKET_TABLES = {'events': '### Server events', 'messages': '### Client messages'}
# Routes merged outside router.rs and its auth layer (main.rs); api.md lists them by hand.
PUBLIC_SOURCES = (ROOT / 'slopd/src/api/browser_auth.rs', ROOT / 'slopd/src/api/web_bundle.rs')
PUBLIC_TABLE = '### Public routes {#public-routes}'


@dataclass(frozen=True)
class Route:
    method: str
    path: str
    handler: str
    scope: str


def matching_close(text: str, open_at: int) -> int:
    """Find a call's closing parenthesis while ignoring strings and comments."""

    depth = 0
    quote: str | None = None
    escaped = False
    comment = False
    i = open_at
    while i < len(text):
        char = text[i]
        nxt = text[i + 1] if i + 1 < len(text) else ''
        if comment:
            if char == '\n':
                comment = False
        elif quote:
            if escaped:
                escaped = False
            elif char == '\\':
                escaped = True
            elif char == quote:
                quote = None
        elif char == '/' and nxt == '/':
            comment = True
            i += 1
        elif char in '\'"':
            quote = char
        elif char == '(':
            depth += 1
        elif char == ')':
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return len(text)


def api_routes(files: dict[Path, str] | None = None) -> list[Route]:
    if files is None:
        files = {
            ROOT / name: (ROOT / name).read_text(encoding='utf-8')
            for name in ('slopd/src/shared/protocol.rs', 'slopd/src/api/router.rs')
        }
    routes: list[Route] = []
    wire_paths: dict[str, str] = {}
    route_paths: dict[str, str] = {}
    for path, text in files.items():
        if path != ROOT / 'slopd/src/shared/protocol.rs':
            continue
        for match in re.finditer(
            r"\bconst\s+([A-Z][A-Z0-9_]*)\s*:\s*&str\s*=\s*['\"]([^'\"]+)['\"]",
            text,
        ):
            wire_paths[match.group(1)] = match.group(2)
        routes_block = re.search(r'pub\(crate\)\s+mod\s+routes\s*\{(.*?)\n\}', text, re.DOTALL)
        if routes_block:
            for match in re.finditer(
                r"\bconst\s+([A-Z][A-Z0-9_]*)\s*:\s*&str\s*=\s*['\"]([^'\"]+)['\"]",
                routes_block.group(1),
            ):
                route_paths[match.group(1)] = match.group(2)
    method_pattern = re.compile(r'\b(get|post|put|delete|patch|head|options|trace)\s*\(\s*([A-Za-z_][A-Za-z0-9_]*)')
    for path, text in files.items():
        if path != ROOT / 'slopd/src/api/router.rs':
            continue
        for match in re.finditer(r'\.route\s*\(', text):
            end = matching_close(text, text.find('(', match.start()))
            body = text[match.end() : end]
            path_match = re.search(r"['\"]([^'\"]+)['\"]", body)
            path_value = path_match.group(1) if path_match else None
            if path_value is None:
                route_const = re.search(r'routes::([A-Z][A-Z0-9_]*)', body)
                if route_const:
                    path_value = route_paths.get(route_const.group(1))
                else:
                    const_match = re.search(r'shared::protocol::([A-Z][A-Z0-9_]*)', body)
                    path_value = wire_paths.get(const_match.group(1)) if const_match else None
            if path_value is None:
                raise ValueError(
                    f'unresolved API route path at {path.relative_to(ROOT)}:{text.count(chr(10), 0, match.start()) + 1}'
                )
            before = text[: match.start()]
            # Route families own middleware access; fail rather than silently label
            # a new family as accessible to scoped grants.
            functions = list(re.finditer(r'\bfn\s+(\w+)\s*\(', before))
            family = functions[-1].group(1) if functions else None
            if family not in {
                'root_routes',
                'root_io_routes',
                'root_preview_routes',
                'user_routes',
                'user_io_routes',
                'followup_routes',
                'worker_routes',
                'scoped_routes',
                'shared_routes',
                'board_routes',
                'flow_routes',
                'snapshot_routes',
            }:
                raise ValueError(f'unknown API route family: {family}')
            if family in {'user_routes', 'user_io_routes'}:
                scope = 'user'
            elif family in {'root_routes', 'root_io_routes', 'root_preview_routes'}:
                scope = 'root'
            else:
                scope = 'scoped'
            for method_match in method_pattern.finditer(body):
                routes.append(
                    Route(
                        method=method_match.group(1).upper(),
                        path=path_value,
                        handler=method_match.group(2),
                        scope=scope,
                    )
                )
    return sorted(routes, key=lambda r: (r.path, r.method))


def render() -> str:
    http = wire_contract.load()['protocol']['http']
    payloads = {
        (method, route['path']): types
        for route in http['routes'].values()
        for method, types in route['protobuf'].items()
    }
    lines = [
        '<!-- Generated by tools/docs/api_docs.py. Do not edit. -->',
        '# API route inventory',
        '',
        'Find endpoint paths and message types here. See the [API contract](api.md)',
        'for encoding, errors, and authorization. `Empty` means no body.',
        '',
        'Route access groups describe middleware placement. `scoped` does not promise',
        'access to every scoped credential: handlers also enforce permissions. `root` admits',
        'the root token and agents with SlopWorld control, `user` the root token alone.',
        'See [Authorization](api.md#authorization).',
        'Routes served without a token are listed under [Public routes](api.md#public-routes).',
        '',
    ]
    routes = api_routes()
    media = {('GET', route['path']): route['response'] for route in http['media'].values()}
    discovered = {(route.method, route.path) for route in routes if route.path != '/ws'}
    if discovered != payloads.keys() | media.keys():
        raise ValueError(
            f'HTTP route inventory differs from wire contract: {discovered ^ (payloads.keys() | media.keys())}'
        )
    families = {
        'sessions': 'Sessions and permissions',
        'tasks': 'Tasks and workers',
        'workers': 'Tasks and workers',
        'projects': 'Projects and worktrees',
        'worktrees': 'Projects and worktrees',
        'templates': 'Agent templates',
        'config': 'Configuration and state',
        'settings': 'Configuration and state',
        'state': 'Configuration and state',
        'presets': 'Configuration and state',
        'browse': 'Workspace and files',
        'read': 'Workspace and files',
        'files': 'Workspace and files',
        'git': 'Workspace and files',
        'image': 'Workspace and files',
        'search': 'Workspace and files',
        'highlight': 'Workspace and files',
        'library': 'Library and actions',
        'run': 'Library and actions',
        'file-action': 'Library and actions',
        'open-apps': 'Library and actions',
        'flows': 'Flows and Inbox',
        'runs': 'Flows and Inbox',
        'inbox': 'Flows and Inbox',
        'decisions': 'Flows and Inbox',
    }
    groups: dict[str, list[Route]] = {}
    for route in routes:
        if route.path == '/ws':
            continue
        if (route.method, route.path) in media:
            groups.setdefault('Radio relay', []).append(route)
            continue
        parts = route.path.split('/')
        if len(parts) < 3 or parts[1] != 'api':
            raise ValueError(f'HTTP route must have an /api/<family> path: {route.path}')
        family = parts[2]
        groups.setdefault(families.get(family, 'Integrations and diagnostics'), []).append(route)
    for family, entries in groups.items():
        lines.extend(
            [
                f'## {family}',
                '',
                '| Method | Path | Route access group | Request body | Response |',
                '| --- | --- | --- | --- | --- |',
            ]
        )
        for route in entries:
            key = (route.method, route.path)
            request, response = ('Empty', media[key]) if key in media else payloads[key]
            lines.append(f'| `{route.method}` | `{route.path}` | `{route.scope}` | `{request}` | `{response}` |')
        lines.append('')
    lines.extend(
        [
            '## WebSocket',
            '',
            '`GET /ws` upgrades to a WebSocket connection. See the',
            '[WebSocket contract](api.md#websocket) for the handshake and subprotocol.',
            '',
            '| Direction | Message |',
            '| --- | --- |',
            '| Client → daemon | `ClientMessage` |',
            '| Daemon → client | `Event` |',
        ]
    )
    return '\n'.join(lines) + '\n'


def table_names(text: str, heading: str) -> list[str]:
    """Backticked names in the first column of the table under `heading`."""

    lines = text.splitlines()
    if heading not in lines:
        raise ValueError(f'{REFERENCE.relative_to(ROOT)} has no {heading!r} section')
    names: list[str] = []
    for line in lines[lines.index(heading) + 1 :]:
        if line.startswith('#'):
            break
        cells = line.split('|')
        if len(cells) > 2:
            names += re.findall(r'`(\w+)`', cells[1])
    return names


def websocket_gaps(text: str | None = None) -> list[str]:
    """Payloads the API reference tables leave out or name without a wire counterpart."""

    if text is None:
        text = REFERENCE.read_text(encoding='utf-8')
    websocket = wire_contract.load()['protocol']['websocket']
    gaps: list[str] = []
    for section, heading in WEBSOCKET_TABLES.items():
        documented = table_names(text, heading)
        expected = websocket[section]
        gaps += [f'{heading}: missing `{name}`' for name in expected if name not in documented]
        gaps += [f'{heading}: unknown `{name}`' for name in documented if name not in expected]
    return gaps


def public_routes(files: dict[str, str] | None = None) -> set[tuple[str, str]]:
    """(method, path) pairs the unauthenticated routers serve."""

    if files is None:
        files = {source.name: source.read_text(encoding='utf-8') for source in PUBLIC_SOURCES}
    found: set[tuple[str, str]] = set()
    for name, text in files.items():
        for match in re.finditer(r'\.route\s*\(', text):
            body = text[match.end() : matching_close(text, text.find('(', match.start()))]
            path = re.search(r"['\"]([^'\"]+)['\"]", body)
            if path is None:
                raise ValueError(f'unresolved public route path in {name}')
            found |= {(method.upper(), path[1]) for method in re.findall(r'\b(get|post|put|delete|patch)\s*\(', body)}
    return found


def public_gaps(text: str | None = None, files: dict[str, str] | None = None) -> list[str]:
    """Public routes the api.md table leaves out or names without a source route."""

    if text is None:
        text = REFERENCE.read_text(encoding='utf-8')
    lines = text.splitlines()
    if PUBLIC_TABLE not in lines:
        raise ValueError(f'{REFERENCE.relative_to(ROOT)} has no {PUBLIC_TABLE!r} section')
    documented: set[tuple[str, str]] = set()
    for line in lines[lines.index(PUBLIC_TABLE) + 1 :]:
        if line.startswith('#'):
            break
        cells = [cell.strip().strip('`') for cell in line.split('|')]
        if len(cells) > 3 and re.fullmatch(r'[A-Z]+', cells[1]):
            documented.add((cells[1], cells[2]))
    expected = public_routes(files)
    gaps = [f'{PUBLIC_TABLE}: missing `{m} {p}`' for m, p in sorted(expected - documented)]
    gaps += [f'{PUBLIC_TABLE}: unknown `{m} {p}`' for m, p in sorted(documented - expected)]
    return gaps


def main(args: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true', help='compare the output without modifying the checkout')
    options = parser.parse_args(args)
    content = render()
    gaps = websocket_gaps()
    if gaps:
        parser.exit(
            1,
            f'{REFERENCE.relative_to(ROOT)} WebSocket tables differ from shared/protocol.yaml:\n'
            + '\n'.join(gaps)
            + '\n',
        )
    gaps = public_gaps()
    if gaps:
        parser.exit(
            1,
            f'{REFERENCE.relative_to(ROOT)} public routes differ from {", ".join(source.name for source in PUBLIC_SOURCES)}:\n'
            + '\n'.join(gaps)
            + '\n',
        )
    if not options.check:
        OUTPUT.write_text(content, encoding='utf-8')
        print(OUTPUT)
    elif not OUTPUT.is_file() or OUTPUT.read_text(encoding='utf-8') != content:
        parser.exit(1, f'stale {OUTPUT.relative_to(ROOT)}; run just generate-api-docs\n')


if __name__ == '__main__':
    main()
