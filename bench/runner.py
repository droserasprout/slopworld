"""Build benchmark binaries once and run selected suites with just's tool settings."""

import argparse
import os
import shlex
from pathlib import Path

from bench import http_load
from tools import ROOT
from tools.utils import run
from tools.utils import run_main


def rust_binary(directory: Path, name: str) -> Path:
    target = os.environ.get('CARGO_TARGET_DIR')
    output = directory / target if target else ROOT / 'target'
    return output / os.environ['BUILD'] / name


def run_http() -> None:
    output = Path(os.environ.get('BENCH_HTTP_OUTPUT', str(ROOT / 'bench/results/adhoc-http/raw/http'))).resolve()
    http_load.run(rust_binary(ROOT / 'slopd', 'slopd'), output)


def build(suite: str = 'all') -> None:
    # The HTTP suite drives the same daemon binary.
    if suite in ('all', 'daemon', 'http'):
        run(
            [
                'cargo',
                'build',
                '--quiet',
                '--bin',
                'slopd',
                *shlex.split(os.environ.get('CARGOFLAGS', '')),
            ],
            cwd=ROOT / 'slopd',
        )


def run_suite(suite: str) -> None:
    if suite in ('all', 'daemon'):
        run([str(rust_binary(ROOT / 'slopd', 'slopd')), '--perf-bench'], cwd=ROOT / 'slopd')
    if suite in ('all', 'http'):
        run_http()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('build', 'run'))
    parser.add_argument('suite', choices=('all', 'daemon', 'http'), nargs='?', default='all')
    args = parser.parse_args()
    if args.action == 'build':
        build(args.suite)
    else:
        run_suite(args.suite)


if __name__ == '__main__':
    run_main(main)
