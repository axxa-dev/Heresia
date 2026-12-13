#!/usr/bin/env python3
"""Run the installer with fake artifact bytes and a disposable HOME."""
import hashlib
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name('install-linux-user.py').resolve()
PROGRAMS = ('heresia', 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host',
            'heresia-native-host', 'heresia-diag', 'heresia-store-fetch')
ICON = 'heresia.svg'
APPLICATION_ID = 'io.github.DarkPhilosophy.Heresia'


def bundle(revision):
    return {
        **{name: f'not executable: {name} ({revision})\n'.encode() for name in PROGRAMS},
        ICON: f'<svg xmlns="http://www.w3.org/2000/svg"><title>{revision}</title></svg>\n'.encode(),
    }


def describe(artifacts):
    pairs = [(hashlib.sha256(contents).hexdigest(), str(len(contents))) for contents in artifacts.values()]
    revision = hashlib.sha256(''.join(digest for digest, _ in pairs).encode('ascii')).hexdigest()
    return revision, [field for pair in pairs for field in pair]


@unittest.skipUnless(sys.platform == 'linux', 'Linux user installer')
class Install(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.home = self.root / 'home with spaces'
        self.home.mkdir()
        self.environment = dict(os.environ, HOME=str(self.home), XDG_DATA_HOME=str(self.root / 'data'))
        self.launcher = self.home / '.local/bin/heresia'
        self.store = self.home / '.local/lib/heresia'
        self.desktop = self.root / 'data/applications' / f'{APPLICATION_ID}.desktop'
        self.icon = self.root / 'data/icons/hicolor/scalable/apps' / f'{APPLICATION_ID}.svg'

    def install(self, artifacts, *, payload=None):
        revision, fields = describe(artifacts)
        arguments = [sys.executable, SCRIPT, 'install', platform.machine(), '', revision, *fields]
        result = subprocess.run(arguments, cwd=self.root, env=self.environment, capture_output=True,
                                input=b''.join(artifacts.values()) if payload is None else payload, timeout=10)
        return result, revision

    def test_fresh_install_puts_the_programs_directly_in_the_lib_directory_with_one_launcher_link(self):
        artifacts = bundle('first')
        result, revision = self.install(artifacts)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, f'VERIFIED {revision}\n'.encode('ascii'))
        directory = self.store
        self.assertTrue(self.launcher.is_symlink())
        self.assertEqual(self.launcher.resolve(strict=True), directory / 'heresia')
        self.assertEqual(list(self.launcher.parent.iterdir()), [self.launcher])
        self.assertEqual({path.name for path in directory.iterdir()}, set(PROGRAMS))
        for name, contents in artifacts.items():
            artifact = self.icon if name == ICON else directory / name
            self.assertFalse(artifact.is_symlink())
            self.assertEqual(artifact.read_bytes(), contents)
            self.assertEqual(artifact.stat().st_mode & 0o777, 0o644 if name == ICON else 0o755)
        self.assertIn(f'Exec="{self.launcher}" %u', self.desktop.read_text(encoding='utf-8').splitlines())

    def test_unmanaged_launcher_is_refused_and_left_unchanged(self):
        self.launcher.parent.mkdir(parents=True)
        self.launcher.write_bytes(b'user-owned launcher\n')
        result, _ = self.install(bundle('first'))
        self.assertEqual(result.returncode, 1)
        self.assertIn(b'existing launcher is not managed', result.stderr)
        self.assertFalse(self.launcher.is_symlink())
        self.assertEqual(self.launcher.read_bytes(), b'user-owned launcher\n')
        self.assertFalse(self.desktop.exists())
        self.assertFalse(self.store.exists())

    def test_payload_digest_mismatch_replaces_nothing(self):
        current = bundle('first')
        original, revision = self.install(current)
        self.assertEqual(original.returncode, 0, original.stderr)
        active = self.launcher.readlink()
        desktop = self.desktop.read_bytes()
        original_icon = self.icon.read_bytes()
        candidate = bundle('second')
        payload = b''.join(candidate.values())
        for position in (0, len(payload) - 1):
            with self.subTest(artifact='icon' if position else 'binary'):
                tampered = payload[:position] + b'!' + payload[position + 1:]
                result, _ = self.install(candidate, payload=tampered)
                self.assertEqual(result.returncode, 1)
                self.assertIn(b'artifact does not match preflight', result.stderr)
                self.assertEqual(self.launcher.readlink(), active)
                self.assertEqual(self.launcher.read_bytes(), current['heresia'])
                self.assertEqual(self.desktop.read_bytes(), desktop)
                self.assertFalse(self.icon.is_symlink())
                self.assertEqual(self.icon.read_bytes(), original_icon)
                self.assertEqual(self.icon.read_bytes(), current[ICON])
                self.assertEqual({path.name for path in self.store.iterdir()}, set(PROGRAMS))
                for name in PROGRAMS:
                    self.assertEqual((self.store / name).read_bytes(), current[name])

    def test_second_install_replaces_files_in_place_and_retires_old_revision_folders(self):
        first = bundle('first')
        legacy = self.store / ('b' * 12)
        legacy.mkdir(parents=True)
        for name, contents in first.items():
            (legacy / name).write_bytes(contents)
        self.launcher.parent.mkdir(parents=True)
        self.launcher.symlink_to(legacy / 'heresia')
        result, _ = self.install(first)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(legacy.exists())
        second = bundle('second')
        result, _ = self.install(second)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.launcher.resolve(strict=True), self.store / 'heresia')
        self.assertEqual({path.name for path in self.store.iterdir()}, set(PROGRAMS))
        for name in PROGRAMS:
            self.assertEqual((self.store / name).read_bytes(), second[name])
        self.assertEqual(self.icon.read_bytes(), second[ICON])

    def test_the_icon_link_of_the_older_layout_becomes_a_plain_file_and_its_target_is_removed(self):
        # The older installer kept the icon beside the programs and linked the theme to it; a dangling link of that
        # kind left the desktop without an icon.
        first = bundle('first')
        result, _ = self.install(first)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.icon.unlink()
        legacy_icon = self.icon.with_name(ICON)
        (self.store / ICON).write_bytes(first[ICON])
        legacy_icon.symlink_to(self.store / ICON)
        second = bundle('second')
        result, _ = self.install(second)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.icon.is_symlink())
        self.assertEqual(self.icon.read_bytes(), second[ICON])
        self.assertFalse(os.path.lexists(legacy_icon))
        self.assertFalse(os.path.lexists(self.store / ICON))

    def test_a_link_someone_else_put_in_place_of_the_icon_is_refused_and_left_unchanged(self):
        elsewhere = self.root / 'theirs.svg'
        elsewhere.write_bytes(b'theirs\n')
        self.icon.parent.mkdir(parents=True)
        self.icon.symlink_to(elsewhere)
        result, _ = self.install(bundle('first'))
        self.assertEqual(result.returncode, 1)
        self.assertIn(b'existing desktop icon is not managed', result.stderr)
        self.assertEqual(self.icon.readlink(), elsewhere)
        self.assertFalse(self.store.exists())


    def test_legacy_links_written_through_the_resolved_home_are_managed(self):
        # Fedora Atomic: /home links to /var/home, and the old installer stored resolved link targets.
        real = self.root / 'var-home'
        self.home.rename(real)
        self.home.symlink_to(real)
        legacy = real / '.local/lib/heresia' / ('c' * 12)
        legacy.mkdir(parents=True)
        self.launcher.parent.mkdir(parents=True)
        self.launcher.symlink_to(legacy / 'heresia')
        self.icon.parent.mkdir(parents=True)
        legacy_icon = self.icon.with_name(ICON)
        legacy_icon.symlink_to(legacy / ICON)
        artifacts = bundle('first')
        result, _ = self.install(artifacts)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.launcher.resolve(strict=True), (real / '.local/lib/heresia/heresia'))
        self.assertEqual(self.icon.read_bytes(), artifacts[ICON])
        self.assertFalse(os.path.lexists(legacy_icon))
        self.assertFalse(legacy.exists())

if __name__ == '__main__':
    unittest.main()
