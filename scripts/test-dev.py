#!/usr/bin/env python3
"""./dev.sh: what it stages, and that dev.toml puts it where the launcher finds it. The build, the desktop and the home are
stand-ins; how a deployment behaves is tried where scripts/devices.py comes from."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name('dev.py').resolve()
ROOT = SCRIPT.parents[1]
PROGRAMS = ('heresia', 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host',
            'heresia-native-host', 'heresia-diag', 'heresia-store-fetch')
ICON_SOURCE = 'assets/icon/heresia.svg'
ENTRY = 'dev.axxa.Heresia.desktop'
# What the login shell of the build does here: an optimized build is `true`, another one `false`.
SHELL = f"""#!/usr/bin/env python3
import os, shutil, sys
from pathlib import Path
args = sys.argv[1:]
built = Path(args[args.index('--target-dir') + 1]) / ('release' if '--release' in args else 'debug')
built.mkdir(parents=True, exist_ok=True)
for name in {PROGRAMS!r}:
    if name != os.environ.get('MISSING'):
        shutil.copy2(shutil.which('true' if '--release' in args else 'false'), built / name)
"""


@unittest.skipUnless(sys.platform == 'linux' and os.uname().machine == 'x86_64', 'stages Linux x86-64 programs')
class Development(unittest.TestCase):
    def setUp(self):
        self.work = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve(strict=True)
        self.home, self.project, tools = self.work / 'home', self.work / 'project', self.work / 'tools'
        for folder in (self.home, tools):
            folder.mkdir()
        for path in ('dev.toml', 'scripts/dev.py', 'scripts/devices.py', 'scripts/release_paths.py', ICON_SOURCE, f'packaging/linux/{ENTRY}'):
            (self.project / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / path, self.project / path)
        # Nobody is signed in at this desktop: nothing is started, and no program of the person's is looked at.
        units = '#!/bin/sh\ncase "$*" in *LoadState*) echo not-found ;; *) exit 1 ;; esac\n'
        for name, text in (('zsh', SHELL), ('systemctl', units), ('pgrep', '#!/bin/sh\nexit 1\n')):
            (tools / name).write_text(text)
            (tools / name).chmod(0o755)
        self.environment = dict(os.environ, HOME=str(self.home), PATH=f'{tools}{os.pathsep}{os.environ["PATH"]}')

    def dev(self, *arguments, code=0, **environment):
        result = subprocess.run([sys.executable, '-B', self.project / 'scripts/dev.py', *arguments], cwd=self.work,
                                env=self.environment | environment, text=True, capture_output=True, timeout=60)
        self.assertEqual(result.returncode, code, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def test_a_stage_is_whole_or_not_there(self):
        stage = self.work / 'new/stage'
        self.assertIn('heresia-diag is not there after the build', self.dev('desktop', '--out', stage, code=1, MISSING='heresia-diag'))
        self.assertFalse(stage.parent.exists())
        self.dev('desktop', '--out', stage)
        self.assertEqual(sorted(path.name for path in stage.iterdir()), sorted([*PROGRAMS, 'heresia.svg']))
        self.assertEqual([path.name for path in stage.parent.iterdir()], ['stage'])
        self.assertEqual(subprocess.run([stage / 'heresia']).returncode, 0, 'it is the optimized build')
        self.assertIn('choose a new desktop stage directory', self.dev('desktop', '--out', stage, code=1, PATH=''))

    def test_a_deployment_builds_and_puts_it_where_the_launcher_finds_it(self):
        self.assertIn('nothing was touched', self.dev('deploy', 'local', '--dry-run'))
        self.assertEqual(list((self.home / '.local').iterdir()), [])
        said = self.dev('deploy', 'local')
        self.assertIn('9 files installed and verified', said)
        self.assertIn('nobody is signed in at its desktop', said)
        local = self.home / '.local'
        self.assertEqual(sorted(path.name for path in (local / 'lib/heresia').iterdir()), sorted(PROGRAMS))
        self.assertEqual((local / 'bin/heresia').resolve(), local / 'lib/heresia/heresia')
        self.assertEqual(subprocess.run([local / 'bin/heresia']).returncode, 0)
        self.assertEqual((local / 'share/applications' / ENTRY).read_bytes(), (ROOT / 'packaging/linux' / ENTRY).read_bytes())
        icon = local / 'share/icons/hicolor/scalable/apps/dev.axxa.Heresia.svg'
        self.assertEqual(icon.read_bytes(), (ROOT / ICON_SOURCE).read_bytes())
        self.assertIn('already up to date', self.dev('deploy', 'local'))


if __name__ == '__main__':
    unittest.main()
