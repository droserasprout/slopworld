"""Check the HTTP suite's schedule, Server-Timing parsing and statistics without a daemon."""

from collections import Counter
from pathlib import Path
from unittest.mock import patch

from bench import http_load


def fixture_daemon() -> http_load.Daemon:
    checkouts = [Path(f'/bench/checkout-{index}') for index in range(http_load.CHECKOUTS)]
    return http_load.Daemon('http://127.0.0.1:1', 'token', Path('/bench'), checkouts, None, {})  # type: ignore[arg-type]


def test_server_timing_reads_durations_and_skips_malformed_metrics() -> None:
    header = 'lock;dur=1.500, reload;desc="x";dur=0.25, app;dur=bad, total;dur=3, ;dur=9'
    assert http_load.server_timing(header) == {'lock': 1.5, 'reload': 0.25, 'total': 3.0}
    assert http_load.server_timing(None) == {}


def test_percentiles_use_nearest_rank_and_tolerate_empty_lanes() -> None:
    values = [float(value) for value in range(1, 101)]
    assert http_load.percentile(values, 50) == 51.0
    assert http_load.percentile(values, 99) == 99.0
    assert http_load.percentile(values, 100) == 100.0
    assert http_load.percentile([], 50) == 0.0


def test_polling_schedule_follows_client_intervals_and_alternates_writes() -> None:
    daemon = fixture_daemon()
    with (
        patch.object(http_load, 'encode', side_effect=lambda message, text: text.encode()),
        patch.object(http_load, 'SPEED', 1.0),
    ):
        reads = http_load.polling_schedule(daemon, 10.0, with_writes=False)
        mixed = http_load.polling_schedule(daemon, 10.0, with_writes=True)
    counts = Counter(request.case for _, request in reads)
    # Git every 5 s per checkout, boards every 5 s, tasks and worktrees every 10 s.
    assert counts == {
        'GET /api/git': 2 * http_load.CHECKOUTS,
        'GET /api/boards': 2,
        'GET /api/tasks': 1,
        'GET /api/worktrees': 1,
    }
    dues = [due for due, _ in reads if due is not None]
    assert len(dues) == len(reads)
    assert dues == sorted(dues)
    mutations = [request.body for _, request in mixed if request.method != 'GET']
    assert mutations[:3] == [
        b'project: "bench-0" stage_all {}',
        b'device_json: "{\\"bench\\": true}"',
        b'project: "bench-0" unstage_all {}',
    ]
    assert len(mutations) == 6


def test_rows_report_every_lane_per_route_and_overall() -> None:
    result = http_load.Result(
        samples=[
            http_load.Sample('GET /api/git', 200, 0.0, 10.0, {'lock': 0.0, 'app': 9.0, 'total': 9.5}),
            http_load.Sample('GET /api/git', 200, 4.0, 30.0, {'lock': 20.0, 'app': 9.0, 'total': 29.5}),
            http_load.Sample('GET /api/tasks', 503, 0.0, 1.0, {}),
        ],
        errors=Counter({'GET /api/tasks: ConnectionResetError': 2}),
    )
    metrics, outcomes = http_load.rows('polling', result)
    table = {(row['case'], row['metric'], row['stat']): row['value'] for row in metrics}
    assert table[('GET /api/git', 'client', 'max')] == 30.0
    assert table[('GET /api/git', 'server-lock', 'p99')] == 20.0
    assert table[('all', 'client', 'p50')] == 10.0
    # A response without Server-Timing contributes no server lanes rather than zeros.
    assert ('GET /api/tasks', 'server-total', 'p50') not in table
    assert {'phase': 'polling', 'case': 'GET /api/tasks', 'counts': {'503': 1}} in outcomes
    assert {'phase': 'polling', 'case': 'GET /api/tasks', 'counts': {'transport-error': 2}} in outcomes
