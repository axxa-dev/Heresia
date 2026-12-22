#!/usr/bin/env python3
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name('dev.py').resolve()
PROGRAMS = ('heresia', 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host',
            'heresia-native-host', 'heresia-diag', 'heresia-store-fetch')
ICON_SOURCE = SCRIPT.parents[1] / 'assets/icon/heresia-cu-fundal-dark-preview.svg'
ICON = 'heresia.svg'
APPLICATION_ID = 'io.github.DarkPhilosophy.Heresia'
ARTIFACTS = (*PROGRAMS, ICON)


@unittest.skipUnless(sys.platform == 'linux' and shutil.which('readelf'), 'requires Linux ELF tools')
class DevelopmentDeploy(unittest.TestCase):
    def setUp(self):
        self.sandbox = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(self.sandbox).resolve(strict=True)
        self.home = self.root / 'home'
        self.home.mkdir()
        self.stage = self.root / 'stage'
        self.stage.mkdir()
        for name in PROGRAMS:
            shutil.copy2(shutil.which('true'), self.stage / name)
        shutil.copyfile(ICON_SOURCE, self.stage / ICON)
        self.env = dict(os.environ, HOME=str(self.home))
        self.env.pop('XDG_DATA_HOME', None)
        self.entry = self.home / '.local/bin/heresia'
        self.desktop = self.home / '.local/share/applications' / f'{APPLICATION_ID}.desktop'
        self.legacy_desktop = self.desktop.with_name('heresia.desktop')
        self.icon = self.home / '.local/share/icons/hicolor/scalable/apps' / f'{APPLICATION_ID}.svg'
        self.store = self.home / '.local/lib/heresia'

    def installed(self):
        return {name: (self.icon if name == ICON else self.store / name).read_bytes() for name in ARTIFACTS}

    def run_dev(self, *arguments):
        return subprocess.run([sys.executable, SCRIPT, 'deploy', *arguments, '--stage', self.stage],
                              cwd=self.root, env=self.env, text=True, capture_output=True, timeout=10)

    def stage_revision(self):
        hashes = ''.join(hashlib.sha256((self.stage / name).read_bytes()).hexdigest() for name in ARTIFACTS)
        return hashlib.sha256(hashes.encode('ascii')).hexdigest()

    def test_missing_staged_icon_refuses_to_replace_the_installation(self):
        first = self.run_dev('msi')
        self.assertEqual(first.returncode, 0, first.stderr)
        before = self.installed()
        (self.stage / ICON).unlink()
        with (self.stage / 'heresia-ui').open('ab') as binary:
            binary.write(b'changed build')
        result = self.run_dev('msi')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('staged desktop icon missing or invalid', result.stderr)
        self.assertEqual(self.installed(), before)

    def test_programs_live_in_the_user_lib_directory_and_the_icon_in_the_icon_theme(self):
        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.entry.resolve(strict=True), self.store / 'heresia')
        self.assertEqual(sorted(path.name for path in self.store.iterdir()), sorted(PROGRAMS))
        icon = self.icon
        self.assertIn(f'Icon={APPLICATION_ID}\n'.encode(), self.desktop.read_bytes())
        self.assertFalse(icon.is_symlink())
        self.assertEqual(icon.read_bytes(), (self.stage / ICON).read_bytes())
        self.assertEqual(icon.stat().st_mode & 0o777, 0o644)

    def test_changed_icon_replaces_the_installed_icon_in_place(self):
        first = self.run_dev('msi')
        self.assertEqual(first.returncode, 0, first.stderr)
        with (self.stage / ICON).open('ab') as icon:
            icon.write(b'<!-- second build -->\n')
        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.icon.is_symlink())
        self.assertEqual(self.icon.read_bytes(), (self.stage / ICON).read_bytes())
        self.assertEqual(self.installed(), {name: (self.stage / name).read_bytes() for name in ARTIFACTS})

    def test_upgrades_the_pre_store_launcher_without_dropping_preferences(self):
        self.assertEqual(self.run_dev('msi').returncode, 0)
        menu = self.desktop.read_bytes() + b'NoDisplay=true\n'
        previous = menu.replace(b' %u\nMimeType=x-scheme-handler/heresia;\n', b'\n')
        self.assertNotEqual(menu, previous)
        self.desktop.write_bytes(previous)
        self.assertEqual(self.run_dev('msi').returncode, 0)
        self.assertEqual(self.desktop.read_bytes(), menu)

    def test_icon_update_preserves_the_same_launchers_menu_preferences(self):
        initial = self.run_dev('msi')
        self.assertEqual(initial.returncode, 0, initial.stderr)
        custom = self.desktop.read_bytes() + (
            'Name[en_US.UTF-8]=My launcher\nComment[en]=Name\u2028Description\n'
            'Hidden=false\nNoDisplay=false\nPrefersNonDefaultGPU=true\n'
        ).encode('utf-8')
        self.desktop.write_bytes(custom)
        with (self.stage / ICON).open('ab') as icon:
            icon.write(b'<!-- revised artwork -->\n')
        updated = self.run_dev('msi')
        self.assertEqual(updated.returncode, 0, updated.stderr)
        self.assertEqual(self.desktop.read_bytes(), custom)
        self.assertEqual(self.icon.read_bytes(), (self.stage / ICON).read_bytes())
        before = self.installed()
        self.desktop.write_bytes(custom + b'Exec=/bin/false\n')
        with (self.stage / ICON).open('ab') as icon:
            icon.write(b'<!-- must not install -->\n')
        refused = self.run_dev('msi')
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn('existing desktop entry is not managed', refused.stderr)
        self.assertEqual(self.installed(), before)

    def test_upgrades_an_exact_legacy_icon_entry(self):
        self.legacy_desktop.parent.mkdir(parents=True)
        self.legacy_desktop.write_text(
            '[Desktop Entry]\nType=Application\nName=Heresia\n'
            'Comment=Monitor processes and system resources\n'
            f'Exec="{self.entry}"\nIcon=utilities-system-monitor\n'
            'Terminal=false\nCategories=System;Monitor;\n'
        )
        check = self.run_dev('msi', '--check')
        self.assertEqual(check.returncode, 0, check.stderr)
        self.assertIn(b'Icon=utilities-system-monitor\n', self.legacy_desktop.read_bytes())
        self.assertFalse(self.icon.exists())
        deploy = self.run_dev('msi')
        self.assertEqual(deploy.returncode, 0, deploy.stderr)
        self.assertFalse(self.legacy_desktop.exists())
        self.assertIn(f'Icon={APPLICATION_ID}\n'.encode(), self.desktop.read_bytes())
        self.assertEqual(self.icon.read_bytes(), ICON_SOURCE.read_bytes())

    def test_reinstall_migrates_the_deployed_desktop_id_and_does_not_leave_a_duplicate(self):
        self.legacy_desktop.parent.mkdir(parents=True)
        self.legacy_desktop.write_text(
            '[Desktop Entry]\nType=Application\nName=Heresia\n'
            'Comment=Monitor processes and system resources\n'
            f'Exec="{self.entry}"\nIcon=heresia\nTerminal=false\n'
            f'StartupNotify=true\nStartupWMClass={APPLICATION_ID}\nCategories=System;Monitor;\n'
        )
        legacy_icon = self.icon.with_name(ICON)
        legacy_icon.parent.mkdir(parents=True)
        shutil.copyfile(ICON_SOURCE, legacy_icon)
        check = self.run_dev('msi', '--check')
        self.assertEqual(check.returncode, 0, check.stderr)
        self.assertFalse(self.desktop.exists())
        self.assertTrue(self.legacy_desktop.exists())
        self.assertTrue(legacy_icon.exists())
        deploy = self.run_dev('msi')
        self.assertEqual(deploy.returncode, 0, deploy.stderr)
        self.assertEqual([path for path in self.desktop.parent.iterdir() if path.suffix == '.desktop'], [self.desktop])
        self.assertFalse(legacy_icon.exists())
        self.assertEqual(self.icon.read_bytes(), ICON_SOURCE.read_bytes())
        installed = self.desktop.read_bytes()
        self.assertIn(f'StartupWMClass={APPLICATION_ID}\n'.encode(), installed)
        self.assertIn(b'StartupNotify=true\n', installed)
        again = self.run_dev('msi')
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertEqual(self.desktop.read_bytes(), installed)

    def test_refuses_to_replace_an_icon_link_someone_else_made(self):
        theirs = self.root / 'theirs.svg'
        theirs.write_bytes(b'custom icon\n')
        self.icon.parent.mkdir(parents=True)
        self.icon.symlink_to(theirs)
        result = self.run_dev('msi')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('existing desktop icon is not managed', result.stderr)
        self.assertEqual(self.icon.readlink(), theirs)
        self.assertFalse(self.entry.exists())
        self.assertFalse(self.desktop.exists())

    def test_check_only_checks_without_creating_user_installation(self):
        result = self.run_dev('msi', '--check')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.home / '.local').exists())

    def test_deploy_without_a_stage_builds_and_installs_release_artifacts(self):
        scripts = self.root / 'scripts'
        scripts.mkdir()
        script = scripts / 'dev.py'
        shutil.copy2(SCRIPT, script)
        shutil.copy2(SCRIPT.with_name('install-linux-user.py'), scripts)
        shutil.copy2(SCRIPT.with_name('release_paths.py'), scripts)
        asset = self.root / ICON_SOURCE.relative_to(SCRIPT.parents[1])
        asset.parent.mkdir(parents=True)
        shutil.copyfile(ICON_SOURCE, asset)
        tools = self.root / 'tools'
        tools.mkdir()
        zsh = tools / 'zsh'
        zsh.write_text(
            '#!/usr/bin/env python3\n'
            'from pathlib import Path\n'
            'import shutil, sys\n'
            'args = sys.argv[1:]\n'
            'release = "--release" in args\n'
            'dest = Path(args[args.index("--target-dir") + 1]) / ("release" if release else "debug")\n'
            'dest.mkdir(parents=True)\n'
            f'for name in {PROGRAMS!r}:\n'
            '    shutil.copy2(shutil.which("true" if release else "false"), dest / name)\n'
        )
        zsh.chmod(0o755)
        env = dict(self.env, PATH=os.pathsep.join((str(tools), self.env['PATH'])))
        result = subprocess.run([sys.executable, script, 'deploy', 'msi'],
                                cwd=self.root, env=env, capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        bundle = self.entry.resolve(strict=True).parent
        for name in PROGRAMS:
            self.assertEqual(subprocess.run([bundle / name], check=False).returncode, 0, name)
        self.assertEqual(self.icon.read_bytes(), ICON_SOURCE.read_bytes())

    def test_deploy_replaces_the_programs_in_place_without_bundle_folders(self):
        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        first = self.entry.resolve(strict=True)
        self.assertEqual(first, self.store / 'heresia')
        self.assertFalse((self.home / '.local/opt').exists())
        self.assertEqual(self.installed(), {name: (self.stage / name).read_bytes() for name in ARTIFACTS})
        self.assertEqual(subprocess.run([self.entry], check=False).returncode, 0)
        self.assertTrue(self.desktop.is_file())
        desktop = self.desktop.read_bytes()
        self.assertIn(f'Exec="{self.entry}" %u\n'.encode(), desktop)
        helper = self.stage / 'heresia-wasm-host'
        with helper.open('ab') as output:
            output.write(b'version 2')
        # A running program keeps the file it opened: the old inode stays readable through an open handle.
        with (self.store / helper.name).open('rb') as running:
            result = self.run_dev('msi')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertNotIn(b'version 2', running.read())
        self.assertEqual(self.entry.resolve(strict=True), first)
        self.assertEqual(self.installed(), {name: (self.stage / name).read_bytes() for name in ARTIFACTS})
        self.assertEqual(sorted(path.name for path in self.store.iterdir()), sorted(PROGRAMS))
        self.assertEqual(self.desktop.read_bytes(), desktop)

    def test_missing_helper_refuses_deployment_before_replacing_anything(self):
        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        before = self.installed()
        (self.stage / 'heresia-native-host').unlink()
        with (self.stage / 'heresia').open('ab') as binary:
            binary.write(b'changed build')
        result = self.run_dev('msi')
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.installed(), before)
        self.assertTrue(self.desktop.is_file())

    def test_missing_ui_refuses_deployment_before_replacing_anything(self):
        first = self.run_dev('msi')
        self.assertEqual(first.returncode, 0, first.stderr)
        before = self.installed()
        (self.stage / 'heresia-ui').unlink()
        result = self.run_dev('msi')
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.installed(), before)

    def test_upgrades_a_legacy_managed_launcher_and_allows_rollback(self):
        binary = self.stage / 'heresia'
        digest = hashlib.sha256(binary.read_bytes()).hexdigest()
        previous = self.home / '.local/opt/heresia' / digest / binary.name
        previous.parent.mkdir(parents=True)
        shutil.copy2(binary, previous)
        self.entry.parent.mkdir(parents=True)
        self.entry.symlink_to(previous)
        new_store = self.home / '.local/lib/heresia'
        check = self.run_dev('msi', '--check')
        self.assertEqual(check.returncode, 0, check.stderr)
        self.assertEqual(self.entry.resolve(strict=True), previous)
        self.assertFalse(new_store.exists())
        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        current = self.entry.resolve(strict=True)
        self.assertEqual(current, new_store / 'heresia')
        self.assertEqual(previous.read_bytes(), binary.read_bytes())
        self.assertTrue((current.parent / 'heresia-native-host').is_file())

        # Restore the original symlink target, as a user can after a deploy.
        rollback = self.entry.with_name('.rollback')
        rollback.symlink_to(previous)
        rollback.replace(self.entry)
        self.assertEqual(self.entry.resolve(strict=True), previous)
        self.assertEqual(subprocess.run([self.entry], check=False).returncode, 0)

    def test_moves_revision_folder_installs_to_the_flat_directory_and_removes_them(self):
        revision = self.stage_revision()
        full = self.store / revision
        short = self.store / revision[:12]
        shutil.copytree(self.stage, full)
        shutil.copytree(self.stage, short)
        self.entry.parent.mkdir(parents=True)
        self.entry.symlink_to(short / 'heresia')
        self.icon.parent.mkdir(parents=True)
        self.icon.symlink_to(short / ICON)
        check = self.run_dev('msi', '--check')
        self.assertEqual(check.returncode, 0, check.stderr)
        self.assertEqual(self.entry.resolve(strict=True), short / 'heresia')

        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.entry.resolve(strict=True), self.store / 'heresia')
        self.assertEqual(self.icon.read_bytes(), ICON_SOURCE.read_bytes())
        self.assertFalse(full.exists())
        self.assertFalse(short.exists())
        self.assertEqual(sorted(path.name for path in self.store.iterdir()), sorted(PROGRAMS))

    def test_launcher_left_dangling_by_a_removed_revision_folder_is_upgraded(self):
        removed = self.store / ('0' * 12)
        self.entry.parent.mkdir(parents=True)
        self.entry.symlink_to(removed / 'heresia')
        self.icon.parent.mkdir(parents=True)
        self.icon.symlink_to(removed / ICON)
        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.entry.resolve(strict=True), self.store / 'heresia')
        self.assertEqual(self.icon.read_bytes(), ICON_SOURCE.read_bytes())

    def test_revision_folder_with_foreign_files_is_kept(self):
        kept = self.store / ('a' * 12)
        kept.mkdir(parents=True)
        (kept / 'notes.txt').write_text('mine')
        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((kept / 'notes.txt').read_text(), 'mine')

    def test_refuses_an_installed_program_that_is_a_symlink(self):
        first = self.run_dev('msi')
        self.assertEqual(first.returncode, 0, first.stderr)
        before = (self.store / 'heresia-ui').read_bytes()
        elsewhere = self.root / 'elsewhere'
        elsewhere.write_bytes(before)
        (self.store / 'heresia-ui').unlink()
        (self.store / 'heresia-ui').symlink_to(elsewhere)
        with (self.stage / 'heresia-ui').open('ab') as payload:
            payload.write(b'changed build')
        result = self.run_dev('msi')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('existing installation is not managed', result.stderr)
        self.assertEqual(elsewhere.read_bytes(), before)

    def test_refuses_to_replace_unmanaged_application(self):
        self.entry.parent.mkdir(parents=True)
        self.entry.write_text('existing user file')
        result = self.run_dev('msi')
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.entry.read_text(), 'existing user file')
        self.assertFalse(self.desktop.exists())

    def test_desktop_entry_honors_absolute_xdg_data_home_and_check_is_read_only(self):
        data = self.root / 'custom applications data'
        self.env['XDG_DATA_HOME'] = str(data)
        check = self.run_dev('msi', '--check')
        self.assertEqual(check.returncode, 0, check.stderr)
        self.assertFalse(data.exists())
        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((data / 'applications' / self.desktop.name).is_file())
        self.assertEqual((data / 'icons/hicolor/scalable/apps' / self.icon.name).read_bytes(),
                         ICON_SOURCE.read_bytes())
        self.assertFalse(self.desktop.exists())

    def test_relative_xdg_data_home_uses_default_desktop_entry_location(self):
        self.env['XDG_DATA_HOME'] = 'relative-data'
        result = self.run_dev('msi')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.desktop.is_file())
        self.assertEqual(self.icon.read_bytes(), ICON_SOURCE.read_bytes())
        self.assertFalse((self.root / 'relative-data').exists())

    @unittest.skipUnless(shutil.which('gio'), 'requires GIO desktop launch')
    def test_gio_accepts_desktop_entry_for_home_with_percent_and_spaces(self):
        home = self.root / 'home with $ and %'
        self.home.rename(home)
        self.env.update(HOME=str(home), XDG_RUNTIME_DIR=str(home), DBUS_SESSION_BUS_ADDRESS='')
        deploy = self.run_dev('msi')
        self.assertEqual(deploy.returncode, 0, deploy.stderr)
        entry = home / '.local/share/applications' / self.desktop.name
        launch = subprocess.run(['gio', 'launch', entry], env=self.env,
                                text=True, capture_output=True, timeout=5)
        self.assertEqual(launch.returncode, 0, launch.stderr)

    def test_refuses_to_replace_unmanaged_desktop_entry_before_switching_launcher(self):
        self.desktop.parent.mkdir(parents=True)
        existing = '[Desktop Entry]\nType=Application\nName=Custom\nExec=/usr/bin/true\n'
        self.desktop.write_text(existing, encoding='utf-8')
        for arguments in [('msi', '--check'), ('msi',)]:
            with self.subTest(arguments=arguments):
                result = self.run_dev(*arguments)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('existing desktop entry is not managed', result.stderr)
                self.assertEqual(self.desktop.read_text(encoding='utf-8'), existing)
                self.assertFalse(self.entry.exists())

    def test_refuses_to_retire_a_custom_legacy_desktop_entry(self):
        self.legacy_desktop.parent.mkdir(parents=True)
        custom = '[Desktop Entry]\nType=Application\nName=Custom\nExec=/usr/bin/true\n'
        self.legacy_desktop.write_text(custom)
        result = self.run_dev('msi')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('existing desktop entry is not managed', result.stderr)
        self.assertEqual(self.legacy_desktop.read_text(), custom)
        self.assertFalse(self.desktop.exists())
        self.assertFalse(self.entry.exists())

    def test_all_targets_are_checked_before_installing_on_the_first(self):
        tools = self.root / 'tools'
        tools.mkdir()
        ssh = tools / 'ssh'
        ssh.write_text('#!/bin/sh\nexit 255\n')
        ssh.chmod(0o755)
        self.env['PATH'] = os.pathsep.join((str(tools), self.env['PATH']))
        result = self.run_dev('msi', 'hp')
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.entry.exists())
        self.assertFalse(self.desktop.exists())

    def test_hp_uses_same_verified_installer_over_stdin(self):
        tools = self.root / 'tools'
        tools.mkdir()
        ssh = tools / 'ssh'
        ssh.write_text('#!/bin/sh\n[ "$5" = hp ] || exit 8\nexec /bin/sh -c "$6"\n')
        ssh.chmod(0o755)
        self.env['PATH'] = os.pathsep.join((str(tools), self.env['PATH']))
        result = self.run_dev('hp')
        self.assertEqual(result.returncode, 0, result.stderr)
        current = self.entry.resolve(strict=True).parent
        self.assertEqual(current, self.store)
        for name in PROGRAMS:
            self.assertEqual((current / name).read_bytes(), (self.stage / name).read_bytes())
        self.assertTrue(self.desktop.is_file())
        self.assertFalse(self.icon.is_symlink())
        self.assertEqual(self.icon.read_bytes(), (self.stage / ICON).read_bytes())

    def test_desktop_out_refuses_an_existing_stage_before_building(self):
        result = subprocess.run(
            [sys.executable, SCRIPT, 'desktop', '--out', self.stage],
            cwd=self.root, env={**self.env, 'PATH': ''}, text=True, capture_output=True, timeout=10,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('choose a new desktop stage directory', result.stderr)
        self.assertEqual((self.stage / ICON).read_bytes(), ICON_SOURCE.read_bytes())


if __name__ == '__main__':
    unittest.main()
