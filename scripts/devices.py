"""Build a project once, then put it on the chosen computers and phones, or its website on Cloudflare.

The same file in every project: dev.toml says what the project is, and targets.toml where things go. Change it in site-kit and
run `bun kit.js update`. Over SSH this file sends itself, so a computer needs only Python 3.11 and systemd.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import fcntl
import hashlib
import importlib.util
import json
import mmap
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib


class Failure(Exception):
    pass


def require(ok, message):
    if not ok:
        raise Failure(message)


def digest(path):
    with open(path, 'rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


# ---------- on the computer that gets it: python3 -c <START> <length of this file> --install <length of spec>, and on its
# standard input this file, the spec and an archive ----------

# Asked of the desktop's own library, as a menu that leaves an entry out tells nobody. It ends with 3 where there is none.
MENU = """
import os, sys
# Where things are is a question of files. With a display it would wait for a desktop that hangs.
for display in ('WAYLAND_DISPLAY', 'DISPLAY'):
    os.environ.pop(display, None)
try:
    import gi
    gi.require_version('Gtk', '4.0')
    from gi.repository import Gio, Gtk
except (ImportError, ValueError):
    sys.exit(3)
known, theme = {entry.get_id(): entry for entry in Gio.AppInfo.get_all()}, Gtk.IconTheme()
for name in sys.argv[1:]:
    icon = known[name].get_icon() if name in known else None
    if name not in known:
        print(name, 'is not in the menu')
    elif not isinstance(icon, Gio.ThemedIcon) or not any(map(theme.has_icon, icon.get_names())):
        print(name, 'has no icon in the menu')
"""


class Installer:
    """`spec`: name, unit, files [[place, digest, is a program]], links, menu entries, the folder of the programs, and window,
    services, start, keep, ready, help, alone. A place is one in ~/.local, or one in the tree of the project's own `installer`,
    which has a command to go `back`."""

    def __init__(self, spec):
        self.spec = spec
        self.home = Path.home()
        self.local = self.home / '.local'
        self.files = [self.local / place for place, _, _ in spec['files']]
        self.expected = [value for _, value, _ in spec['files']]
        self.links = [(self.local / place, self.local / target) for place, target in spec['links'].items()]
        self.unit = spec['unit']
        programs = self.local / spec['folder']
        self.window = programs / spec['window'] if spec['window'] else None
        self.services = [programs / name for name in spec['services']]
        self.kept = [*self.services, *([self.window] if self.window else [])]

    @staticmethod
    def run(*args, check=True, **more):
        return subprocess.run([str(arg) for arg in args], capture_output=True, text=True, **{'timeout': 30, 'check': check, **more})

    def processes(self, program):
        """Those that run the installed program, those that run one it replaced, and those that run another one of its name."""
        now, before, others, place = [], [], [], str(program.resolve())
        for pid in self.run('pgrep', '-u', os.getuid(), '-x', program.name[:15], check=False).stdout.split():
            try:
                runs = os.readlink(f'/proc/{pid}/exe')
            except OSError:
                continue
            if Path(runs.removesuffix(' (deleted)')).name == program.name:
                (now if runs == place else before if runs == place + ' (deleted)' else others).append(int(pid))
        return now, before, others

    def running(self, program):
        now, before, _ = self.processes(program)
        return now + before

    def loaded(self):
        state = self.run('systemctl', '--user', 'show', self.unit, '-p', 'LoadState', '--value').stdout.strip()
        if state == 'not-found':
            return False
        kind = self.run('systemctl', '--user', 'show', self.unit, '-p', 'Transient', '--value').stdout.strip()
        require(state == 'loaded' and kind == 'yes', 'Unmanaged unit')
        return True

    def ready(self):
        """Whether what is installed now runs, and nothing of what was there before."""
        for program in self.kept if self.spec['ready'] else [self.window]:
            now, before, _ = self.processes(program)
            if len(now) != 1 or before:
                return False
        if not self.spec['ready']:
            return True
        scope = {}
        exec(self.spec['ready'], scope)  # the project's own check, from the same sender as this file
        try:
            return bool(scope['ready'](self.local))
        except (OSError, ValueError, KeyError, subprocess.SubprocessError):
            return False

    def start(self):
        # What a window leaves running is in its unit too. Where that has to go on, nothing that ends the window ends it, and
        # its unit may still be there: this one gets a name of its own.
        lasts = ['--property=KillMode=process', '--property=OOMPolicy=continue'] if self.spec['keep'] else []
        unit = self.unit.replace('.service', f'-{time.time_ns()}.service') if self.spec['keep'] else self.unit
        self.run('systemd-run', '--user', '--quiet', '--collect', '--unit=' + unit, '--property=ExitType=cgroup',
                 '--property=Type=exec', *lasts, self.window)
        try:
            time.sleep(2)  # a window that cannot start ends at once, also where its service answers
            deadline = time.monotonic() + 30
            while not self.ready():
                require(time.monotonic() < deadline, 'It did not become ready')
                time.sleep(0.3)
        except BaseException:
            self.run('systemctl', '--user', 'stop', unit, check=False)
            raise

    def stop(self, unit):
        """The unit, and what the person started outside it from the menu. Never a program of the same name from elsewhere."""
        if unit:
            self.run('systemctl', '--user', 'stop', self.unit)
        for program in reversed(self.kept):
            for pid in self.running(program):
                try:
                    os.kill(pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
            deadline = time.monotonic() + 10
            while self.running(program):
                require(time.monotonic() < deadline, f'{program.name} did not stop')
                time.sleep(0.2)

    def clear(self, kind, spared=None):
        """What deployments left: `kind` is empty for a folder one was ended in, or `previous-` for the files one replaced."""
        for old in self.local.glob(f'.{self.spec["name"]}-{kind}*'):
            if old != spared and re.fullmatch(re.escape(f'.{self.spec["name"]}-{kind}') + '[a-z0-9_]{8}', old.name) and not old.is_symlink():
                shutil.rmtree(old)

    def unpack(self, folder):
        """What was sent, whole or not at all: a path in `folder` for each file."""
        staged = []
        with tarfile.open(fileobj=sys.stdin.buffer, mode='r|') as archive:
            for i, member in enumerate(archive):
                require(i < len(self.files) and member.name == str(i) and member.isfile(), 'Unexpected payload')
                place, _, program = self.spec['files'][i]
                path = folder / (place if self.spec['installer'] else f'{i}/{Path(place).name}')
                require(path.resolve().is_relative_to(folder.resolve()), 'Unexpected payload')
                path.parent.mkdir(parents=True, exist_ok=True)
                with os.fdopen(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o755 if program else 0o644), 'wb') as out:
                    shutil.copyfileobj(archive.extractfile(member), out)
                require(digest(path) == self.expected[i], 'Transfer digest mismatch')
                staged.append(path)
        require(len(staged) == len(self.files), 'Incomplete payload')
        return staged

    def stage(self, folder):
        staged = self.unpack(folder)
        for i, path in enumerate(staged):
            if self.spec['files'][i][2]:
                require('not found' not in self.run('ldd', path, check=False).stdout, f'{path.name} misses a runtime library')
            elif path.suffix == '.desktop':
                if shutil.which('desktop-file-validate'):
                    self.run('desktop-file-validate', path)
                # A menu leaves out an entry whose program it does not find, and nobody is told.
                tried = re.search(r'^TryExec=(.*)$', path.read_text(), re.MULTILINE)
                brings = [Path(place).name for place, _, program in self.spec['files'] if program]
                require(not tried or tried[1] in brings or shutil.which(tried[1]),
                        f'{path.name} would not be in the menu: there is no program "{tried[1] if tried else ""}"')
                self.keep_choice(i, path)
        if self.spec['help']:
            command = next(path for path in staged if path.name == self.spec['help'])
            require('Usage:' in self.run(command, '--help').stdout, f'{command.name} does not start')
        return staged

    def keep_choice(self, i, path):
        """Which graphics card a program gets is the person's choice, written in its menu entry. The new entry keeps it."""
        there = self.files[i].read_text() if self.files[i].exists() else ''
        chosen, text = re.search(r'^PrefersNonDefaultGPU=.*\n', there, re.MULTILINE), path.read_text()
        if chosen and 'PrefersNonDefaultGPU=' not in text:
            path.write_text(text.replace('[Desktop Entry]\n', '[Desktop Entry]\n' + chosen[0], 1))
            self.expected[i] = digest(path)

    def tell_the_desktop(self):
        """A desktop finds icons by an index, and goes on with the old one. The menu is last: it asks for the icon then."""
        theme = self.local / 'share/icons/hicolor'
        if theme.exists():
            os.utime(theme)  # what runs looks again, and does not use an index that is older than this
        if (theme / 'icon-theme.cache').exists():
            tool = shutil.which('gtk4-update-icon-cache') or shutil.which('gtk-update-icon-cache')
            if tool:
                self.run(tool, '--force', '--quiet', theme, check=False)
        if shutil.which('update-desktop-database'):
            self.run('update-desktop-database', self.local / 'share/applications', check=False)

    def in_the_menu(self):
        """Asked where a menu runs, with its environment: what this program finds is not always what the desktop finds."""
        if not self.spec['entries'] or not Path('/usr/bin/python3').exists():
            return []
        try:
            asked = self.run('systemd-run', '--user', '--quiet', '--collect', '--pipe', '--wait', '--property=RuntimeMaxSec=25',
                             f'--setenv=HOME={self.home}', '/usr/bin/python3', '-c', MENU, *self.spec['entries'], check=False)
        except subprocess.TimeoutExpired:
            asked = None
        if asked is None or asked.returncode not in (0, 3):
            return ['the desktop did not say whether it is in the menu']  # it hangs or fails: everything is in its place all the same
        require(not asked.stdout.strip(), 'It is installed, but ' + asked.stdout.strip().replace('\n', ', '))
        return [] if asked.returncode else ['in the menu']

    def put_link(self, place, target):
        place.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=place.parent, prefix=f'.{self.spec["name"]}-link-') as folder:
            os.symlink(target, Path(folder, place.name))
            os.replace(Path(folder, place.name), place)

    def by_its_installer(self, folder):
        """The project has an installer of its own, the one other people get too: it is given the tree, and says what it did."""
        self.unpack(folder)
        done = self.run(*self.spec['installer'], *(['--dry-run'] if self.spec['dry'] else []), cwd=folder, timeout=120, check=False)
        require(done.returncode == 0, (done.stderr.strip() or 'its installer failed').rpartition('\n')[2])
        if not self.spec['dry']:
            self.tell_the_desktop()
        return done.stdout.strip()

    def install(self):
        self.local.mkdir(exist_ok=True)
        # One after the other: two deployments at once would mix their files. Until this program ends.
        self.turn = os.open(self.local, os.O_RDONLY)
        fcntl.flock(self.turn, fcntl.LOCK_EX)
        self.clear('')
        desktop = self.run('systemctl', '--user', 'is-active', '--quiet', 'graphical-session.target', check=False).returncode == 0
        with tempfile.TemporaryDirectory(dir=self.local, prefix=f'.{self.spec["name"]}-') as folder:
            runs = [found for program in self.kept for found in self.processes(program)]
            was_open = bool(self.window and self.running(self.window))
            # Where what runs has to go on, a copy from elsewhere is reason enough not to start another one beside it.
            spared = self.spec['keep'] and any(runs)
            wanted = bool(self.window) and desktop and not spared and (self.spec['start'] == 'always' or was_open)
            if self.spec['installer']:
                done = self.by_its_installer(Path(folder))
                if self.spec['dry']:
                    return done
                if wanted:
                    try:
                        self.start()
                    except BaseException:
                        self.run(*self.spec['back'], cwd=self.local, check=False)
                        self.tell_the_desktop()
                        raise
            else:
                done = self.by_files(Path(folder), was_open, wanted)
                if self.spec['dry']:
                    return done
        how = 'running' if wanted else 'what runs goes on with the files it was started from' if spared else \
            'not started: nobody is signed in at its desktop' if not desktop else 'not started, as it was not open'
        return done + ('\n' if self.spec['installer'] else '; ') + '; '.join([*(self.in_the_menu() if desktop else []), *([how] if self.window else [])])

    def remember(self):
        """Writes down what was put where, and takes away what the version before had and this one has not: a renamed menu
        entry would stay in the menu for ever. What was changed since then is somebody's own, and stays."""
        record = self.local / f'state/{self.spec["name"]}-deployed.json'
        now = {place: self.expected[i] for i, (place, _, _) in enumerate(self.spec['files'])}
        try:
            before = json.loads(record.read_text())
        except (OSError, ValueError):
            before = {}
        if before == now:
            return
        for place, value in before.items():
            path = self.local / place
            if place not in now and path.resolve().is_relative_to(self.home.resolve()) and path.is_file() and digest(path) == value:
                path.unlink()
        record.parent.mkdir(exist_ok=True)
        record.write_text(json.dumps(now, indent=0) + '\n')
        self.tell_the_desktop()

    def by_files(self, folder, was_open, wanted):
        for path in self.files:
            require(not path.is_symlink() and path.resolve().is_relative_to(self.home.resolve()), 'Unsafe installation path')
            require(not path.exists() or (path.is_file() and path.stat().st_uid == os.getuid()), 'Unexpected file owner')
        for place, target in self.links:
            require(not os.path.lexists(place) or (place.is_symlink() and place.resolve() == target.resolve()), f'{place.name} is there and leads elsewhere')
        staged = self.stage(folder)
        unit = self.loaded()
        if self.spec['alone']:
            require(not any(self.processes(program)[2] for program in self.kept), 'Another copy of it is running')
        changed = [i for i, path in enumerate(self.files) if not path.exists() or digest(path) != self.expected[i]]
        missing = [link for link in self.links if not link[0].is_symlink()]
        if self.spec['dry']:
            return f'{len(changed)} of {len(self.files)} files would change; nothing was touched'
        if not changed and not missing and (not wanted or self.ready()):
            self.tell_the_desktop()
            self.remember()
            return 'already up to date'
        old = [i for i in changed if self.files[i].exists()]
        backup = Path(tempfile.mkdtemp(dir=self.local, prefix=f'.{self.spec["name"]}-previous-')) if old else None
        for i in old:
            os.link(self.files[i], backup / f'{i}-{self.files[i].name}')
        if not self.spec['keep']:
            self.stop(unit)
        installed = []
        try:
            for i in changed:
                self.files[i].parent.mkdir(parents=True, exist_ok=True)
                os.replace(staged[i], self.files[i])
                installed.append(i)
            require([digest(path) for path in self.files] == self.expected, 'Installed digest mismatch')
            for link in missing:
                self.put_link(*link)
            self.tell_the_desktop()
            if wanted:
                self.start()
        except BaseException:
            for i in installed:
                if i in old:
                    os.replace(backup / f'{i}-{self.files[i].name}', self.files[i])
                elif digest(self.files[i]) == self.expected[i]:
                    self.files[i].unlink()
            for place, _ in missing:
                place.unlink(missing_ok=True)
            if backup:
                shutil.rmtree(backup)  # all of it is back in its place
            self.tell_the_desktop()
            if was_open and not self.spec['keep']:
                self.start()
            raise
        self.remember()
        if backup:
            self.clear('previous-', backup)  # of the versions before, the last one stays
        return f'{len(changed)} files installed and verified' if changed else 'already up to date'


# ---------- on the computer that sends it ----------

START = 'import sys; exec(compile(sys.stdin.buffer.read(int(sys.argv[1])), "dev.py", "exec"))'


def asks_for(path):
    """The processor a program is for, and the newest C library it asks for. None for what is no program of Linux."""
    with open(path, 'rb') as stream:
        head = stream.read(20)
        if head[:4] != b'\x7fELF':
            return None
        with mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as data:
            versions = [(int(major), int(minor)) for major, minor in re.findall(rb'GLIBC_(\d+)\.(\d+)', data)]
    return {62: 'x86_64', 183: 'aarch64'}.get(int.from_bytes(head[18:20], 'little'), 'another processor'), max(versions, default=(0, 0))


class Project:
    def __init__(self, root):
        self.root = root
        self.about = tomllib.loads((root / 'dev.toml').read_text())
        self.name = self.about['name']
        self.source = Path(__file__).read_bytes()  # now: a build can outlast a change of this file
        # Destinations belong to the person, not to the project: its own private list, or the one for all projects.
        lists = [root / 'docs/user/deploy.toml', Path.home() / '.config/dev/targets.toml']
        places = next((tomllib.loads(path.read_text()) for path in lists if path.exists()), {})
        self.desktops = places.get('desktops', {'local': ''}) if 'desktop' in self.about else {}
        self.phones = places.get('phones', {}) if 'phone' in self.about else {}
        self.site = (root / 'wrangler.jsonc').exists() and (root / 'site/kit/deploy.js').exists()

    def capture(self, *args, timeout=120, stdin=None, plain=False):
        """What a command says. Of one that fails, its last line: `plain` where that says it all."""
        result = subprocess.run([str(arg) for arg in args], cwd=self.root, stdin=stdin or subprocess.DEVNULL, capture_output=True, timeout=timeout)
        if result.returncode:
            category = re.search(rb'INSTALL_FAILED_[A-Z_]+', result.stdout + result.stderr)
            why = result.stderr.decode(errors='replace').strip().rpartition('\n')[2]
            raise Failure(category.group().decode() if category else why if plain and why else f'{Path(str(args[0])).name} failed ({result.returncode}): {why}')
        return result.stdout.decode().strip()

    def on(self, target, *command, **more):
        """Runs `command` on a computer of the person's."""
        host = self.desktops[target]
        if host:
            command = ['ssh', '-o', 'BatchMode=yes', '-o', 'ConnectTimeout=6', '-o', 'StrictHostKeyChecking=yes', '--', host, shlex.join(command)]
        return self.capture(*command, **more)

    def look(self, target):
        """The processor of a computer and its C library, or why it cannot be reached."""
        try:
            system, _, library = self.on(target, 'sh', '-c', 'uname -m; getconf GNU_LIBC_VERSION || :', timeout=20).partition('\n')
        except (Failure, OSError, subprocess.SubprocessError) as error:
            return 'its key or yours was refused' if re.search('denied|Host key', str(error)) else 'offline'
        version = re.search(r'(\d+)\.(\d+)', library)
        return system, (int(version[1]), int(version[2])) if version else (0, 0)

    def build(self, targets, devices, scratch, stage):
        """Builds what the targets need. Afterwards `built` is the folder with the programs, or the tree of an installer."""
        if self.desktops.keys() & targets:
            command = self.about['desktop']['build']
            self.built = stage or (scratch / 'built' if '{}' in command else None)
            if not stage:
                subprocess.run([str(self.built) if word == '{}' else word for word in command], cwd=self.root, check=True)
            if not self.built:
                # Where cargo built, not a fixed `target/`: CARGO_TARGET_DIR moves it, and an old binary would be sent.
                about = json.loads(self.capture('cargo', 'metadata', '--format-version', '1', '--no-deps'))
                self.built = Path(about['target_directory']) / 'release'
        if self.phones.keys() & targets:
            Phone(self).build(devices)

    # ----- computers -----

    def sources(self):
        """Every file that is sent: its place there, where it is here, whether it is a program."""
        about = self.about['desktop']
        if 'installer' in about:
            require(all((self.built / word).exists() for word in about['installer'][:1]), f'{self.built} is not a tree with an installer')
            return [(str(path.relative_to(self.built)), path, os.access(path, os.X_OK)) for path in sorted(self.built.rglob('*')) if path.is_file()]
        sources = [(f'{about.get("folder", "bin")}/{name}', self.built / name, True) for name in about['programs']]
        for place, source in about['files'].items():
            source = self.root / source
            if source.is_dir():
                sources += [(f'{place}/{file.relative_to(source)}', file, False) for file in sorted(source.rglob('*')) if file.is_file()]
            else:
                sources.append((place, source, False))
        return sources

    def payload(self, folder, dry, restart):
        """One file with all a computer gets, and what it needs to have for that."""
        about, sources = self.about['desktop'], self.sources()
        ready, entry = about.get('ready'), re.compile(r'share/applications/([^/]+\.desktop)')
        spec = {'name': self.name.lower(), 'unit': about.get('unit', self.name.lower() + '-desktop.service'),
                'files': [[place, digest(source), program] for place, source, program in sources],
                'links': about.get('links', {}), 'installer': about.get('installer'), 'back': about.get('back', ['true']),
                'entries': [found[1] for found in (entry.fullmatch(place) for place, _, _ in sources) if found],
                'folder': about.get('folder', 'bin'), 'window': about.get('window'), 'services': about.get('services', []),
                'help': about.get('help'), 'start': about.get('start', 'if-open'), 'alone': about.get('alone', False),
                'keep': bool(about.get('keep')) and not restart,
                'ready': (self.root / ready).read_text() if ready else None, 'dry': dry}
        spec = json.dumps(spec).encode()
        with open(folder / 'payload', 'wb') as out:
            out.write(self.source + spec)
            with tarfile.open(fileobj=out, mode='w|') as tar:
                for i, (_, source, _) in enumerate(sources):
                    tar.add(source.resolve(), arcname=str(i), recursive=False)
        programs = [needs for needs in (asks_for(source) for _, source, _ in sources) if needs]
        require(len({processor for processor, _ in programs}) == 1, 'The programs are for more than one processor')
        self.needs = programs[0][0], max(library for _, library in programs)
        return folder / 'payload', len(spec)

    def desktop(self, target, there, payload):
        processor, library = self.needs
        require(there[0] == processor, f'the build is for {processor} and this is {there[0]}; nothing was sent')
        require(there[1] >= library, 'the build needs glibc {}.{} and it has {}.{}; nothing was sent'.format(*library, *there[1]))
        path, length = payload
        python = 'python3' if self.desktops[target] else sys.executable
        with open(path, 'rb') as stream:
            return self.on(target, python, '-c', START, str(len(self.source)), '--install', str(length), stdin=stream, timeout=600, plain=True)


class Phone:
    def __init__(self, project):
        self.project, self.about = project, project.about['phone']
        self.package = self.about['package']
        self.apk = project.root / self.about['apk']
        # What only this project does around an installation: before(phone, device, path) and after(phone, device, path, state, changed).
        self.extra = None
        if 'extra' in self.about:
            found = importlib.util.spec_from_file_location('dev_extra', project.root / self.about['extra'])
            self.extra = importlib.util.module_from_spec(found)
            found.loader.exec_module(self.extra)

    require = staticmethod(require)

    def shell(self, device, command, timeout=20):
        return self.project.capture('adb', '-s', device, 'shell', command, timeout=timeout)

    def tool(self, name):
        require(os.environ.get('ANDROID_HOME'), 'Set ANDROID_HOME first')
        return Path(os.environ['ANDROID_HOME']) / 'build-tools' / self.about['build_tools'] / name

    def build(self, devices):
        environment = dict(os.environ)
        # Only what Android compares at installation: a phone refuses a package below the one it holds, so this one is built
        # at least as high as the highest one a selected phone holds. It is not a build number.
        version = max((self.held(next(iter(found.values()))) for found in devices.values() if len(found) == 1), default=0)
        if version and 'version_code' in self.about:
            environment[self.about['version_code']] = str(version)
        self.tool('zipalign')
        subprocess.run(self.about['build'], cwd=self.project.root, check=True, env=environment)
        self.project.capture(self.tool('zipalign'), '-c', '-P', '16', '4', self.apk)
        self.info(self.apk)

    def held(self, device):
        """The version code of the application a phone holds, 0 when it cannot be read (the phone then refuses by itself)."""
        try:
            listed = self.shell(device, 'pm list packages --show-versioncode ' + self.package)
        except (Failure, OSError, subprocess.SubprocessError):
            return 0
        version = re.search(r'^package:' + re.escape(self.package) + r' versionCode:(\d+)$', listed, re.MULTILINE)
        return int(version[1]) if version else 0

    def info(self, path):
        signing = self.project.capture(self.tool('apksigner'), 'verify', '--print-certs', path)
        certs = re.findall(r'Signer #\d+ certificate SHA-256 digest: ([a-fA-F0-9]{64})', signing)
        badging = self.project.capture(self.tool('aapt2'), 'dump', 'badging', path)
        version = re.search(r"package: name='" + re.escape(self.package) + r"' versionCode='(\d+)'", badging)
        require(len(certs) == 1 and version, 'Unexpected APK identity')
        return certs[0], int(version[1])

    def find(self, requested):
        models, found = self.project.phones, {name: {} for name in requested}
        for row in self.project.capture('adb', 'devices', '-l').splitlines()[1:]:
            match = re.fullmatch(r'(.+?)\s+device\s+(.+)', row)
            if not match:
                continue
            transport, details = match.groups()
            for name in requested:
                if not any(field.startswith('model:' + models[name]) for field in details.split()):
                    continue
                try:
                    model, serial, abi, sdk = self.shell(transport, 'getprop ro.product.model; getprop ro.serialno; '
                                                         'getprop ro.product.cpu.abi; getprop ro.build.version.sdk').splitlines()
                    if model.startswith(models[name]) and serial not in ('', 'unknown') and abi == 'arm64-v8a' and int(sdk) >= self.about['min_sdk']:
                        # Prefer direct transports: replacing an application can interrupt its own tunnel.
                        if serial not in found[name] or not transport.startswith('127.'):
                            found[name][serial] = transport
                except (ValueError, Failure, subprocess.TimeoutExpired):
                    continue
        return found

    def installed(self, device):
        """The APK on the person's own side of a phone; a work profile is another side. None where it was never installed."""
        listed = self.shell(device, 'pm list packages --user 0 ' + self.package)
        if 'package:' + self.package not in listed.splitlines():
            return None
        path = self.shell(device, 'pm path --user 0 ' + self.package)
        require(re.fullmatch(r'package:/[^\n]+/base\.apk', path), 'Expected one installed base APK')
        return path.removeprefix('package:')

    def deploy(self, name, candidates, dry):
        require(len(candidates) == 1, 'ambiguous model; not updated')
        serial = next(iter(candidates))
        # A phone without a cable is called something else after it was away for a moment, and a build is long enough for that.
        device = self.find([name])[name].get(serial)
        require(device, 'offline after the build; not updated')
        require(not device.startswith('127.'), 'connect directly over USB or Wireless debugging; not updated')
        capture = self.project.capture
        before = self.installed(device)
        with tempfile.TemporaryDirectory(dir=self.project.root / 'target') as folder:
            expected, changed = digest(self.apk), True
            if before:
                previous = Path(folder) / 'previous.apk'
                capture('adb', '-s', device, 'pull', before, previous)
                signer, version = self.info(previous)
                new_signer, new_version = self.info(self.apk)
                require(signer == new_signer and version <= new_version, 'signer or version conflict; not updated')
                changed = digest(previous) != expected
            if dry:
                would = 'it would be installed, for the first time' if not before else 'it would be updated' if changed else 'already up to date'
                return would + '; nothing was touched'
            # What only this project does concerns the application that is there already.
            state = self.extra.before(self, device, before) if self.extra and before else None
            require(self.shell(device, 'getprop ro.serialno') == serial and self.installed(device) == before, 'Target changed')
            if changed:
                try:
                    # For the person alone: without this it goes into every work profile and private space too.
                    result = capture('adb', '-s', device, 'install', '-r', '--user', '0', self.apk, timeout=180)
                    require('Success' in result, 'Installer did not confirm replacement')
                except subprocess.TimeoutExpired:
                    pass  # The bytes that are installed are checked below; an uncertain installation is not repeated.
            path = self.installed(device)
            require(path, 'It is not there after the installation')
            actual = Path(folder) / 'installed.apk'
            capture('adb', '-s', device, 'pull', path, actual)
            require(digest(actual) == expected, 'Installed APK digest mismatch')
        launch = self.shell(device, f'am start -W --user 0 -n {self.package}/{self.about["activity"]}', timeout=40)
        require('Status: ok' in launch, 'Launcher failed')
        more = self.extra.after(self, device, path, state, changed) if self.extra else None
        require(self.shell(device, f'pidof {self.package}').isdecimal(), 'App did not stay running')
        return 'APK and activity verified' + ('' if before else '; it was not there before') + (f'; {more}' if more else '')


def say(target, text, good=True):
    for line in text.splitlines():
        print(f'{target.upper()}: {line}', file=sys.stdout if good else sys.stderr, flush=True)
    return good


def deploy(project, targets, pool, scratch, args):
    """Whether every target has it. One that is away or fails leaves the others alone."""
    computers, phones = [name for name in targets if name in project.desktops], [name for name in targets if name in project.phones]
    # Who is there is asked first: nothing is built for nobody.
    there = dict(zip(computers, pool.map(project.look, computers)))
    if phones:
        try:
            there |= Phone(project).find(phones)
        except (OSError, Failure, subprocess.SubprocessError):
            pass
    away = [name for name in targets if isinstance(there.get(name), str) or not there.get(name)]
    for name in away:
        say(name, f'{there.get(name) or "offline"}; not updated', False)
    present = [name for name in targets if name not in away]
    if not present:
        return False
    project.build(set(present), {name: there[name] for name in phones if name in present}, scratch, args.stage)
    payload = project.payload(scratch, args.dry_run, args.restart) if set(computers) & set(present) else None

    def one(target):
        try:
            return say(target, project.desktop(target, there[target], payload) if target in computers
                       else Phone(project).deploy(target, there[target], args.dry_run))
        except (Failure, OSError, subprocess.SubprocessError) as error:
            reason = str(error) if isinstance(error, Failure) else type(error).__name__
            return say(target, f'{reason}; deployment incomplete', False)

    return all(list(pool.map(one, present))) and not away


def main(arguments=None):
    project = Project(Path(__file__).resolve().parents[1])
    names = [*project.desktops, *project.phones, *(['site'] if project.site else [])]
    parser = argparse.ArgumentParser(prog='./dev.sh', description=f'Build {project.name}, or build it and put it on the chosen targets. '
                                     'What a person keeps there is never touched, and no permission is granted.')
    parser.add_argument('action', choices=['build', 'deploy'])
    parser.add_argument('targets', choices=names, nargs='+', metavar='target', help=', '.join(names))
    parser.add_argument('--dry-run', action='store_true', help='build, look at the targets and change nothing on them')
    parser.add_argument('--stage', type=Path, metavar='DIR', help='for computers: take what was built from there, and build nothing')
    if project.about.get('desktop', {}).get('keep') is True:
        parser.add_argument('--restart', action='store_true', help='end what runs of it and start the new one; else what runs goes on')
    parser.set_defaults(restart=False)
    args = parser.parse_args(arguments)
    targets = list(dict.fromkeys(args.targets))
    if args.stage:
        require(args.action == 'deploy' and set(targets) <= project.desktops.keys(), '--stage is for a deployment on computers')
        args.stage = args.stage.absolute()
        require(args.stage.is_dir(), f'{args.stage} is not there')
    if 'site' in targets:
        # It goes to Cloudflare, and nothing else is built for it.
        require(targets == ['site'], 'The site goes by itself: ./dev.sh deploy site')
        step = ['scripts/build-site.js'] if args.action == 'build' else ['site/kit/deploy.js', *(['--dry-run'] if args.dry_run else [])]
        return subprocess.run(['bun', *step], cwd=project.root).returncode
    (project.root / 'target').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=project.root / 'target', prefix='deploy-') as scratch, ThreadPoolExecutor(max_workers=8) as pool:
        if args.action == 'deploy':
            return int(not deploy(project, targets, pool, Path(scratch), args))
        project.build(set(targets), {}, Path(scratch), None)
        return 0


def ended(run):
    """The end of the program: what went wrong is one line."""
    try:
        sys.exit(run())
    except Failure as error:
        sys.exit(str(error))
    except (OSError, subprocess.SubprocessError) as error:
        sys.exit(f'{Path(str(error.cmd[0])).name} failed' if isinstance(error, subprocess.SubprocessError) else str(error))


if __name__ == '__main__':
    if '__file__' in globals():
        ended(main)
    else:  # it was sent to this computer
        ended(lambda: print(Installer(json.loads(sys.stdin.buffer.read(int(sys.argv[3])))).install()))
