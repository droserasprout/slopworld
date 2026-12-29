"""Collect benchmarks in shared CSVs or render a saved run."""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import platform
import re
import shutil
import subprocess
import sys
from collections import OrderedDict
from dataclasses import dataclass
from pathlib import Path
from statistics import median

from bench import results_data as data
from tools import ROOT
from tools.utils import run
from tools.utils import spawn

RUNS = 3

DAEMON_LINE = re.compile(
    r'^(?P<name>.+?)\s+p50=(?P<p50>[0-9]+(?:\.[0-9]+)?)\s+'
    r'p95=(?P<p95>[0-9]+(?:\.[0-9]+)?)\s*$'
)


@dataclass
class Sample:
    p50: float
    p95: float
    p50_range: tuple[float, float] | None = None
    p95_range: tuple[float, float] | None = None


def parse_samples(output: str) -> OrderedDict[str, Sample]:
    samples: OrderedDict[str, Sample] = OrderedDict()
    for line in output.splitlines():
        match = DAEMON_LINE.fullmatch(line)
        if match is None:
            continue
        values = match.groupdict()
        samples[values['name'].strip()] = Sample(
            p50=float(values['p50']),
            p95=float(values['p95']),
        )
    return samples


def run_bench(build: str, run_number: int, raw_path: Path, suite: str = 'all') -> OrderedDict[str, Sample]:
    command = [sys.executable, '-m', 'bench.runner', 'run', suite]
    print(f'\n=== performance run {run_number}: {" ".join(command)} ===', flush=True)
    repeat_path = raw_path / f'repeat-{run_number}'
    temporary = repeat_path / 'tmp'
    temporary.mkdir(parents=True, exist_ok=True)
    # The Rust storage probes use std::env::temp_dir(). Keep their scratch
    # files inside this run, and retain them only if a benchmark fails.
    output: list[str] = []
    log_path = repeat_path / 'bench.log'
    with log_path.open('x', encoding='utf-8') as log:
        process = spawn(
            command,
            cwd=ROOT,
            env={
                **os.environ,
                'BUILD': build,
                'BENCH_HTTP_OUTPUT': str(repeat_path / 'http'),
                'TMPDIR': str(temporary),
            },
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            bufsize=1,
        )
        assert process.stdout is not None
        for line in process.stdout:
            print(line, end='', flush=True)
            log.write(line)
            log.flush()
            output.append(line)
        result = process.wait()
    if result != 0:
        raise RuntimeError(f'benchmark run {run_number} failed with exit status {result}; see {log_path}')

    samples = parse_samples(''.join(output))
    if not samples and suite != 'http':
        raise RuntimeError(f'benchmark run {run_number} produced no daemon measurements')
    if suite in ('all', 'http'):
        collect_http(repeat_path / 'http' / 'metrics.json', raw_path.parent, run_number)
    shutil.rmtree(temporary)
    return samples


def collect_http(path: Path, directory: Path, run_number: int) -> None:
    """Copy the HTTP suite's per-request statistics into the run's shared CSVs."""
    if not path.exists():
        raise RuntimeError(f'HTTP benchmark wrote no results: {path}')
    result = json.loads(path.read_text(encoding='utf-8'))
    if not result['metrics']:
        raise RuntimeError(f'HTTP benchmark produced no measurements: {path}')
    for row in result['metrics']:
        data.add_metric(
            directory,
            'http',
            row['phase'],
            row['case'],
            row['metric'],
            row['stat'],
            row['unit'],
            run_number,
            row['value'],
        )
    for row in result['outcomes']:
        data.add_outcomes(directory, 'http', row['phase'], row['case'], run_number, row['counts'])
    if run_number == 1:
        data.add_metadata(directory, 'http', '', result['meta'])


def summarize_runs(runs: list[OrderedDict[str, Sample]]) -> OrderedDict[str, Sample]:
    expected = list(runs[0])
    expected_set = set(expected)
    for index, samples in enumerate(runs[1:], start=2):
        if set(samples) != expected_set:
            missing = sorted(expected_set - set(samples))
            extra = sorted(set(samples) - expected_set)
            details = []
            if missing:
                details.append(f'missing: {", ".join(missing)}')
            if extra:
                details.append(f'unexpected: {", ".join(extra)}')
            raise RuntimeError(f'benchmark run {index} did not match run 1 ({"; ".join(details)})')

    summarized: OrderedDict[str, Sample] = OrderedDict()
    for name in expected:
        measurements = [samples[name] for samples in runs]
        summarized[name] = Sample(
            p50=median(item.p50 for item in measurements),
            p50_range=(min(item.p50 for item in measurements), max(item.p50 for item in measurements)),
            p95=median(item.p95 for item in measurements),
            p95_range=(min(item.p95 for item in measurements), max(item.p95 for item in measurements)),
        )
    return summarized


def commit_hash() -> str:
    return subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('run', 'report'))
    parser.add_argument('--suite', choices=('all', 'daemon', 'http'), default='all')
    parser.add_argument('--run', help='directory name under bench/results (default: UTC timestamp for run)')
    parser.add_argument('--baseline', help='run name for a comparison report')
    parser.add_argument('--mode', choices=('absolute', 'relative'), default='absolute')
    parser.add_argument(
        '--latest', action='store_true', help='write a stable, dateless report at bench/latest-report.md'
    )
    parser.add_argument('--fallback-run', help='for --latest, fill absent suite/phase data from a saved run')
    parser.add_argument('--repeats', type=int)
    parser.add_argument(
        '--build',
        choices=('debug', 'release'),
        default='release',
        help='benchmark build configuration (default: release)',
    )
    parser.add_argument(
        '--output',
        type=Path,
        help='Markdown path (default: bench/results/<run>/report.md)',
    )
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    try:
        run_name = args.run or (data.default_run() if args.action == 'run' else None)
        if not run_name:
            raise ValueError('--run is required for reports')
        if args.latest and (args.action != 'report' or args.output or args.baseline or args.mode != 'absolute'):
            raise ValueError('--latest requires a plain report action without output, baseline, or relative mode')
        if args.fallback_run and not args.latest:
            raise ValueError('--fallback-run requires --latest')
        directory = data.run_directory(run_name)
        if args.action == 'run':
            if (directory / 'raw' / 'repeat-1').exists() or data.read(directory / 'metrics.csv'):
                raise ValueError(f'run already has measurements: {directory}')
            repeats = args.repeats or (RUNS if args.suite == 'all' else 1)
            if repeats < 1:
                raise ValueError('repeats must be positive')
            build_env = {**os.environ, 'BUILD': args.build}
            if os.environ.get('BUILD') != args.build:
                build_env['CARGOFLAGS'] = '--release' if args.build == 'release' else ''
            run([sys.executable, '-m', 'bench.runner', 'build', args.suite], cwd=ROOT, env=build_env, check=True)
            directory.mkdir(parents=True, exist_ok=True)
            data.add_metadata(
                directory,
                'all',
                '',
                {
                    'revision': commit_hash(),
                    'build': args.build,
                    'started': dt.datetime.now(dt.UTC).isoformat(),
                    'suite': args.suite,
                    'repeats': repeats,
                    'system': platform.system(),
                    'machine': platform.machine(),
                    'host': platform.node(),
                    'cpu_count': os.cpu_count(),
                },
            )
            runs = [run_bench(args.build, number, directory / 'raw', args.suite) for number in range(1, repeats + 1)]
            if repeats > 1:
                summarize_runs(runs)
            for number, samples in enumerate(runs, start=1):
                for name, sample in samples.items():
                    for stat, value in (('p50', sample.p50), ('p95', sample.p95)):
                        data.add_metric(directory, 'daemon', '', name, 'duration', stat, 'us', number, value)
            print(f'Results: {directory}')
        baseline = data.run_directory(args.baseline) if args.baseline else None
        output_path = ROOT / 'bench/latest-report.md' if args.latest else args.output or directory / 'report.md'
        fallback = data.run_directory(args.fallback_run) if args.fallback_run else None
        data.write_report(directory, output_path, baseline, args.mode, latest=args.latest, fallback=fallback)
    except (OSError, RuntimeError, ValueError, subprocess.CalledProcessError) as error:
        print(f'bench-report: {error}', file=sys.stderr)
        return 1

    try:
        display_path = output_path.relative_to(ROOT)
    except ValueError:
        display_path = output_path
    print(f'\nWrote benchmark report: {display_path}', flush=True)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
