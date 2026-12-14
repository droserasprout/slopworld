"""Protect recipe argument boundaries, failure ordering and side-effect isolation."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

import yaml

from tools import ROOT

JUST = shutil.which('just')


@unittest.skipUnless(JUST, 'just is required')
class RecipeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(prefix='slopworld recipes ')
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        self.log = self.directory / 'calls.jsonl'
        stub = self.directory / 'stub'
        stub.write_text(
            f'#!{sys.executable}\n'
            + """
import json, os, pathlib, sys
tool = pathlib.Path(sys.argv[0]).name
keys = ("BUILD", "CARGOFLAGS", "JUST_CMD", "RUSTC_WRAPPER", "SCCACHE_DIR", "LLVM_COV", "LLVM_PROFDATA", "SLOPWORLD_DIST")
with open(os.environ["RECIPE_TEST_LOG"], "a") as log:
    log.write(json.dumps({"tool": tool, "args": sys.argv[1:], "cwd": os.getcwd(),
        "env": {key: os.environ.get(key) for key in keys}}) + "\\n")
if tool == os.environ.get("RECIPE_TEST_FAIL"):
    sys.exit(23)
"""
        )
        stub.chmod(0o755)
        for tool in ('cargo', 'uv', 'npm', 'container'):
            (self.directory / tool).symlink_to(stub)
        self.env = os.environ.copy()
        # Make results independent of the caller's selected build/profile/tool settings.
        settings = '\n'.join(path.read_text() for path in (ROOT / 'just').glob('*.just'))
        for key in re.findall(r'^(?:export )?([A-Z][A-Z_]+) :=', settings, re.MULTILINE):
            self.env.pop(key, None)
        self.env.update(PATH=str(self.directory) + os.pathsep + os.environ['PATH'], RECIPE_TEST_LOG=str(self.log))

    def run_recipe(self, *args: str, cwd: Path = ROOT, success: bool = True) -> subprocess.CompletedProcess[str]:
        assert JUST is not None
        result = subprocess.run([JUST, *args], cwd=cwd, env=self.env, capture_output=True, text=True, check=False)
        if success:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
        return result

    def calls(self, tool: str) -> list[dict[str, Any]]:
        if not self.log.exists():
            return []
        return [call for line in self.log.read_text().splitlines() if (call := json.loads(line))['tool'] == tool]

    def test_coverage_preserves_output_paths_and_llvm_overrides(self) -> None:
        output = self.directory / 'coverage output'
        self.env.update(LLVM_COV='/custom/llvm-cov', LLVM_PROFDATA='/custom/llvm-profdata')
        self.run_recipe(f'COVERAGE_DIR={output}', 'daemon-coverage')
        calls = self.calls('cargo')
        for call in calls:
            self.assertEqual(call['env']['LLVM_COV'], '/custom/llvm-cov')
            self.assertEqual(call['env']['LLVM_PROFDATA'], '/custom/llvm-profdata')
        self.assertEqual(calls[0]['args'], ['llvm-cov', 'clean', '--workspace'])
        reports = [call['args'] for call in calls if '--output-path' in call['args']]
        self.assertEqual(
            {args[-1] for args in reports},
            {
                str(output / 'rust.cobertura.xml'),
                str(output / 'rust.filtered.cobertura.xml'),
            },
        )

    def test_failed_coverage_cleanup_prevents_collection_and_reports(self) -> None:
        self.env['RECIPE_TEST_FAIL'] = 'cargo'
        self.run_recipe(f'COVERAGE_DIR={self.directory / "coverage"}', 'daemon-coverage', success=False)
        (call,) = self.calls('cargo')
        self.assertEqual(call['args'], ['llvm-cov', 'clean', '--workspace'])

    def test_parallel_ci_jobs_check_out_the_same_resolved_commit(self) -> None:
        workflow = yaml.safe_load((ROOT / '.github/workflows/test.yml').read_text())
        jobs = workflow['jobs']
        for name in ('rust', 'tools', 'client'):
            with self.subTest(job=name):
                self.assertEqual(jobs[name]['needs'], 'revision')
                checkout = next(
                    step for step in jobs[name]['steps'] if step.get('uses', '').startswith('actions/checkout@')
                )
                self.assertEqual(checkout['with']['ref'], '${{ needs.revision.outputs.commit }}')

    def test_daemon_tests_preserve_rust_test_arguments(self) -> None:
        self.run_recipe('daemon-test', '--', '--skip', 'filter with spaces')
        (cargo,) = self.calls('cargo')
        self.assertEqual(cargo['args'][-3:], ['--', '--skip', 'filter with spaces'])

    def test_ci_tools_runs_every_tool_suite_without_compiling_rust(self) -> None:
        self.run_recipe('ci-tools')
        args = [call['args'] for call in self.calls('uv')]
        self.assertTrue(any('tools.protocol.api_contract' in call for call in args))
        self.assertEqual(self.calls('cargo'), [])
        self.assertIn(
            ['run', '--locked', 'python', '-m', 'pytest', '--quiet', '--numprocesses=auto', '--maxprocesses=6'], args
        )

    def test_pytest_selection_preserves_spaces_in_arguments(self) -> None:
        self.run_recipe('tools-test', 'tools/recipes', '-k', 'release or failure')
        (call,) = self.calls('uv')
        self.assertEqual(call['args'][-3:], ['tools/recipes', '-k', 'release or failure'])

    def test_client_pass_through_recipes_preserve_spaces_in_arguments(self) -> None:
        for recipe, prefix in (
            ('client-e2e', ['run', '--silent', 'e2e', '--']),
            ('client-e2e-browser', ['exec', '--no', '--', 'playwright', 'install', 'chromium', '--only-shell']),
            ('client-tauri', ['exec', 'tauri', '--', 'build']),
        ):
            with self.subTest(recipe=recipe):
                self.log.unlink(missing_ok=True)
                self.run_recipe(recipe, '-g', 'drag and drop')
                (call,) = self.calls('npm')
                self.assertEqual(call['args'], [*prefix, '-g', 'drag and drop'])
        self.log.unlink()
        self.run_recipe('client-package', 'deb', '--label', 'two words')
        (call,) = self.calls('uv')
        self.assertEqual(call['args'][-3:], ['deb', '--label', 'two words'])

    def test_ci_runs_the_client_unit_checks(self) -> None:
        plan = self.run_recipe('--dry-run', 'ci').stderr
        for command in ('npm ci', 'npm run --silent check', 'npm test', 'ruff check', 'cargo clippy'):
            self.assertIn(command, plan)

    def test_selected_runner_receives_help_and_separator_unchanged(self) -> None:
        self.run_recipe('tools-test', '--help')
        (call,) = self.calls('uv')
        self.assertEqual(call['args'][-1], '--help')
        self.log.unlink()
        self.run_recipe('daemon-test', '--', '--nocapture')
        (call,) = self.calls('cargo')
        self.assertEqual(call['args'][-2:], ['--', '--nocapture'])

    def test_benchmark_suite_and_options_are_forwarded(self) -> None:
        self.run_recipe('BUILD=release', 'bench-run', 'daemon', '--run', 'trial with spaces')
        (call,) = self.calls('uv')
        self.assertEqual(call['args'][-6:], ['--suite', 'daemon', '--build', 'release', '--run', 'trial with spaces'])

    def run_python_tools(self) -> None:
        # Let `uv run --locked python ...` reach the real tool so the container stub sees its parsing.
        uv = self.directory / 'uv'
        uv.unlink()
        uv.write_text(
            f'#!{sys.executable}\n'
            'import os, sys\n'
            'assert sys.argv[1:4] == ["run", "--locked", "python"], sys.argv\n'
            'os.execv(sys.executable, [sys.executable, *sys.argv[4:]])\n'
        )
        uv.chmod(0o755)

    def test_docker_image_builds_from_the_checkout_root(self) -> None:
        self.run_python_tools()
        self.env['CONTAINER'] = 'container'
        self.run_recipe('docker-image', 'slopworld:test')
        (call,) = self.calls('container')
        self.assertEqual(call['cwd'], str(ROOT))
        self.assertEqual(call['args'][0], 'build')
        self.assertEqual(call['args'][-1], '.')
        self.assertIn('docker/Dockerfile', call['args'])
        self.assertIn('slopworld:test', call['args'])
        self.assertFalse(any(arg.startswith('SLOPWORLD_BUILD_VERSION') for arg in call['args']))
        self.log.unlink()
        self.run_recipe('VERSION=1.2.3', 'docker-image', 'slopworld:test')
        (call,) = self.calls('container')
        self.assertIn('SLOPWORLD_BUILD_VERSION=1.2.3', call['args'])

    def test_container_settings_are_shell_words_in_every_container_recipe(self) -> None:
        self.run_python_tools()
        self.env.update(
            CONTAINER=f'"{self.directory / "container"}" --remote',
            CONTAINER_BUILD_ARGS="--build-arg 'NOTE=two words' $(false)",
            CONTAINER_RUN_ARGS='--env "NOTE=two words"',
        )
        build = ['--remote', 'build', '--build-arg', 'NOTE=two words', '$(false)']
        for recipe, prefix in (
            (['docker-image'], build),
            (['image-debian'], build),
            (['package-test', 'debian'], ['--remote', 'run', '--env', 'NOTE=two words']),
        ):
            with self.subTest(recipe=recipe):
                self.log.unlink(missing_ok=True)
                self.run_recipe(*recipe)
                (call,) = self.calls('container')
                self.assertEqual(call['args'][: len(prefix)], prefix)

    def test_distribution_recipes_pass_the_distribution_to_their_tools(self) -> None:
        for distribution in ('arch', 'debian', 'fedora'):
            with self.subTest(distribution=distribution):
                self.log.unlink(missing_ok=True)
                self.run_recipe(f'image-{distribution}')
                (image,) = self.calls('uv')
                self.assertEqual(image['args'][4:6], ['tools.release.container', 'build'])
                self.assertIn(f'packaging/{distribution}/Dockerfile', image['args'])
                self.log.unlink()
                self.run_recipe(f'package-{distribution}')
                (package,) = self.calls('uv')
                self.assertEqual(package['args'][-2:], ['tools.release.native', distribution])

    def test_invalid_image_target_and_failed_launcher_never_build_images(self) -> None:
        for what in ('typo', 'sidecar', 'build'):
            self.run_recipe(f'image-{what}', success=False)
            self.assertFalse(self.log.exists())
        help_text = self.run_recipe('--list').stdout
        for what in ('arch', 'debian', 'fedora'):
            self.assertIn(what, help_text)
        self.assertFalse(self.log.exists())

    def test_release_build_uses_environment_and_command_override(self) -> None:
        self.env['BUILD'] = 'debug'
        self.run_recipe('BUILD=release', 'daemon-build')
        (call,) = self.calls('cargo')
        self.assertEqual(call['args'], ['build', '--quiet', '--locked', '--release'])
        self.assertEqual(call['env']['BUILD'], 'release')
        self.assertEqual(call['cwd'], str(ROOT / 'slopd'))

    def test_release_install_embeds_a_fresh_bundle_instead_of_web_dist(self) -> None:
        self.env.pop('SLOPWORLD_DIST', None)
        self.run_recipe('BUILD=release', '_daemon-install-build')
        calls = [json.loads(line) for line in self.log.read_text().splitlines()]
        bundle = str(ROOT / 'target/release/web')
        self.assertEqual([call['tool'] for call in calls], ['npm', 'cargo'])
        self.assertEqual(calls[0]['args'][-3:], ['--outDir', bundle, '--emptyOutDir'])
        self.assertEqual(calls[1]['env']['SLOPWORLD_DIST'], bundle)
        self.assertEqual(calls[1]['args'], ['build', '--quiet', '--locked', '--release'])

    def test_debug_or_named_bundle_installs_build_no_client(self) -> None:
        for settings, bundle in ((['BUILD=debug'], None), (['BUILD=release'], '/packaged/web')):
            with self.subTest(settings=settings):
                self.log.unlink(missing_ok=True)
                self.env['SLOPWORLD_DIST'] = bundle or ''
                self.run_recipe(*settings, '_daemon-install-build')
                (call,) = [json.loads(line) for line in self.log.read_text().splitlines()]
                self.assertEqual(call['tool'], 'cargo')
                self.assertEqual(call['env']['SLOPWORLD_DIST'], bundle or '')

    def test_install_builds_through_the_bundle_aware_build_only(self) -> None:
        result = self.run_recipe('--dry-run', 'BUILD=release', 'install')
        self.assertEqual(result.stderr.count('cargo build'), 1)
        self.assertIn('client-bundle', result.stderr)

    def test_build_overrides_preserve_frozen_flags(self) -> None:
        self.run_recipe('BUILD=release', 'CARGOFLAGS=--release --frozen', 'daemon-build')
        (call,) = self.calls('cargo')
        self.assertEqual(call['args'], ['build', '--quiet', '--locked', '--release', '--frozen'])

    def test_rust_cache_wrapper_discovery_and_explicit_overrides(self) -> None:
        (self.directory / 'sccache').symlink_to(self.directory / 'stub')
        self.run_recipe('daemon-build')
        (call,) = self.calls('cargo')
        self.assertEqual(call['env']['RUSTC_WRAPPER'], str(self.directory / 'sccache'))
        self.assertEqual(call['env']['SCCACHE_DIR'], str(Path.home() / '.cache/sccache'))
        for wrapper in ('', '/custom/wrapper'):
            with self.subTest(wrapper=wrapper):
                self.log.unlink()
                self.run_recipe(f'RUSTC_WRAPPER={wrapper}', 'SCCACHE_DIR=/custom/cache', 'daemon-build')
                (call,) = self.calls('cargo')
                self.assertEqual(call['env']['RUSTC_WRAPPER'], wrapper)
                self.assertEqual(call['env']['SCCACHE_DIR'], '/custom/cache')

    def test_invalid_build_fails_before_running_commands(self) -> None:
        result = self.run_recipe('BUILD=fast', 'daemon-build', success=False)
        self.assertIn('BUILD must be exactly debug or release', result.stderr)
        self.assertFalse(self.log.exists())

    def test_refresh_is_explicit_and_regenerates_licenses_last(self) -> None:
        self.env['CARGO_TARGET_DIR'] = str(self.directory / 'other targets')
        self.run_recipe('generate-all')
        modules = [call['args'][call['args'].index('-m') + 1] for call in self.calls('uv')]
        self.assertEqual(modules[0], 'tools.cli_completions')
        self.assertEqual(modules[-1], 'tools.licenses.client_attributions')
        calls = [json.loads(line) for line in self.log.read_text().splitlines()]
        self.assertEqual([call['tool'] for call in calls[:2]], ['cargo', 'uv'])
        self.assertEqual(
            [(Path(call['cwd']).name, call['args']) for call in self.calls('cargo')],
            [('slopd', ['build', '--quiet', '--locked'])],
        )
        for module in ('tools.assets.appicon', 'tools.licenses.client_attributions'):
            self.assertIn(module, modules)
        self.assertFalse(any('lock' in call['args'] for call in self.calls('uv')))

    def test_lock_refresh_updates_every_graph_before_regenerating_notices(self) -> None:
        self.run_recipe('deps-update')
        self.assertEqual(
            [(call['cwd'], call['args']) for call in self.calls('cargo')],
            [(str(ROOT), ['update']), (str(ROOT / 'web/src-tauri'), ['update'])],
        )
        self.assertEqual(
            [(call['cwd'], call['args'][:4]) for call in self.calls('npm')],
            [
                (str(ROOT / 'web'), ['exec', '--no', '--', 'ncu']),
                (str(ROOT / 'web'), ['install', '--no-fund']),
            ],
        )
        uv = self.calls('uv')
        self.assertEqual(uv[0]['args'], ['lock', '--upgrade'])
        self.assertEqual(uv[-1]['args'][-1], 'tools.licenses.client_attributions')

    def test_dependency_audit_covers_both_rust_locks_and_shipped_npm_packages(self) -> None:
        self.run_recipe('deps-audit')
        policy = ['check', '--config', 'deny.toml', 'advisories', 'licenses']
        self.assertEqual(
            [(call['cwd'], call['args']) for call in self.calls('cargo')],
            [
                (str(ROOT), ['deny', '--manifest-path', 'Cargo.toml', *policy]),
                (str(ROOT), ['deny', '--manifest-path', 'web/src-tauri/Cargo.toml', *policy]),
            ],
        )
        self.assertEqual(
            [(call['cwd'], call['args']) for call in self.calls('npm')],
            [(str(ROOT / 'web'), ['audit', '--omit=dev'])],
        )

    def test_failed_relock_does_not_publish_new_notices(self) -> None:
        self.env['RECIPE_TEST_FAIL'] = 'cargo'
        self.run_recipe('deps-update', success=False)
        self.assertEqual(len(self.calls('cargo')), 1)
        self.assertEqual([call['args'] for call in self.calls('uv')], [['lock', '--upgrade']])

    def test_daemon_build_does_not_invoke_python(self) -> None:
        (self.directory / 'python3').symlink_to(self.directory / 'stub')
        self.env['RECIPE_TEST_FAIL'] = 'python3'
        self.run_recipe('daemon-build')
        self.assertEqual(len(self.calls('cargo')), 1)
        self.assertEqual(self.calls('uv'), [])
        self.assertEqual(self.calls('python3'), [])

    def test_checks_and_builds_have_no_generation_dependencies(self) -> None:
        generators = (
            'tools.docs.api_docs',
            'tools.assets.appicon',
            'tools.assets.favicon',
            'tools.licenses.client_attributions',
        )
        for command in (
            ('build',),
            ('test',),
            ('ci',),
            ('bench-run',),
            ('docs-build',),
            ('docs-serve',),
            ('install',),
        ):
            with self.subTest(command=command):
                result = self.run_recipe('--dry-run', *command)
                # A generator's --check mode only compares.
                commands = [line for line in result.stderr.splitlines() if not line.endswith(' --check')]
                for generator in generators:
                    self.assertNotIn(generator, '\n'.join(commands))
                for line in result.stderr.splitlines():
                    if 'tools.protocol.api_contract' in line:
                        self.assertTrue(line.endswith('--check'), line)


if __name__ == '__main__':
    unittest.main()
