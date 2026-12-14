"""HTTP request latency under the web client's polling pattern, against a throwaway daemon.

The daemon runs with a private data root, configuration and tmux server, and serves fixture
Git checkouts registered as projects. Requests go through a fixed pool of keep-alive
connections, like a browser's six per origin over HTTP/1.1. Requests are scheduled open-loop:
`queue` is the time a scheduled request waited for a free connection, `client` the time from
sending it to the last body byte. The daemon's `Server-Timing` header splits its side into
`lock` (session boundary wait), `reload`, `body` and `app`.

Scenarios:
- `idle`: one request at a time over the read routes; a per-route floor.
- `polling`: the client's periodic reads for several checkouts, sped up.
- `polling-writes`: the same, plus Git stage/unstage and preference saves, which take the
  exclusive session boundary.
- `busy-output`: polling while host shells started through the daemon print output
  continuously, so the daemon parses it on the threads that also serve requests. No client
  watches them, so they render at the slow unwatched rate.
- `busy-cpu`: polling while one busy-loop process per CPU competes for the host, standing in
  for agent builds. The bench's processes share one cgroup with the daemon, so this measures
  plain CPU contention, not systemd weights.
"""

from __future__ import annotations

import http.client
import json
import os
import queue
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
from collections import Counter
from collections import defaultdict
from dataclasses import dataclass
from dataclasses import field
from pathlib import Path

from tools import ROOT

TOKEN_HEADER = 'x-slop-token'
SESSION_HEADER = 'x-slop-session'
CHECKOUTS = 4
TRACKED = 1_000
EDITS = 20
UNTRACKED = 40
POOL = 6
SECONDS = float(os.environ.get('BENCH_HTTP_SECONDS', '15'))
# The client polls Git every 5 s and tasks every 10 s; compress that so short runs fill up.
SPEED = float(os.environ.get('BENCH_HTTP_SPEED', '5'))
PHASES = ('lock', 'reload', 'body', 'app', 'total')
STATS = (('p50', 50), ('p95', 95), ('p99', 99), ('max', 100))
NOISY_SHELLS = int(os.environ.get('BENCH_HTTP_NOISY_SHELLS', '4'))
# About a megabyte per second per shell: a build or test log scrolling past.
NOISY_COMMAND = "/bin/sh -c 'while :; do seq 1 5000; sleep 0.02; done'"


@dataclass(frozen=True)
class Request:
    case: str
    method: str
    path: str
    body: bytes = b''
    caller: str = ''


@dataclass
class Sample:
    case: str
    status: int
    queue_ms: float
    client_ms: float
    server: dict[str, float]


@dataclass
class Result:
    samples: list[Sample] = field(default_factory=list)
    errors: Counter[str] = field(default_factory=Counter)


@dataclass
class Daemon:
    url: str
    token: str
    root: Path
    checkouts: list[Path]
    process: subprocess.Popen[bytes]
    env: dict[str, str]


def server_timing(header: str | None) -> dict[str, float]:
    """Parse `name;dur=ms` metrics; unknown parameters are ignored."""
    metrics: dict[str, float] = {}
    for metric in (header or '').split(','):
        name, _, params = metric.strip().partition(';')
        for param in params.split(';'):
            key, _, value = param.strip().partition('=')
            if key == 'dur' and name:
                try:
                    metrics[name] = float(value)
                except ValueError:
                    pass
    return metrics


def percentile(values: list[float], rank: int) -> float:
    ordered = sorted(values)
    if not ordered:
        return 0.0
    index = min(len(ordered) - 1, max(0, round((len(ordered) - 1) * rank / 100)))
    return ordered[index]


def encode(message: str, text: str) -> bytes:
    """Encode a text-format Protobuf message with protoc, as the fixtures need few bodies."""
    return subprocess.run(
        ['protoc', '-I', 'shared', f'--encode=slopworld.{message}', 'shared/slopworld.proto'],
        cwd=ROOT,
        input=text.encode(),
        stdout=subprocess.PIPE,
        check=True,
    ).stdout


def quoted(value: str) -> str:
    return json.dumps(value)


def free_port() -> int:
    with socket.socket() as probe:
        probe.bind(('127.0.0.1', 0))
        return int(probe.getsockname()[1])


def git(root: Path, *args: str, env: dict[str, str]) -> None:
    subprocess.run(['git', '-C', str(root), *args], env=env, check=True, stdout=subprocess.DEVNULL)


def write_checkout(root: Path, env: dict[str, str]) -> None:
    root.mkdir(parents=True)
    git(root, 'init', '--quiet', '--initial-branch=main', env=env)
    for index in range(TRACKED):
        path = root / f'src/{index % 20}/file-{index}.txt'
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f'line {index}\nsecond line\n')
    git(root, 'add', '--all', env=env)
    git(root, 'commit', '--quiet', '--message', 'fixture', env=env)
    for index in range(EDITS):
        (root / f'src/{index % 20}/file-{index}.txt').write_text(f'edited {index}\n')
    for index in range(UNTRACKED):
        path = root / f'new/{index % 4}/{index}.txt'
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('untracked\n')


def call(daemon: Daemon, request: Request, connection: http.client.HTTPConnection | None = None) -> tuple[int, bytes]:
    own = connection is None
    connection = connection or http.client.HTTPConnection(urllib.parse.urlsplit(daemon.url).netloc, timeout=30)
    try:
        headers = {TOKEN_HEADER: daemon.token, 'content-type': 'application/x-protobuf'}
        if request.caller:
            headers[SESSION_HEADER] = request.caller
        connection.request(request.method, request.path, body=request.body or None, headers=headers)
        response = connection.getresponse()
        return response.status, response.read()
    finally:
        if own:
            connection.close()


def start(binary: Path) -> Daemon:
    # tmux's socket lives under the root; a report run's deep TMPDIR would pass the
    # Unix socket path limit, so the root stays directly in /tmp like the e2e fixture's.
    root = Path(tempfile.mkdtemp(prefix='slopworld-http-bench-', dir='/tmp'))
    token = os.urandom(16).hex()
    port = free_port()
    env = {
        'PATH': os.environ.get('PATH', '/usr/bin:/bin'),
        'LANG': 'C.UTF-8',
        'HOME': str(root),
        'XDG_CONFIG_HOME': str(root / 'xdg-config'),
        'XDG_DATA_HOME': str(root / 'xdg-data'),
        'XDG_CACHE_HOME': str(root / 'xdg-cache'),
        'XDG_STATE_HOME': str(root / 'xdg-state'),
        'SHELL': '/bin/sh',
        'SLOPD_CONFIG_ROOT': str(root / 'config'),
        'SLOPD_DATA': str(root / 'data'),
        'SLOPD_CACHE': str(root / 'cache'),
        'SLOPD_ENDPOINT': str(root / 'endpoint.toml'),
        'SLOPD_TMUX_SOCKET': 'bench',
        'TMUX_TMPDIR': str(root),
        'SLOPD_LOG': 'slopd=warn,slopd::requests=info',
    }
    (root / 'config').mkdir()
    config = root / 'config/config.toml'
    config.write_text(f'[daemon]\nbind = "127.0.0.1:{port}"\ntoken = "{token}"\n')
    config.chmod(0o600)
    (root / '.gitconfig').write_text('[user]\n\tname = Bench\n\temail = bench@example.invalid\n')
    checkouts = [root / f'checkout-{index}' for index in range(CHECKOUTS)]
    try:
        subprocess.run(
            ['tmux', '-L', 'bench', '-f', '/dev/null', 'start-server', ';', 'set-option', '-s', 'exit-empty', 'off'],
            env=env,
            check=True,
        )
        for checkout in checkouts:
            write_checkout(checkout, env)
        with (root / 'slopd.log').open('wb') as log:
            process = subprocess.Popen([str(binary.resolve())], cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT)
    except BaseException:
        subprocess.run(['tmux', '-L', 'bench', 'kill-server'], env=env, check=False, capture_output=True)
        shutil.rmtree(root, ignore_errors=True)
        raise
    daemon = Daemon(f'http://127.0.0.1:{port}', token, root, checkouts, process, env)
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        if process.poll() is not None:
            break
        try:
            if call(daemon, Request('health', 'GET', '/api/health'))[0] == 200:
                break
        except OSError:
            pass
        time.sleep(0.05)
    else:
        stop(daemon)
        raise RuntimeError('benchmark daemon never became ready')
    if process.poll() is not None:
        detail = (root / 'slopd.log').read_text(errors='replace')[-4000:]
        stop(daemon)
        raise RuntimeError(f'benchmark daemon exited early:\n{detail}')
    for index, checkout in enumerate(checkouts):
        body = encode('Project', f'name: {quoted(f"bench-{index}")} dir: {quoted(str(checkout))}')
        status, reply = call(daemon, Request('project', 'POST', '/api/projects', body))
        if status != 200:
            stop(daemon)
            raise RuntimeError(f'registering bench-{index} failed: HTTP {status} {reply[:200]!r}')
    return daemon


def stop(daemon: Daemon) -> None:
    try:
        if daemon.process.poll() is None:
            daemon.process.terminate()
            try:
                daemon.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                daemon.process.kill()
                daemon.process.wait()
    finally:
        subprocess.run(['tmux', '-L', 'bench', 'kill-server'], env=daemon.env, check=False, capture_output=True)
        shutil.rmtree(daemon.root, ignore_errors=True)


def decode(message: str, payload: bytes) -> str:
    return subprocess.run(
        ['protoc', '-I', 'shared', f'--decode=slopworld.{message}', 'shared/slopworld.proto'],
        cwd=ROOT,
        input=payload,
        stdout=subprocess.PIPE,
        check=True,
    ).stdout.decode()


def start_noisy_shells(daemon: Daemon, count: int) -> list[str]:
    """Launch host shells that print continuously; return their session names."""
    names = []
    for index in range(count):
        body = encode('RunReq', f'host: true label: {quoted(f"noisy-{index}")} command: {quoted(NOISY_COMMAND)}')
        status, reply = call(daemon, Request('run', 'POST', '/api/run', body))
        if status != 200:
            raise RuntimeError(f'starting noisy shell {index} failed: HTTP {status} {reply[:200]!r}')
        for line in decode('SessionResult', reply).splitlines():
            key, _, value = line.partition(':')
            if key.strip() == 'session':
                names.append(json.loads(value.strip()))
    if len(names) != count:
        raise RuntimeError(f'started {len(names)} of {count} noisy shells')
    return names


def stop_noisy_shells(daemon: Daemon, names: list[str]) -> None:
    for name in names:
        path = '/api/sessions/' + urllib.parse.quote(name, safe='')
        call(daemon, Request('destroy', 'DELETE', path))


def start_cpu_hogs(count: int) -> list[subprocess.Popen[bytes]]:
    return [subprocess.Popen([sys.executable, '-c', 'while True: pass']) for _ in range(count)]


def stop_processes(processes: list[subprocess.Popen[bytes]]) -> None:
    for process in processes:
        process.kill()
    for process in processes:
        process.wait()


def git_status(checkout: Path, counts: bool = True) -> Request:
    query = urllib.parse.urlencode({'path': str(checkout), **({} if counts else {'counts': '0'})})
    return Request('GET /api/git', 'GET', f'/api/git?{query}')


def reads(daemon: Daemon) -> list[Request]:
    return [
        Request('GET /api/health', 'GET', '/api/health'),
        Request('GET /api/sessions', 'GET', '/api/sessions'),
        Request('GET /api/projects', 'GET', '/api/projects'),
        Request('GET /api/worktrees', 'GET', '/api/worktrees'),
        Request('GET /api/tasks', 'GET', '/api/tasks?all=1', caller='host'),
        Request('GET /api/boards', 'GET', '/api/boards?summary=true'),
        Request('GET /api/client/preferences', 'GET', '/api/client/preferences/bench'),
        Request('GET /api/browse', 'GET', '/api/browse?' + urllib.parse.urlencode({'path': str(daemon.checkouts[0])})),
        git_status(daemon.checkouts[0], counts=False),
        git_status(daemon.checkouts[0]),
    ]


def writes(daemon: Daemon) -> list[Request]:
    stage = encode('GitMutationReq', 'project: "bench-0" stage_all {}')
    unstage = encode('GitMutationReq', 'project: "bench-0" unstage_all {}')
    preferences = encode('ClientPreferencesUpdate', 'device_json: "{\\"bench\\": true}"')
    return [
        Request('POST /api/git', 'POST', '/api/git', stage),
        Request('PUT /api/client/preferences', 'PUT', '/api/client/preferences/bench', preferences),
        Request('POST /api/git', 'POST', '/api/git', unstage),
    ]


def polling_schedule(daemon: Daemon, seconds: float, with_writes: bool) -> list[tuple[float | None, Request]]:
    """Open-loop request times. Intervals are the client's, divided by SPEED."""
    # (interval, requests, rotate): a polling lane sends all its requests each period; a
    # rotating lane sends the next one, so stage and unstage alternate.
    lanes: list[tuple[float, list[Request], bool]] = [
        (5.0, [git_status(checkout) for checkout in daemon.checkouts], False),
        (10.0, [Request('GET /api/tasks', 'GET', '/api/tasks?all=1', caller='host')], False),
        (5.0, [Request('GET /api/boards', 'GET', '/api/boards?summary=true')], False),
        (10.0, [Request('GET /api/worktrees', 'GET', '/api/worktrees')], False),
    ]
    if with_writes:
        mutations = writes(daemon)
        lanes.append((5.0 / len(mutations), mutations, True))
    schedule: list[tuple[float | None, Request]] = []
    for offset, (interval, requests, rotate) in enumerate(lanes):
        period = interval / SPEED
        at = offset * period / len(lanes)
        turn = 0
        while at < seconds:
            if rotate:
                schedule.append((at, requests[turn % len(requests)]))
                turn += 1
            else:
                schedule.extend((at, request) for request in requests)
            at += period
    return sorted(schedule, key=lambda item: item[0] or 0.0)


def drive(daemon: Daemon, schedule: list[tuple[float | None, Request]], pool: int) -> Result:
    """Send scheduled requests through `pool` keep-alive connections. A `None` time is
    closed-loop: the request is sent when a connection frees up and records no queueing."""
    pending: queue.Queue[tuple[float | None, Request] | None] = queue.Queue()
    result = Result()
    lock = threading.Lock()
    origin = time.monotonic()

    def worker() -> None:
        host = urllib.parse.urlsplit(daemon.url).netloc
        connection = http.client.HTTPConnection(host, timeout=60)
        try:
            while (item := pending.get()) is not None:
                due, request = item
                sent = time.monotonic()
                try:
                    headers = {TOKEN_HEADER: daemon.token, 'content-type': 'application/x-protobuf'}
                    if request.caller:
                        headers[SESSION_HEADER] = request.caller
                    connection.request(request.method, request.path, body=request.body or None, headers=headers)
                    response = connection.getresponse()
                    response.read()
                    done = time.monotonic()
                    sample = Sample(
                        request.case,
                        response.status,
                        0.0 if due is None else max(0.0, (sent - origin - due) * 1000),
                        (done - sent) * 1000,
                        server_timing(response.getheader('server-timing')),
                    )
                    with lock:
                        result.samples.append(sample)
                except (OSError, http.client.HTTPException) as error:
                    connection.close()
                    connection = http.client.HTTPConnection(host, timeout=60)
                    with lock:
                        result.errors[f'{request.case}: {type(error).__name__}'] += 1
        finally:
            connection.close()

    workers = [threading.Thread(target=worker, daemon=True) for _ in range(pool)]
    for thread in workers:
        thread.start()
    for due, request in schedule:
        delay = 0.0 if due is None else origin + due - time.monotonic()
        if delay > 0:
            time.sleep(delay)
        pending.put((due, request))
    for _ in workers:
        pending.put(None)
    for thread in workers:
        thread.join()
    return result


def idle_schedule(daemon: Daemon, rounds: int) -> list[tuple[float | None, Request]]:
    return [(None, request) for _ in range(rounds) for request in reads(daemon)]


def rows(scenario: str, result: Result) -> tuple[list[dict[str, object]], list[dict[str, object]]]:
    """Metric and outcome rows for results_data, grouped by route case."""
    by_case: dict[str, list[Sample]] = defaultdict(list)
    for sample in result.samples:
        by_case[sample.case].append(sample)
        by_case['all'].append(sample)
    metrics: list[dict[str, object]] = []
    outcomes: list[dict[str, object]] = []
    for case, samples in sorted(by_case.items()):
        lanes = {'client': [s.client_ms for s in samples], 'queue': [s.queue_ms for s in samples]}
        for phase in PHASES:
            values = [s.server[phase] for s in samples if phase in s.server]
            if values:
                lanes[f'server-{phase}'] = values
        for metric, values in lanes.items():
            for stat, rank in STATS:
                metrics.append(
                    {
                        'phase': scenario,
                        'case': case,
                        'metric': metric,
                        'stat': stat,
                        'unit': 'ms',
                        'value': round(percentile(values, rank), 3),
                    }
                )
        statuses = Counter(str(s.status) for s in samples)
        outcomes.append({'phase': scenario, 'case': case, 'counts': dict(statuses)})
    for error, count in sorted(result.errors.items()):
        outcomes.append({'phase': scenario, 'case': error.split(':', 1)[0], 'counts': {'transport-error': count}})
    return metrics, outcomes


def run(binary: Path, output: Path, pool: int = POOL, seconds: float = SECONDS) -> None:
    """Run every scenario and write `metrics.json` under `output`."""
    output.mkdir(parents=True, exist_ok=True)
    daemon = start(binary)
    try:
        # Warm Git caches and connections; the first status of each checkout is a cold scan.
        drive(daemon, [(None, git_status(checkout)) for checkout in daemon.checkouts], pool)
        scenarios = {
            'idle': drive(daemon, idle_schedule(daemon, 20), 1),
            'polling': drive(daemon, polling_schedule(daemon, seconds, with_writes=False), pool),
            'polling-writes': drive(daemon, polling_schedule(daemon, seconds, with_writes=True), pool),
        }
        shells = start_noisy_shells(daemon, NOISY_SHELLS)
        try:
            time.sleep(1)
            scenarios['busy-output'] = drive(daemon, polling_schedule(daemon, seconds, with_writes=False), pool)
        finally:
            stop_noisy_shells(daemon, shells)
        hogs = start_cpu_hogs(os.cpu_count() or 1)
        try:
            time.sleep(1)
            scenarios['busy-cpu'] = drive(daemon, polling_schedule(daemon, seconds, with_writes=False), pool)
        finally:
            stop_processes(hogs)
        all_metrics: list[dict[str, object]] = []
        all_outcomes: list[dict[str, object]] = []
        for scenario, result in scenarios.items():
            metrics, outcomes = rows(scenario, result)
            all_metrics += metrics
            all_outcomes += outcomes
            print(summary(scenario, metrics), flush=True)
        slow = [
            line
            for line in (daemon.root / 'slopd.log').read_text(errors='replace').splitlines()
            if 'slow request' in line
        ]
        (output / 'metrics.json').write_text(
            json.dumps(
                {
                    'metrics': all_metrics,
                    'outcomes': all_outcomes,
                    'meta': {
                        'pool': pool,
                        'seconds': seconds,
                        'speed': SPEED,
                        'checkouts': CHECKOUTS,
                        'noisy_shells': NOISY_SHELLS,
                        'cpu_hogs': os.cpu_count(),
                        'tracked': TRACKED,
                        'edits': EDITS,
                        'untracked': UNTRACKED,
                        'slow_requests': len(slow),
                    },
                },
                indent=1,
            )
        )
        (output / 'slow-requests.log').write_text('\n'.join(slow) + ('\n' if slow else ''))
    finally:
        stop(daemon)


def summary(scenario: str, metrics: list[dict[str, object]]) -> str:
    lines = [f'http {scenario}:']
    table: dict[str, dict[str, object]] = defaultdict(dict)
    for row in metrics:
        if row['stat'] in ('p50', 'p99'):
            table[str(row['case'])][f'{row["metric"]} {row["stat"]}'] = row['value']
    for case, values in sorted(table.items()):
        shown = '  '.join(
            f'{key}={values[key]}'
            for key in ('client p50', 'client p99', 'queue p99', 'server-lock p99', 'server-app p99')
            if key in values
        )
        lines.append(f'  {case:<36} {shown}')
    return '\n'.join(lines)
