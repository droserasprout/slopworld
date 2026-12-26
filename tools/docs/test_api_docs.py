"""Keep route discovery failures visible when router structure changes."""

from pathlib import Path

import pytest

from tools import ROOT
from tools.docs import api_docs
from tools.docs.api_docs import api_routes


def test_unresolved_route_path_fails() -> None:
    with pytest.raises(ValueError, match='unresolved API route path'):
        api_routes({ROOT / 'slopd/src/api/router.rs': 'fn root_routes() { router.route(UNKNOWN, get(handler)) }'})


def test_unknown_route_family_fails() -> None:
    with pytest.raises(ValueError, match='unknown API route family'):
        api_routes({ROOT / 'slopd/src/api/router.rs': 'fn new_routes() { router.route("/api/new", get(handler)) }'})


@pytest.mark.parametrize(
    ('family', 'scope'),
    [
        ('root_routes', 'root'),
        ('root_io_routes', 'root'),
        ('root_preview_routes', 'root'),
        ('user_routes', 'user'),
        ('user_io_routes', 'user'),
        ('scoped_routes', 'scoped'),
        ('followup_routes', 'scoped'),
        ('worker_routes', 'scoped'),
    ],
)
def test_route_families_retain_explicit_access_labels(family: str, scope: str) -> None:
    routes = api_routes(
        {ROOT / 'slopd/src/api/router.rs': f'fn {family}() {{ router.route("/api/example", post(handler)) }}'}
    )
    assert len(routes) == 1
    assert routes[0].scope == scope


def test_check_reports_a_stale_page_without_rewriting_it(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    page = tmp_path / 'api-routes.md'
    monkeypatch.setattr(api_docs, 'ROOT', tmp_path)
    monkeypatch.setattr(api_docs, 'OUTPUT', page)
    monkeypatch.setattr(api_docs, 'render', lambda: 'current')
    with pytest.raises(SystemExit, match='1'):
        api_docs.main(['--check'])
    assert not page.exists()
    page.write_text('stale')
    with pytest.raises(SystemExit, match='1'):
        api_docs.main(['--check'])
    assert page.read_text() == 'stale'
    assert 'run just generate-api-docs' in capsys.readouterr().err
    api_docs.main([])
    assert page.read_text() == 'current'
    api_docs.main(['--check'])


def test_reference_names_every_websocket_payload() -> None:
    assert api_docs.websocket_gaps() == []


def test_websocket_gaps_report_missing_and_unknown_payloads() -> None:
    reference = api_docs.REFERENCE.read_text(encoding='utf-8')
    edited = reference.replace('| `watch` |', '| `watched` |', 1)
    assert api_docs.websocket_gaps(edited) == [
        '### Client messages: missing `watch`',
        '### Client messages: unknown `watched`',
    ]


def test_public_routes_table_matches_the_public_routers() -> None:
    files = {'pair.rs': 'Router::new().route("/pair", get(page)).route("/pair/exchange", post(exchange))'}
    page = '### Public routes {#public-routes}\n\n| Method | Path | Serves |\n| --- | --- | --- |\n'
    assert (
        api_docs.public_gaps(page + '| `GET` | `/pair` | Page. |\n| `POST` | `/pair/exchange` | Code. |\n', files) == []
    )
    assert api_docs.public_gaps(page + '| `GET` | `/pair` | Page. |\n| `GET` | `/old` | Gone. |\n', files) == [
        '### Public routes {#public-routes}: missing `POST /pair/exchange`',
        '### Public routes {#public-routes}: unknown `GET /old`',
    ]
