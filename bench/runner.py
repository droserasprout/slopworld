"""Build benchmark binaries once and run selected suites with just's tool settings."""

import argparse
import os
import shlex
from pathlib import Path

from tools import ROOT
from tools.utils import run
from tools.utils import run_main


def rust_binary(directory: Path, name: str) -> Path:
    target = os.environ.get('CARGO_TARGET_DIR')
    output = directory / target if target else ROOT / 'target'
    return output / os.environ['BUILD'] / name


def build_ipc() -> None:
    run(
        ['cargo', 'build', '--quiet', *shlex.split(os.environ.get('CARGOFLAGS', ''))],
        cwd=ROOT / 'bench/ipc/rust',
    )


def run_ipc() -> None:
    output = (ROOT / os.environ.get('BENCH_IPC_OUTPUT', 'bench/results/adhoc-ipc/raw/ipc')).resolve()
    output.mkdir(parents=True, exist_ok=True)
    # Rust writes round-trip files beside fixtures. Keep them in the run scratch
    # directory; the reporting driver removes scratch only after successful runs.
    fixtures = (Path(os.environ.get('TMPDIR', str(output / 'tmp'))) / 'ipc-fixtures').resolve()
    fixtures.mkdir(parents=True, exist_ok=True)
    for name in ('plain', 'ansi', 'unicode', 'large'):
        with (
            (ROOT / f'bench/ipc/fixtures/{name}.textproto').open('rb') as source,
            (fixtures / f'{name}.pb').open('wb') as destination,
        ):
            run(
                ['protoc', '-I', 'shared', '--encode=slopworld.Event', 'shared/slopworld.proto'],
                cwd=ROOT,
                stdin=source,
                stdout=destination,
            )
    with (output / 'rust.csv').open('w') as stream:
        run(
            [str(rust_binary(ROOT / 'bench/ipc/rust', 'slopworld-ipc-bench')), str(fixtures)],
            cwd=ROOT / 'bench/ipc/rust',
            stdout=stream,
        )


def build(suite: str = 'gamefree') -> None:
    if suite in ('gamefree', 'daemon'):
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
    if suite in ('gamefree', 'ipc'):
        build_ipc()


def run_suite(suite: str) -> None:
    if suite in ('gamefree', 'daemon'):
        run([str(rust_binary(ROOT / 'slopd', 'slopd')), '--perf-bench'], cwd=ROOT / 'slopd')
    if suite in ('gamefree', 'ipc'):
        run_ipc()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('build', 'run'))
    parser.add_argument('suite', choices=('gamefree', 'daemon', 'ipc'), nargs='?', default='gamefree')
    args = parser.parse_args()
    if args.action == 'build':
        build(args.suite)
    else:
        run_suite(args.suite)


if __name__ == '__main__':
    run_main(main)
