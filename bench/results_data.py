"""Shared, append-only benchmark CSVs and reports. Raw artifacts stay beside them."""

import csv
import datetime as dt
import re
from collections.abc import Iterable
from collections.abc import Mapping
from collections.abc import Sequence
from pathlib import Path
from statistics import median
from statistics import stdev
from typing import Any

ROOT = Path(__file__).resolve().parent / 'results'
METRIC_FIELDS = ('suite', 'phase', 'case', 'metric', 'stat', 'unit', 'repeat', 'value', 'status')
OUTCOME_FIELDS = ('suite', 'phase', 'case', 'outcome', 'repeat', 'count')
META_FIELDS = ('suite', 'phase', 'key', 'value')

type Row = dict[str, str]
# Suite, phase, case, metric, statistic and unit.
type Key = tuple[str, ...]
# Median, sample standard deviation when there are repeats, count and status.
type Aggregate = tuple[float, float | None, int, str]


def run_directory(name: str) -> Path:
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._-]*', name or ''):
        raise ValueError('Run name must contain only letters, digits, dots, underscores, and dashes')
    return ROOT / name


def default_run() -> str:
    return dt.datetime.now(dt.UTC).strftime('%Y%m%dT%H%M%SZ')


def append(path: Path, fields: Sequence[str], rows: Iterable[Mapping[str, Any]]) -> None:
    rows = list(rows)
    if not rows:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open('a', newline='', encoding='utf-8') as stream:
        writer = csv.DictWriter(stream, fieldnames=fields)
        if stream.tell() == 0:
            writer.writeheader()
        for row in rows:
            writer.writerow({field: row.get(field, '') for field in fields})


def read(path: Path) -> list[Row]:
    if not path.exists():
        return []
    with path.open(newline='', encoding='utf-8') as stream:
        return list(csv.DictReader(stream))


def add_metric(
    directory: Path,
    suite: str,
    phase: str,
    case: str,
    metric: str,
    stat: str,
    unit: str,
    repeat: int,
    value: float,
    status: str = 'complete',
) -> None:
    append(
        directory / 'metrics.csv',
        METRIC_FIELDS,
        [
            {
                'suite': suite,
                'phase': phase,
                'case': case,
                'metric': metric,
                'stat': stat,
                'unit': unit,
                'repeat': repeat,
                'value': value,
                'status': status,
            }
        ],
    )


def add_outcomes(directory: Path, suite: str, phase: str, case: str, repeat: int, counts: Mapping[str, int]) -> None:
    append(
        directory / 'outcomes.csv',
        OUTCOME_FIELDS,
        (
            {'suite': suite, 'phase': phase, 'case': case, 'outcome': key, 'repeat': repeat, 'count': value}
            for key, value in counts.items()
        ),
    )


def add_metadata(directory: Path, suite: str, phase: str, values: Mapping[str, Any]) -> None:
    append(
        directory / 'run.csv',
        META_FIELDS,
        (
            {'suite': suite, 'phase': phase, 'key': key, 'value': value}
            for key, value in values.items()
            if value is not None
        ),
    )


def aggregates_rows(rows: Iterable[Row]) -> dict[Key, Aggregate]:
    grouped: dict[Key, tuple[list[float], set[str]]] = {}
    for row in rows:
        key = tuple(row[field] for field in ('suite', 'phase', 'case', 'metric', 'stat', 'unit'))
        values, statuses = grouped.setdefault(key, ([], set()))
        values.append(float(row['value']))
        statuses.add(row['status'])
    return {
        key: (
            median(values),
            stdev(values) if len(values) > 1 else None,
            len(values),
            ', '.join(sorted(statuses)),
        )
        for key, (values, statuses) in grouped.items()
    }


def aggregates(directory: Path) -> dict[Key, Aggregate]:
    return aggregates_rows(read(directory / 'metrics.csv'))


def combined_run(directory: Path, fallback: Path) -> tuple[dict[str, list[Row]], dict[tuple[str, str], str]]:
    """Use each current suite/phase as a unit; fill only absent phases from fallback."""
    filenames = ('metrics.csv', 'outcomes.csv', 'run.csv')
    current = {name: read(directory / name) for name in filenames}
    prior = {name: read(fallback / name) for name in filenames}
    if not any(prior.values()):
        raise ValueError(f'no benchmark CSV data in fallback {fallback}')
    owned = {(row['suite'], row['phase']) for rows in current.values() for row in rows}
    records = {
        name: [row for row in prior[name] if (row['suite'], row['phase']) not in owned] + current[name]
        for name in filenames
    }
    sources = {(row['suite'], row['phase']): 'current' for rows in current.values() for row in rows}
    for rows in prior.values():
        for row in rows:
            sources.setdefault((row['suite'], row['phase']), 'saved fallback')
    return records, sources


def run_environment(directory: Path) -> dict[str, str]:
    return {
        row['key']: row['value'] for row in read(directory / 'run.csv') if row['suite'] == 'all' and row['phase'] == ''
    }


def metric_display(item: Aggregate, unit: str) -> str:
    value, deviation, _, _ = item
    precision = 0 if unit == 'count' else 3
    shown = f'{value:.{precision}f}'
    if deviation is not None:
        # Count deviations retain a decimal even when their median is integral.
        deviation_precision = max(1, precision)
        shown += f' ± {deviation:.{deviation_precision}f}'
    return f'{shown} {unit}'


def metadata_display(key: str, raw: str) -> str:
    # Keep exact CSV values for auditing; only the report rounds elapsed seconds.
    if key in ('actual_seconds', 'schedule_slip_seconds'):
        try:
            return f'{float(raw):.3f}'
        except ValueError:
            pass
    return raw.replace('|', '\\|').replace('\n', ' ')


def render(
    directory: Path,
    baseline: Path | None = None,
    mode: str = 'absolute',
    latest: bool = False,
    fallback: Path | None = None,
) -> str:
    if mode not in ('absolute', 'relative'):
        raise ValueError('report mode must be absolute or relative')
    if fallback and (not latest or baseline or mode != 'absolute'):
        raise ValueError('fallback requires a latest absolute report without a baseline')
    if fallback:
        records, sources = combined_run(directory, fallback)
        data = aggregates_rows(records['metrics.csv'])
        outcomes = records['outcomes.csv']
        metadata = records['run.csv']
    else:
        data = aggregates(directory)
        outcomes = read(directory / 'outcomes.csv')
        metadata = read(directory / 'run.csv')
    if not data and not outcomes and not metadata:
        raise ValueError(f'no benchmark CSV data in {directory}')
    old = aggregates(baseline) if baseline else {}
    if mode == 'relative' and not baseline:
        raise ValueError('relative report needs a baseline run')
    if baseline and not old:
        raise ValueError(f'no metrics.csv measurements in baseline {baseline}')
    current_environment = run_environment(directory)
    old_environment = run_environment(baseline) if baseline else {}
    lines = ['# Latest benchmark report' if latest else '# Benchmark report']
    if not latest:
        lines += ['', f'Run: `{directory.name}`.']
    if baseline and not latest:
        lines.append(
            f'Baseline: `{baseline.name}`. Change is (run / baseline − 1) × 100%; negative means a smaller value.'
        )
    elif baseline:
        lines.append('Change is (run / baseline − 1) × 100%; negative means a smaller value.')
    lines += [
        '',
        'Median is across repetitions of each reported statistic; ± is sample standard deviation when n > 1.',
        '',
    ]
    if any(key[0] == 'daemon' for key in data):
        lines.insert(
            -1, 'Daemon p50/p95 values describe warmed benchmark batches. They do not measure input-to-display latency.'
        )
    if any(key[0] == 'http' for key in data):
        lines.insert(
            -1,
            'HTTP values are per-request milliseconds against a throwaway daemon: client round trip, '
            "queueing for one of the pooled connections, and the daemon's Server-Timing phases.",
        )
    if fallback:
        lines += [
            'This snapshot combines separately captured phases. Each metric uses one source; current phases replace the same phases in the saved fallback run.',
            '',
            '| Suite / phase | Source |',
            '| --- | --- |',
        ]
        for suite, phase in sorted(sources):
            label = ' / '.join(part for part in (suite, phase) if part)
            lines.append(f'| {label} | {sources[(suite, phase)]} |')
        lines.append('')
    header = '| Suite / phase / case / metric | Statistic | Value ± SD | n | Status |'
    separator = '| --- | --- | ---: | ---: | --- |'
    if baseline and mode == 'absolute':
        header = '| Suite / phase / case / metric | Statistic | Baseline | Run | Change | n | Status |'
        separator = '| --- | --- | ---: | ---: | ---: | ---: | --- |'
    elif baseline:
        header = '| Suite / phase / case / metric | Statistic | Change | n | Status |'
        separator = '| --- | --- | ---: | ---: | --- |'
    lines += [header, separator]
    keys = set(data) | set(old)
    for key in sorted(keys):
        suite, phase, case, metric, stat, unit = key
        item = data.get(key)
        if item is None:
            label = ' / '.join(part for part in (suite, phase, case, metric) if part).replace('|', '\\|')
            removed = old[key]
            if mode == 'relative':
                lines.append(f'| {label} | {stat} | missing | 0 | missing |')
            else:
                lines.append(f'| {label} | {stat} | {metric_display(removed, unit)} | — | — | 0 | missing |')
            continue
        value, _, count, status = item
        label = ' / '.join(part for part in (suite, phase, case, metric) if part).replace('|', '\\|')
        shown = metric_display(item, unit)
        if baseline:
            compatible = all(
                current_environment.get(field) and current_environment[field] == old_environment.get(field)
                for field in ('build', 'system', 'machine', 'cpu_count', 'host')
            )
            prior = old.get(key) if compatible else None
            prior_shown = '—' if prior is None else metric_display(prior, unit)
            change = (
                'incompatible workload'
                if not compatible
                else (
                    '—'
                    if prior is None or prior[0] == 0 or prior[3] != 'complete' or status != 'complete'
                    else f'{(value / prior[0] - 1) * 100:+.2f}%'
                )
            )
            if mode == 'relative':
                lines.append(f'| {label} | {stat} | {change} | {count} | {status} |')
            else:
                lines.append(f'| {label} | {stat} | {prior_shown} | {shown} | {change} | {count} | {status} |')
        else:
            lines.append(f'| {label} | {stat} | {shown} | {count} | {status} |')
    if outcomes:
        lines += [
            '',
            '## Outcomes',
            '',
            '| Suite / phase / case | Repeat | Outcome | Count |',
            '| --- | ---: | --- | ---: |',
        ]
        for row in sorted(outcomes, key=lambda r: (r['suite'], r['phase'], r['case'], r['outcome'])):
            label = ' / '.join(part for part in (row['suite'], row['phase'], row['case']) if part)
            lines.append(f'| {label} | {row["repeat"]} | {row["outcome"]} | {row["count"]} |')
    if metadata:
        lines += ['', '## Run details', '', '| Suite / phase | Field | Value |', '| --- | --- | --- |']
        for row in metadata:
            if latest and row['key'] == 'started':
                continue
            label = ' / '.join(part for part in (row['suite'], row['phase']) if part)
            lines.append(f'| {label} | {row["key"]} | {metadata_display(row["key"], row["value"])} |')
    lines.append('')
    return '\n'.join(lines)


def write_report(
    directory: Path,
    output: Path,
    baseline: Path | None = None,
    mode: str = 'absolute',
    latest: bool = False,
    fallback: Path | None = None,
) -> Path:
    output.parent.mkdir(parents=True, exist_ok=True)
    temporary = output.with_name(output.name + '.tmp')
    temporary.write_text(render(directory, baseline, mode, latest, fallback), encoding='utf-8')
    temporary.replace(output)
    return output
