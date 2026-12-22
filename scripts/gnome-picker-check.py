#!/usr/bin/python3
"""Try the window picker for GNOME (packaging/linux/gnome-shell/) in a GNOME Shell of its own.

The shell runs headless on a private session bus with its own home, runtime directory and settings store, so the
desktop of whoever runs this is neither read nor changed. A plain Wayland dialog (`yad`) is the window; presses and
keys go in through the shell's own remote-desktop interface.

Needs: gnome-shell (a release the piece names in its metadata.json), dbus-run-session, python3-gobject, yad.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PIECES = ROOT / 'packaging/linux/gnome-shell'
NAME = 'io.github.DarkPhilosophy.Heresia.WindowTarget'
PATH = '/io/github/DarkPhilosophy/Heresia/WindowTarget'
DISPLAY = 'heresia-picker-check'
BUTTON_LEFT, BUTTON_RIGHT, KEY_ESCAPE = 0x110, 0x111, 1
TOOLS = ['gnome-shell', 'dbus-run-session', 'yad', 'gsettings']


def piece():
    found = [path for path in PIECES.iterdir() if (path / 'metadata.json').is_file()]
    if len(found) != 1:
        sys.exit(f'expected one piece under {PIECES}, found {len(found)}')
    return found[0]


def outer():
    missing = [tool for tool in TOOLS if not shutil.which(tool)]
    if missing:
        sys.exit('INCONCLUSIVE: missing ' + ', '.join(missing))
    source = piece()
    with tempfile.TemporaryDirectory(prefix='heresia-picker-') as scope:
        scope = Path(scope)
        for directory in ['home', 'runtime']:
            (scope / directory).mkdir(mode=0o700)
        shutil.copytree(source, scope / 'home/.local/share/gnome-shell/extensions' / source.name)
        environment = {
            'HOME': str(scope / 'home'), 'XDG_RUNTIME_DIR': str(scope / 'runtime'), 'PATH': '/usr/bin:/bin',
            'LANG': 'C.UTF-8', 'XDG_SESSION_TYPE': 'wayland', 'XDG_CURRENT_DESKTOP': 'GNOME',
            # A key file under the private home: the desktop's own settings are out of reach.
            'GSETTINGS_BACKEND': 'keyfile',
        }
        done = subprocess.run(
            ['dbus-run-session', '--', sys.executable, __file__, '--inner', str(scope), source.name],
            env=environment, capture_output=True, text=True, timeout=180)
        sys.stdout.write(done.stdout)
        if done.returncode:
            sys.stderr.write(done.stderr[-3000:])
            log = scope / 'shell.log'
            if log.exists():
                sys.stderr.write('\nshell log:\n' + log.read_text(errors='replace')[-3000:])
        sys.exit(done.returncode)


def inner(scope, uuid):
    import gi
    gi.require_version('Gio', '2.0')
    from gi.repository import Gio, GLib

    subprocess.run(['gsettings', 'set', 'org.gnome.shell', 'enabled-extensions', f"['{uuid}']"], check=True, timeout=10)
    subprocess.run(['gsettings', 'set', 'org.gnome.shell', 'welcome-dialog-last-shown-version', '999'], timeout=10)
    log = open(scope / 'shell.log', 'w')
    shell = subprocess.Popen(
        ['gnome-shell', '--headless', '--wayland', '--no-x11', '--virtual-monitor', '1280x800',
         '--wayland-display', DISPLAY], stdout=log, stderr=subprocess.STDOUT)
    client = None
    failures = []

    def expect(what, got, wanted):
        ok = got == wanted
        print(('PASS ' if ok else 'FAIL ') + what + ('' if ok else f': got {got!r}, wanted {wanted!r}'))
        if not ok:
            failures.append(what)

    try:
        bus = Gio.bus_get_sync(Gio.BusType.SESSION)

        def call(name, path, interface, method, parameters=None, timeout=5000):
            return bus.call_sync(name, path, interface, method, parameters, None, Gio.DBusCallFlags.NONE, timeout, None)

        def owned(name):
            return call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus', 'NameHasOwner',
                        GLib.Variant('(s)', (name,))).unpack()[0]

        deadline = time.time() + 40
        while not owned(NAME):
            if time.time() > deadline or shell.poll() is not None:
                raise RuntimeError('the shell never offered the picker')
            time.sleep(0.3)
        client = subprocess.Popen(
            ['yad', '--title', 'Native window', '--text', 'a Wayland program', '--width', '400', '--height', '300'],
            env={**os.environ, 'WAYLAND_DISPLAY': DISPLAY, 'GDK_BACKEND': 'wayland'},
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(4)
        remote = 'org.gnome.Mutter.RemoteDesktop'
        session = call(remote, '/org/gnome/Mutter/RemoteDesktop', remote, 'CreateSession').unpack()[0]
        call(remote, session, remote + '.Session', 'Start')

        def notify(method, signature, *values):
            call(remote, session, remote + '.Session', method, GLib.Variant(signature, values))
            time.sleep(0.15)

        def key(code):
            notify('NotifyKeyboardKeycode', '(ub)', code, True)
            notify('NotifyKeyboardKeycode', '(ub)', code, False)

        def press(x, y, button=BUTTON_LEFT):
            notify('NotifyPointerMotionRelative', '(dd)', -4000.0, -4000.0)
            notify('NotifyPointerMotionRelative', '(dd)', float(x), float(y))
            notify('NotifyPointerButton', '(ib)', button, True)
            notify('NotifyPointerButton', '(ib)', button, False)

        def answer_of(method, parameters=None, timeout=5000):
            try:
                return list(call(NAME, PATH, NAME, method, parameters, timeout).unpack())
            except GLib.Error as error:
                return (Gio.DBusError.get_remote_error(error) or error.message).removeprefix(NAME + '.Error.')

        def ask(purpose, timeout=45000):
            return answer_of('Pick', GLib.Variant('(s)', (purpose,)), timeout)

        def pick(purpose, act, wait=1.0):
            answer = []
            thread = threading.Thread(target=lambda: answer.append(ask(purpose)))
            thread.start()
            time.sleep(wait)
            act()
            thread.join(50)
            return answer[0] if answer else 'no answer'

        key(KEY_ESCAPE)  # leave the overview a new session starts in
        time.sleep(1)
        window = [client.pid, 'Native window']
        expect('a press on a window names its process and title', pick('identify', lambda: press(640, 400)), window)
        expect('the pressed window is left alone', client.poll(), None)
        expect('the window with the keyboard is named without a press', answer_of('Current'), window)
        expect('a program that shows no window has no place', answer_of('Place'), 'NotAWindow')
        expect('another button gives up', pick('end', lambda: press(640, 400, BUTTON_RIGHT)), 'Cancelled')
        expect('Escape gives up', pick('identify', lambda: key(KEY_ESCAPE)), 'Cancelled')
        expect('a press beside every window names none', pick('identify', lambda: press(40, 760)), 'NotAWindow')
        second = []
        first = pick('identify', lambda: (second.append(ask('identify', 5000)), press(640, 400)), 0.5)
        expect('a second question while one waits is refused', second, ['Cancelled'])
        expect('and the first is still answered', first, window)
        subprocess.run(['gsettings', 'set', 'org.gnome.shell', 'enabled-extensions', '[]'], check=True, timeout=10)
        time.sleep(2)
        expect('switched off, the piece leaves the bus', owned(NAME), False)
    finally:
        for process in [client, shell]:
            if process and process.poll() is None:
                process.terminate()
                try:
                    process.wait(5)
                except subprocess.TimeoutExpired:
                    process.kill()
        log.close()
    errors = [line for line in (scope / 'shell.log').read_text(errors='replace').splitlines() if 'JS ERROR' in line]
    expect('the shell reported no script error', errors, [])
    print(json.dumps({'failed': failures}))
    sys.exit(1 if failures else 0)


if __name__ == '__main__':
    if len(sys.argv) > 3 and sys.argv[1] == '--inner':
        inner(Path(sys.argv[2]), sys.argv[3])
    else:
        outer()
