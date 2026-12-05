#!/usr/bin/env python3
"""Check benchmark aggregation and build/measurement ordering."""
import io
import sys
import tempfile
import unittest
from collections import OrderedDict
from pathlib import Path
from unittest.mock import patch

from bench import report


def run(p50, p95, allocated=10, wire=100):
    return OrderedDict(case=report.Sample(p50, p95, allocated, wire))


class BenchReportTests(unittest.TestCase):
    def test_ipc_collects_rust_lanes_and_rejects_incomplete_results(self):
        for incomplete in (False, True):
            with self.subTest(incomplete=incomplete), tempfile.TemporaryDirectory() as directory:
                raw = Path(directory)

                def execute(*args, **kwargs):
                    output = raw / "repeat-1" / "ipc"
                    output.mkdir()
                    rows = [
                        f"{fixture},{lane},100,1,2\n"
                        for fixture in ("plain", "ansi", "unicode", "large")
                        for lane in ("protobuf-encode", "protobuf-decode")
                    ]
                    if incomplete:
                        rows.pop()
                    (output / "rust.csv").write_text(
                        "fixture,lane,wire_bytes,p50_us,p95_us\n" + "".join(rows)
                    )

                    class Process:
                        stdout = io.StringIO("")

                        def wait(self):
                            return 0

                    return Process()

                with patch.object(report, "spawn", side_effect=execute):
                    if incomplete:
                        with self.assertRaisesRegex(RuntimeError, "Rust IPC benchmark produced 7 rows, expected 8"):
                            report.run_bench("release", 1, raw, "ipc")
                        self.assertTrue((raw / "repeat-1/tmp").exists())
                    else:
                        samples = report.run_bench("release", 1, raw, "ipc")
                        self.assertEqual(len(samples), 8)
                        self.assertEqual(samples["IPC/rust/plain/protobuf-decode"], report.Sample(1, 2, None, 100))
                        self.assertFalse((raw / "repeat-1/tmp").exists())

    def test_saved_csv_report_and_relative_comparison(self):
        with tempfile.TemporaryDirectory() as directory:
            new, old = Path(directory) / "new", Path(directory) / "old"
            for target, values in ((old, (10, 12, 11)), (new, (8, 9, 10))):
                report.data.add_metadata(target, "gamefree", "", {
                    "build": "release", "system": "Linux", "machine": "x86_64",
                    "cpu_count": 16, "host": "same-host"})
                for index, value in enumerate(values, 1):
                    report.data.add_metric(target, "daemon", "", "render", "duration", "p50", "us", index, value)
            absolute = report.data.render(new, old)
            relative = report.data.render(new, old, "relative")
            self.assertIn("9.000 ± 1.000 us", absolute)
            self.assertIn("-18.18%", absolute)
            self.assertIn("-18.18%", relative)
            self.assertNotIn("±", relative.split("| daemon / render / duration", 1)[1])

    def test_latest_report_has_stable_name_and_no_capture_dates(self):
        with tempfile.TemporaryDirectory() as directory:
            run_dir = Path(directory) / "full-20260924T230211Z"
            report.data.add_metadata(run_dir, "gamefree", "", {
                "started": "2026-09-24T23:02:11Z", "build": "release"})
            report.data.add_metric(run_dir, "daemon", "", "render", "duration", "p50", "us", 1, 10)
            latest = report.data.render(run_dir, latest=True)
            self.assertIn("# Latest benchmark report", latest)
            self.assertIn("daemon / render / duration", latest)
            self.assertIn("| gamefree | build | release |", latest)
            self.assertNotIn("2026", latest)
            self.assertNotIn("20260924", latest)
            self.assertNotIn("| started |", latest)

    def test_latest_can_fill_missing_phases_without_mixing_old_phase_rows(self):
        with tempfile.TemporaryDirectory() as directory:
            current = Path(directory) / "daemon-current"
            fallback = Path(directory) / "full-20260924T230211Z"
            for target, phase, value in ((fallback, "render", 90),
                                         (fallback, "storage", 40),
                                         (current, "render", 50)):
                report.data.add_metric(target, "daemon", phase, "case", "duration", "p50", "us", 1, value)
                report.data.add_metadata(target, "daemon", phase,
                                         {"started": "2026-09-24T23:02:11Z", "runner_revision": "abc"})
            report.data.add_metric(fallback, "ipc", "", "plain", "duration", "p50", "us", 1, 10)
            report.data.add_outcomes(fallback, "daemon", "render", "", 1, {"failed": 7})
            report.data.add_outcomes(current, "daemon", "render", "", 1, {"complete": 3000})
            combined = report.data.render(current, latest=True, fallback=fallback)
            self.assertIn("| daemon / render | current |", combined)
            self.assertIn("| daemon / storage | saved fallback |", combined)
            self.assertIn("ipc / plain / duration", combined)
            self.assertIn("50.000 us", combined)
            self.assertNotIn("90.000 us", combined)
            self.assertIn("| daemon / render | 1 | complete | 3000 |", combined)
            self.assertNotIn("| daemon / render | 1 | failed | 7 |", combined)
            self.assertNotIn("2026", combined)

    def test_report_rounds_elapsed_metadata_but_keeps_csv_exact(self):
        with tempfile.TemporaryDirectory() as directory:
            run = Path(directory) / "trial"
            report.data.add_metadata(run, "daemon", "render", {
                "actual_seconds": "60.00008285899821",
                "schedule_slip_seconds": "0.00006743499762",
                "sent_events": "3000",
                "runner_revision": "48b87622",
            })
            shown = report.data.render(run, latest=True)
            self.assertIn("| daemon / render | actual_seconds | 60.000 |", shown)
            self.assertIn("| daemon / render | schedule_slip_seconds | 0.000 |", shown)
            self.assertIn("| daemon / render | sent_events | 3000 |", shown)
            self.assertIn("| daemon / render | runner_revision | 48b87622 |", shown)
            self.assertEqual(report.data.read(run / "run.csv")[0]["value"], "60.00008285899821")

    def test_gamefree_comparison_requires_matching_build_and_host(self):
        with tempfile.TemporaryDirectory() as directory:
            new, old = Path(directory) / "new", Path(directory) / "old"
            for target, build, host in ((old, "debug", "old-host"), (new, "release", "new-host")):
                report.data.add_metadata(target, "gamefree", "", {
                    "build": build, "system": "Linux", "machine": "x86_64",
                    "cpu_count": 16, "host": host})
                report.data.add_metric(target, "daemon", "", "render", "duration", "p50", "us", 1, 10)
            self.assertIn("incompatible workload", report.data.render(new, old, "relative"))
            report.data.add_metadata(new, "gamefree", "", {"build": "debug"})
            self.assertIn("incompatible workload", report.data.render(new, old, "relative"))
            report.data.add_metadata(new, "gamefree", "", {"host": "old-host"})
            self.assertIn("+0.00%", report.data.render(new, old, "relative"))

    def test_failed_benchmark_keeps_its_output_log(self):
        class FailedProcess:
            stdout = io.StringIO("benchmark failed after setup\n")

            def wait(self):
                return 7

        with tempfile.TemporaryDirectory() as directory:
            raw = Path(directory) / "raw"
            with patch.object(report.subprocess, "Popen", return_value=FailedProcess()):
                with self.assertRaisesRegex(RuntimeError, "exit status 7"):
                    report.run_bench("release", 1, raw, "daemon")
            self.assertEqual("benchmark failed after setup\n",
                             (raw / "repeat-1" / "gamefree.log").read_text())

    def test_comparison_shows_baseline_only_metrics(self):
        with tempfile.TemporaryDirectory() as directory:
            new, old = Path(directory) / "new", Path(directory) / "old"
            report.data.add_metric(new, "daemon", "", "kept", "duration", "p50", "us", 1, 10)
            report.data.add_metric(old, "daemon", "", "removed", "duration", "p50", "us", 1, 20)
            text = report.data.render(new, old)
            self.assertIn("daemon / removed / duration | p50 | 20.000 us | — | — | 0 | missing", text)

    def test_outlier_changes_range_not_median(self):
        sample = report.summarize_runs([run(1, 4, 10), run(100, 200, 1000), run(2, 3, 20)])["case"]
        self.assertEqual((2, 4, 20), (sample.p50, sample.p95, sample.bytes_per_op))
        self.assertEqual((1, 100), sample.p50_range)
        self.assertEqual((3, 200), sample.p95_range)
        self.assertEqual((10, 1000), sample.bytes_range)

    def test_missing_benchmark_rejected(self):
        with self.assertRaisesRegex(RuntimeError, "missing: case"):
            report.summarize_runs([run(1, 2), OrderedDict()])

    def test_wire_changes_rejected(self):
        with self.assertRaisesRegex(RuntimeError, "wire size changed"):
            report.summarize_runs([run(1, 2), run(1, 2, wire=101)])

    def test_unmeasured_allocations_stay_absent(self):
        sample = report.summarize_runs([run(1, 2, None)] * 3)["case"]
        self.assertIsNone(sample.bytes_per_op)
        self.assertIsNone(sample.bytes_range)

    def test_build_once_before_three_runs(self):
        events = []
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "report.md"
            with patch.object(report.data, "ROOT", Path(directory) / "results"), \
                    patch.object(sys, "argv", ["bench.report", "run", "--run", "trial", "--output", str(output)]), \
                    patch.object(report, "commit_hash", return_value="test"), \
                    patch.object(report.subprocess, "run", side_effect=lambda *a, **k: events.append("build")) as build, \
                    patch.object(report, "run_bench", side_effect=lambda b, n, p, s: events.append(n) or run(n, n + 1)):
                self.assertEqual(0, report.main())
            self.assertEqual(["build", 1, 2, 3], events)
            self.assertEqual(["bench.runner", "build", "gamefree"], build.call_args.args[0][-3:])
            self.assertEqual("release", build.call_args.kwargs["env"]["BUILD"])
            self.assertIn("2.000 ± 1.000", output.read_text())
            self.assertTrue((Path(directory) / "results" / "trial" / "metrics.csv").exists())

    def test_deviation_is_optional_and_counts_stay_integral(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory)
            report.data.add_metric(target, "daemon", "render", "case", "duration", "p50", "us", 1, 1)
            report.data.add_metric(target, "daemon", "render", "case", "duration", "p50", "us", 2, 3)
            report.data.add_metric(target, "daemon", "render", "case", "frames", "total", "count", 1, 7)
            shown = report.data.render(target)
            self.assertIn("2.000 ± 1.414 us", shown)
            self.assertIn("7 count", shown)
            self.assertNotIn("7 ±", shown)

if __name__ == "__main__":
    unittest.main()
