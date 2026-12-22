#!/usr/bin/env python3
"""Exercise standalone WASM packaging with a synthetic project and mocked Cargo."""
import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location('package_plugin', Path(__file__).with_name('package-plugin.py'))
PACKAGER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PACKAGER)


class Packaging(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.project = self.root / 'fixture-guest'
        self.project.mkdir()
        self.cargo = self.project / 'Cargo.toml'
        self.cargo.write_text('[package]\nname = "fixture-guest"\nversion = "0.1.0"\n[workspace]\n', encoding='utf-8')
        (self.project / 'LICENSE').write_text('Fixture license\n', encoding='utf-8')
        (self.project / 'NOTICE').write_text('Fixture notice\n', encoding='utf-8')
        self.manifest = self.project / 'heresia-plugin.toml'
        self.write_manifest()
        self.out = self.root / 'out'
        self.run = self.enterContext(patch.object(PACKAGER.subprocess, 'run'))

    def write_manifest(self, *, plugin_id='fixture-guest', module='fixture_guest.wasm'):
        self.manifest.write_text(
            f'id = {json.dumps(plugin_id)}\n[service]\nkind = "wasm"\nfile = {json.dumps(module)}\n',
            encoding='utf-8',
        )

    def cargo_emits(self, filename, *, contents=b'\x00asm\x01\x00\x00\x00'):
        artifact = self.root / 'build' / filename
        artifact.parent.mkdir(exist_ok=True)
        artifact.write_bytes(contents)
        self.run.return_value = subprocess.CompletedProcess([], 0, stdout=json.dumps({
            'reason': 'compiler-artifact', 'manifest_path': str(self.cargo), 'filenames': [str(artifact)],
        }) + '\n')
        return artifact

    def test_stages_the_manifest_artifact_and_notices(self):
        artifact = self.cargo_emits('fixture_guest.wasm')
        package = PACKAGER.package_plugin(self.project, self.out)
        command, = self.run.call_args.args
        self.assertEqual(command[:5], ['cargo', 'build', '--release', '--target', 'wasm32-unknown-unknown'])
        self.assertIn('--locked', command)
        self.assertEqual(self.run.call_args.kwargs['cwd'], self.project)
        self.assertTrue(self.run.call_args.kwargs['check'])
        self.assertEqual(package, self.out / 'fixture-guest')
        sources = (self.manifest, artifact, self.project / 'LICENSE', self.project / 'NOTICE')
        self.assertEqual({entry.name for entry in package.iterdir()}, {source.name for source in sources})
        for source in sources:
            self.assertEqual((package / source.name).read_bytes(), source.read_bytes())

    def test_guest_test_failure_never_builds_or_stages_a_submission(self):
        (self.project / 'Cargo.lock').touch()
        self.manifest.write_text('version = "0.1.0"\n' + self.manifest.read_text())

        def fail_tests(command, **kwargs):
            if command[1] == 'nextest':
                raise subprocess.CalledProcessError(100, command)
            if command[1] == 'build':
                self.fail('guest was built after a failed test')
            return subprocess.CompletedProcess(command, 0)

        self.run.side_effect = fail_tests
        with self.assertRaises(subprocess.CalledProcessError) as failed:
            PACKAGER.package_plugin(self.project, self.out, check=True)
        self.assertEqual(failed.exception.returncode, 100)
        self.assertFalse(self.out.exists())

    def test_rejects_a_different_directory_id_before_building(self):
        self.write_manifest(plugin_id='another-guest')
        with self.assertRaisesRegex(ValueError, 'directory name'):
            PACKAGER.package_plugin(self.project, self.out)
        self.run.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_rejects_an_artifact_name_mismatch_and_ignores_stale_outputs(self):
        self.cargo_emits('unrelated.wasm')
        (self.root / 'build' / 'fixture_guest.wasm').write_bytes(b'old artifact')
        with self.assertRaisesRegex(ValueError, r'Cargo did not build.*fixture_guest\.wasm'):
            PACKAGER.package_plugin(self.project, self.out)
        self.assertFalse(self.out.exists())

    def test_rejects_a_service_file_that_is_not_a_basename(self):
        self.write_manifest(module='../fixture_guest.wasm')
        with self.assertRaisesRegex(ValueError, 'WASM filename'):
            PACKAGER.package_plugin(self.project, self.out)
        self.run.assert_not_called()

    def test_failed_build_leaves_the_existing_package_untouched(self):
        self.cargo_emits('fixture_guest.wasm')
        package = PACKAGER.package_plugin(self.project, self.out)
        installed = {entry.name: entry.read_bytes() for entry in package.iterdir()}
        self.run.side_effect = subprocess.CalledProcessError(7, ['cargo'])
        with self.assertRaises(subprocess.CalledProcessError):
            PACKAGER.package_plugin(self.project, self.out)
        self.assertEqual({entry.name: entry.read_bytes() for entry in package.iterdir()}, installed)


if __name__ == '__main__':
    unittest.main()
