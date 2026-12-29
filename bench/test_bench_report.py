"""Check benchmark aggregation and build/measurement ordering."""

import io
import json
import subprocess
import sys
import tempfile
import unittest
from collections import OrderedDict
from pathlib import Path
from typing import Any
from unittest.mock import patch

from bench import report
from bench import results_data as data


def run(p50: float, p95: float) -> OrderedDict[str, report.Sample]:
    return OrderedDict(case=report.Sample(p50, p95))


class FakeProcess:
    """A finished benchmark process with canned output."""

    def __init__(self, output: str = '', status: int = 0) -> None:
        self.stdout = io.StringIO(output)
        self.status = status

    def wait(self) -> int:
        return self.status


class BenchReportTests(unittest.TestCase):
    def test_http_results_land_in_shared_csvs_and_missing_results_fail(self) -> None:
        for written in (False, True):
            with self.subTest(written=written), tempfile.TemporaryDirectory() as directory:
                raw = Path(directory) / 'raw'

                def execute(*_: Any, written: bool = written, raw: Path = raw, **__: Any) -> FakeProcess:
                    if written:
                        output = raw / 'repeat-1' / 'http'
                        output.mkdir(parents=True)
                        (output / 'metrics.json').write_text(
                            json.dumps(
                                {
                                    'metrics': [
                                        {
                                            'phase': 'polling',
                                            'case': 'GET /api/git',
                                            'metric': 'client',
                                            'stat': 'p99',
                                            'unit': 'ms',
                                            'value': 12.5,
                                        }
                                    ],
                                    'outcomes': [{'phase': 'polling', 'case': 'GET /api/git', 'counts': {'200': 9}}],
                                    'meta': {'pool': 6},
                                }
                            )
                        )
                    return FakeProcess()

                with patch.object(report, 'spawn', side_effect=execute):
                    if not written:
                        with self.assertRaisesRegex(RuntimeError, 'HTTP benchmark wrote no results'):
                            report.run_bench('release', 1, raw, 'http')
                        self.assertTrue((raw / 'repeat-1/tmp').exists())
                        continue
                    self.assertEqual(report.run_bench('release', 1, raw, 'http'), OrderedDict())
                rows = data.read(Path(directory) / 'metrics.csv')
                self.assertEqual(
                    [(r['suite'], r['phase'], r['case'], r['metric'], r['stat'], r['value']) for r in rows],
                    [('http', 'polling', 'GET /api/git', 'client', 'p99', '12.5')],
                )
                self.assertEqual(data.read(Path(directory) / 'outcomes.csv')[0]['count'], '9')
                self.assertIn('| http | pool | 6 |', data.render(Path(directory)))
                self.assertFalse((raw / 'repeat-1/tmp').exists())

    def test_daemon_suite_still_requires_measurements(self) -> None:
        with (
            tempfile.TemporaryDirectory() as directory,
            patch.object(report, 'spawn', return_value=FakeProcess('no samples here\n')),
            self.assertRaisesRegex(RuntimeError, 'no daemon measurements'),
        ):
            report.run_bench('release', 1, Path(directory) / 'raw', 'daemon')

    def test_saved_csv_report_and_relative_comparison(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            new, old = Path(directory) / 'new', Path(directory) / 'old'
            for target, values in ((old, (10, 12, 11)), (new, (8, 9, 10))):
                data.add_metadata(
                    target,
                    'all',
                    '',
                    {'build': 'release', 'system': 'Linux', 'machine': 'x86_64', 'cpu_count': 16, 'host': 'same-host'},
                )
                for index, value in enumerate(values, 1):
                    data.add_metric(target, 'daemon', '', 'render', 'duration', 'p50', 'us', index, value)
            absolute = data.render(new, old)
            relative = data.render(new, old, 'relative')
            self.assertIn('9.000 ± 1.000 us', absolute)
            self.assertIn('-18.18%', absolute)
            self.assertIn('-18.18%', relative)
            self.assertNotIn('±', relative.split('| daemon / render / duration', 1)[1])

    def test_latest_report_has_stable_name_and_no_capture_dates(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            run_dir = Path(directory) / 'full-20260924T230211Z'
            data.add_metadata(run_dir, 'all', '', {'started': '2026-09-24T23:02:11Z', 'build': 'release'})
            data.add_metric(run_dir, 'daemon', '', 'render', 'duration', 'p50', 'us', 1, 10)
            latest = data.render(run_dir, latest=True)
            self.assertIn('# Latest benchmark report', latest)
            self.assertIn('daemon / render / duration', latest)
            self.assertIn('| all | build | release |', latest)
            self.assertNotIn('2026', latest)
            self.assertNotIn('20260924', latest)
            self.assertNotIn('| started |', latest)

    def test_latest_can_fill_missing_phases_without_mixing_old_phase_rows(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            current = Path(directory) / 'daemon-current'
            fallback = Path(directory) / 'full-20260924T230211Z'
            for target, phase, value in ((fallback, 'render', 90), (fallback, 'storage', 40), (current, 'render', 50)):
                data.add_metric(target, 'daemon', phase, 'case', 'duration', 'p50', 'us', 1, value)
                data.add_metadata(
                    target, 'daemon', phase, {'started': '2026-09-24T23:02:11Z', 'runner_revision': 'abc'}
                )
            data.add_metric(fallback, 'http', 'idle', 'all', 'client', 'p50', 'ms', 1, 10)
            data.add_outcomes(fallback, 'daemon', 'render', '', 1, {'failed': 7})
            data.add_outcomes(current, 'daemon', 'render', '', 1, {'complete': 3000})
            combined = data.render(current, latest=True, fallback=fallback)
            self.assertIn('| daemon / render | current |', combined)
            self.assertIn('| daemon / storage | saved fallback |', combined)
            self.assertIn('http / idle / all / client', combined)
            self.assertIn('50.000 us', combined)
            self.assertNotIn('90.000 us', combined)
            self.assertIn('| daemon / render | 1 | complete | 3000 |', combined)
            self.assertNotIn('| daemon / render | 1 | failed | 7 |', combined)
            self.assertNotIn('2026', combined)

    def test_report_rounds_elapsed_metadata_but_keeps_csv_exact(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            run = Path(directory) / 'trial'
            data.add_metadata(
                run,
                'daemon',
                'render',
                {
                    'actual_seconds': '60.00008285899821',
                    'schedule_slip_seconds': '0.00006743499762',
                    'sent_events': '3000',
                    'runner_revision': '48b87622',
                },
            )
            shown = data.render(run, latest=True)
            self.assertIn('| daemon / render | actual_seconds | 60.000 |', shown)
            self.assertIn('| daemon / render | schedule_slip_seconds | 0.000 |', shown)
            self.assertIn('| daemon / render | sent_events | 3000 |', shown)
            self.assertIn('| daemon / render | runner_revision | 48b87622 |', shown)
            self.assertEqual(data.read(run / 'run.csv')[0]['value'], '60.00008285899821')

    def test_full_run_comparison_requires_matching_build_and_host(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            new, old = Path(directory) / 'new', Path(directory) / 'old'
            for target, build, host in ((old, 'debug', 'old-host'), (new, 'release', 'new-host')):
                data.add_metadata(
                    target,
                    'all',
                    '',
                    {'build': build, 'system': 'Linux', 'machine': 'x86_64', 'cpu_count': 16, 'host': host},
                )
                data.add_metric(target, 'daemon', '', 'render', 'duration', 'p50', 'us', 1, 10)
            self.assertIn('incompatible workload', data.render(new, old, 'relative'))
            data.add_metadata(new, 'all', '', {'build': 'debug'})
            self.assertIn('incompatible workload', data.render(new, old, 'relative'))
            data.add_metadata(new, 'all', '', {'host': 'old-host'})
            self.assertIn('+0.00%', data.render(new, old, 'relative'))

    def test_failed_benchmark_keeps_its_output_log(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            raw = Path(directory) / 'raw'
            failed = FakeProcess('benchmark failed after setup\n', status=7)
            with (
                patch.object(subprocess, 'Popen', return_value=failed),
                self.assertRaisesRegex(RuntimeError, 'exit status 7'),
            ):
                report.run_bench('release', 1, raw, 'daemon')
            self.assertEqual('benchmark failed after setup\n', (raw / 'repeat-1' / 'bench.log').read_text())

    def test_comparison_shows_baseline_only_metrics(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            new, old = Path(directory) / 'new', Path(directory) / 'old'
            data.add_metric(new, 'daemon', '', 'kept', 'duration', 'p50', 'us', 1, 10)
            data.add_metric(old, 'daemon', '', 'removed', 'duration', 'p50', 'us', 1, 20)
            text = data.render(new, old)
            self.assertIn('daemon / removed / duration | p50 | 20.000 us | — | — | 0 | missing', text)

    def test_outlier_changes_range_not_median(self) -> None:
        sample = report.summarize_runs([run(1, 4), run(100, 200), run(2, 3)])['case']
        self.assertEqual((2, 4), (sample.p50, sample.p95))
        self.assertEqual((1, 100), sample.p50_range)
        self.assertEqual((3, 200), sample.p95_range)

    def test_missing_benchmark_rejected(self) -> None:
        with self.assertRaisesRegex(RuntimeError, 'missing: case'):
            report.summarize_runs([run(1, 2), OrderedDict()])

    def test_build_once_before_three_runs(self) -> None:
        events: list[str | int] = []

        def bench(_build: str, number: int, _raw: Path, _suite: str) -> OrderedDict[str, report.Sample]:
            events.append(number)
            return run(number, number + 1)

        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / 'report.md'
            with (
                patch.object(data, 'ROOT', Path(directory) / 'results'),
                patch.object(sys, 'argv', ['bench.report', 'run', '--run', 'trial', '--output', str(output)]),
                patch.object(report, 'commit_hash', return_value='test'),
                patch.object(subprocess, 'run', side_effect=lambda *a, **k: events.append('build')) as build,
                patch.object(report, 'run_bench', side_effect=bench),
            ):
                self.assertEqual(0, report.main())
            self.assertEqual(['build', 1, 2, 3], events)
            self.assertEqual(['bench.runner', 'build', 'all'], build.call_args.args[0][-3:])
            self.assertEqual('release', build.call_args.kwargs['env']['BUILD'])
            self.assertIn('2.000 ± 1.000', output.read_text())
            self.assertTrue((Path(directory) / 'results' / 'trial' / 'metrics.csv').exists())

    def test_deviation_is_optional_and_counts_stay_integral(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory)
            data.add_metric(target, 'daemon', 'render', 'case', 'duration', 'p50', 'us', 1, 1)
            data.add_metric(target, 'daemon', 'render', 'case', 'duration', 'p50', 'us', 2, 3)
            data.add_metric(target, 'daemon', 'render', 'case', 'frames', 'total', 'count', 1, 7)
            shown = data.render(target)
            self.assertIn('2.000 ± 1.414 us', shown)
            self.assertIn('7 count', shown)
            self.assertNotIn('7 ±', shown)


if __name__ == '__main__':
    unittest.main()
