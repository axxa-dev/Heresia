#!/usr/bin/env python3
"""Verify gate routing and benchmark verdicts without running Cargo or a GUI."""
from contextlib import redirect_stdout
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).with_name('quality-gates.py')
spec = importlib.util.spec_from_file_location('quality_gates', SCRIPT)
gates = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gates)


class Gate(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        scripts = self.root / 'scripts'
        scripts.mkdir()
        for name in ('test-dev.py', 'test-added-later.py', 'gen-docs.py', 'ordinary-script.py'):
            (scripts / name).touch()
        (scripts / 'test-directory.py').mkdir()
        self.enterContext(patch.object(gates, 'ROOT', self.root))
        self.output = self.enterContext(redirect_stdout(io.StringIO()))
        self.commands = []
        self.failing_command = None
        self.enterContext(patch.object(gates.subprocess, 'run', side_effect=self.run_command))

    def run_command(self, command, *, cwd):
        self.assertEqual(cwd, self.root)
        self.commands.append(command)
        return subprocess.CompletedProcess(command, int(command == self.failing_command))

    def plan(self):
        python = [sys.executable, '-B']
        return [
            ['cargo', 'fmt', '--all', '--', '--check'],
            [*python, 'scripts/test-added-later.py'],
            [*python, 'scripts/test-dev.py'],
            [*python, 'scripts/gen-docs.py', '--check'],
            ['cargo', 'xtask', 'check-languages'],
            ['cargo', 'clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings'],
            ['cargo', 'nextest', 'run', '--locked', '--workspace'],
            ['cargo', 'test', '--locked', '--doc', '--workspace'],
            ['cargo', 'audit', '--deny', 'warnings'],
            ['cargo', 'deny', '--locked', 'check'],
        ]

    def test_gate_runs_the_ordered_plan_and_discovers_tests(self):
        with patch.object(shutil, 'which', return_value='installed'):
            self.assertEqual(gates.main(['gate']), 0)
        self.assertEqual(self.commands, self.plan())
        self.assertIn('OVERALL PASS', self.output.getvalue())

    def test_first_failure_stops_the_gate_and_remaining_steps_in_that_task(self):
        self.failing_command = ['cargo', 'nextest', 'run', '--locked', '--workspace']
        with patch.object(shutil, 'which', return_value='installed'):
            self.assertEqual(gates.main(['gate']), 1)
        plan = self.plan()
        self.assertEqual(self.commands, plan[:plan.index(self.failing_command) + 1])
        self.assertRegex(self.output.getvalue(), r'FAIL\s+test\s+exited with 1')
        self.assertIn('OVERALL FAIL', self.output.getvalue())

    def test_invalid_translations_stop_the_gate_before_compilation(self):
        self.failing_command = ['cargo', 'xtask', 'check-languages']
        self.assertEqual(gates.main(['gate']), 1)
        plan = self.plan()
        self.assertEqual(self.commands, plan[:plan.index(self.failing_command) + 1])
        self.assertRegex(self.output.getvalue(), r'FAIL\s+languages\s+exited with 1')

    def test_missing_audit_tools_are_inconclusive_and_fail_the_gate(self):
        empty = self.root / 'empty'
        empty.mkdir()
        with patch.dict(os.environ, {'PATH': str(empty), 'CARGO_HOME': str(empty)}):
            self.assertEqual(gates.main(['gate']), 1)
        self.assertEqual(self.commands, [command for command in self.plan() if command[1] not in ('nextest', 'audit', 'deny')])
        for name, tool in (('test', 'nextest'), ('audit', 'audit'), ('deny', 'deny')):
            self.assertRegex(self.output.getvalue(), rf'INCONCLUSIVE\s+{name}\s+.*cargo-{tool}')
        self.assertIn('OVERALL INCONCLUSIVE', self.output.getvalue())

    def test_standalone_audit_also_checks_policy_when_advisories_fail(self):
        self.failing_command = ['cargo', 'audit', '--deny', 'warnings']
        with patch.object(shutil, 'which', return_value='installed'):
            self.assertEqual(gates.main(['audit']), 1)
        self.assertEqual(self.commands, self.plan()[-2:])
        self.assertRegex(self.output.getvalue(), r'FAIL\s+audit\s+exited with 1')
        self.assertRegex(self.output.getvalue(), r'PASS\s+deny\s+succeeded')


@unittest.skipUnless(os.name == 'posix' and shutil.which('bash'), 'shell wrappers require Bash')
class Wrappers(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.workspace = self.root / 'workspace'
        self.workspace.mkdir()
        for name in ('check.sh', 'build.sh'):
            shutil.copy2(SCRIPT.parents[1] / name, self.workspace)
        (self.workspace / 'scripts').mkdir()
        shutil.copy2(SCRIPT.with_name('release_paths.py'), self.workspace / 'scripts')
        tools = self.root / 'tools'
        tools.mkdir()
        cargo = tools / 'cargo'
        self.log = self.root / 'cargo.log'
        cargo.write_text('#!/bin/sh\nprintf "%s\\n" "$PWD" "$@" > "$CARGO_LOG"\nexit "${CARGO_RESULT:-0}"\n',
                         encoding='utf-8')
        cargo.chmod(0o755)
        self.environment = {'PATH': os.pathsep.join((str(tools), os.defpath)), 'CARGO_LOG': str(self.log)}

    def run_wrapper(self, name, *arguments, **environment):
        return subprocess.run([self.workspace / name, *arguments], cwd=self.root,
                              env=self.environment | environment, capture_output=True, text=True, timeout=10)

    def test_check_defaults_to_gate_and_propagates_cargo_status(self):
        result = self.run_wrapper('check.sh')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.log.read_text().splitlines(), [str(self.workspace), 'xtask', 'gate'])
        result = self.run_wrapper('check.sh', 'bench', CARGO_RESULT='9')
        self.assertEqual(result.returncode, 9, result.stderr)
        self.assertEqual(self.log.read_text().splitlines(), [str(self.workspace), 'xtask', 'bench'])

    def test_release_build_selects_only_desktop_and_workers_and_prints_paths(self):
        binaries = ('heresia', 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host',
                    'heresia-native-host', 'heresia-store-fetch', 'heresia-diag')
        target = 'release cache 100%'
        result = self.run_wrapper('build.sh', 'desktop', CARGO_TARGET_DIR=target,
                                  CARGO_BUILD_TARGET='x86_64-unknown-linux-gnu')
        self.assertEqual(result.returncode, 0, result.stderr)
        expected = [str(self.workspace), 'build', '--release', '--locked', '-p', 'heresia-app',
                    '-p', 'heresia-ui', '-p', 'heresia-store-fetch', '-p', 'heresia-diag']
        for name in binaries:
            expected.extend(('--bin', name))
        self.assertEqual(self.log.read_text().splitlines(), expected)
        self.assertEqual(result.stdout.splitlines(), [
            str(self.workspace / target / 'x86_64-unknown-linux-gnu' / 'release' / name) for name in binaries])

    def test_windows_release_build_adds_the_sign_in_helper(self):
        binaries = ('heresia', 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host', 'heresia-native-host',
                    'heresia-store-fetch', 'heresia-open-key')
        result = self.run_wrapper('build.sh', 'desktop', CARGO_TARGET_DIR='out',
                                  CARGO_BUILD_TARGET='x86_64-pc-windows-msvc')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.log.read_text().splitlines()[-2:], ['--bin', 'heresia-open-key'])
        self.assertEqual(result.stdout.splitlines(),
                         [str(self.workspace / 'out' / 'x86_64-pc-windows-msvc' / 'release' / f'{name}.exe')
                          for name in binaries])

    def test_macos_release_build_uses_the_shared_desktop_programs(self):
        binaries = ('heresia', 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host',
                    'heresia-native-host', 'heresia-store-fetch')
        result = self.run_wrapper('build.sh', CARGO_BUILD_TARGET='x86_64-apple-darwin')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.log.read_text().splitlines()[10:],
                         [argument for name in binaries for argument in ('--bin', name)])
        self.assertEqual(result.stdout.splitlines(), [
            str(self.workspace / 'target/x86_64-apple-darwin/release' / name) for name in binaries])

    def test_failed_release_build_does_not_print_artifacts(self):
        result = self.run_wrapper('build.sh', 'desktop', CARGO_RESULT='9')
        self.assertEqual(result.returncode, 9, result.stderr)
        self.assertEqual(result.stdout, '')


class Benchmark(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.baseline = self.root / 'baseline.json'
        self.baseline.write_text(json.dumps({
            'environment': {'max_cv': 0.35, 'max_load_avg': 4.0},
            'scenarios': {'fixture': {'processes': 200, 'frames': 12, 'metrics': {
                'cpu_ms': {'baseline': 10, 'warn_rel': 0.2, 'fail_rel': 0.5, 'budget': 18},
            }}},
        }), encoding='utf-8')
        self.exe = self.root / 'not-executed'
        self.exe.touch()
        self.enterContext(patch.object(gates, 'ROOT', self.root))
        self.enterContext(patch.object(gates, 'BASELINE', self.baseline))
        self.enterContext(patch.dict(os.environ, {'HERESIA_PERF_SETTLE': '0'}))
        self.output = self.enterContext(redirect_stdout(io.StringIO()))

    def run_bench(self, samples, *, load=0, exit_code=0):
        artifact = {'reason': 'compiler-artifact', 'target': {'name': 'heresia', 'kind': ['bin']},
                    'executable': str(self.exe)}
        build = subprocess.CompletedProcess([], 0, json.dumps(artifact))
        runs = [subprocess.CompletedProcess([], exit_code, json.dumps({} if value is None else {'cpu_ms': value}))
                for value in samples]
        with patch.object(os, 'getloadavg', return_value=(load, 0, 0), create=True), \
                patch.object(gates.subprocess, 'run', side_effect=[build, *runs]) as run:
            code = gates.main(['bench'])
        expected_runs = 1 if exit_code else len(runs)
        self.assertEqual(run.call_count, 1 + expected_runs)
        self.assertEqual(run.call_args.args[0],
                         [str(self.exe), 'benchmark', '--processes', '200', '--frames', '12'])
        return code, self.output.getvalue()

    def test_median_is_judged_not_mean_or_worst_sample(self):
        code, output = self.run_bench([19, 10, 10])
        self.assertEqual(code, 0)
        self.assertIn('cpu_ms=10.000', output)
        self.assertIn('OVERALL PASS', output)

    def test_relative_warning_does_not_fail(self):
        code, output = self.run_bench([12, 13, 14])
        self.assertEqual(code, 0)
        self.assertIn('> warn_rel', output)
        self.assertIn('OVERALL WARN', output)

    def test_relative_regression_fails_below_absolute_budget(self):
        code, output = self.run_bench([15, 16, 17])
        self.assertEqual(code, 1)
        self.assertIn('> fail_rel', output)
        self.assertIn('OVERALL FAIL', output)

    def test_absolute_budget_is_checked_before_relative_thresholds(self):
        code, output = self.run_bench([19, 19, 19])
        self.assertEqual(code, 1)
        self.assertIn('> budget=18', output)
        self.assertIn('OVERALL FAIL', output)

    def test_high_variation_is_inconclusive(self):
        code, output = self.run_bench([3, 13, 23])
        self.assertEqual(code, 1)
        self.assertIn('cv=0.63', output)
        self.assertIn('OVERALL INCONCLUSIVE', output)

    def test_high_load_is_inconclusive_even_for_over_budget_median(self):
        code, output = self.run_bench([19, 19, 19], load=4.1)
        self.assertEqual(code, 1)
        self.assertIn('load=4.1', output)
        self.assertIn('OVERALL INCONCLUSIVE', output)
        self.assertNotIn('> budget=18', output)

    def test_missing_measurement_is_inconclusive(self):
        code, output = self.run_bench([None, None, None])
        self.assertEqual(code, 1)
        self.assertIn('cpu_ms missing', output)
        self.assertIn('OVERALL INCONCLUSIVE', output)

    def test_failed_benchmark_process_is_inconclusive(self):
        code, output = self.run_bench([None], exit_code=9)
        self.assertEqual(code, 1)
        self.assertIn('benchmark exited with 9', output)
        self.assertIn('OVERALL INCONCLUSIVE', output)


if __name__ == '__main__':
    unittest.main()
