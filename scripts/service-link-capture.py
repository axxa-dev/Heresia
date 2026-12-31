#!/usr/bin/env python3
"""Capture the service overlay, its links and menus against this machine's real services.

runtime-smoke.py runs the application in an empty process namespace. This does not: a link
between a service, its processes and an application only exists where there are real ones, so the
application must see the host's processes and service manager. It stays read-only. The display is
a private headless compositor, HOME and the XDG directories are private and so are the settings, and the driver only opens
overlays and menus: the End-task warning is cancelled with Escape and no action is ever chosen.

    service-link-capture.py --binary PATH --out DIR [--theme dark|light]
                            [--placement centered|docked] [--filter netbird]
                            [--scenario services|apps]
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from ui_test_support import capture as screenshot, click as pointer_click, wait_window  # noqa: E402

W, H = 1180, 780
TABS = {'apps': (537, 27), 'services': (652, 27)}
# Positions in the 1180x780 window, derived from the overlay layout and checked against frames:
# the first row of a filtered list and the Overview / Processes / Resources tabs of the Properties panel
# (centred: a 600x640 frame; docked: the right-hand drawer).
FIRST_ROW = (200, 179)
OVERLAY_TABS = {
    'centered': {'Overview': (333, 129), 'Processes': (410, 129), 'Resources': (488, 129)},
    'docked': {'Overview': (843, 113), 'Processes': (920, 113), 'Resources': (998, 113)},
}
SERVICE_FRAMES = ['services', 'services-filtered', 'service-overlay-general',
                  'service-overlay-processes', 'service-overlay-resources']
# The application scenario is calibrated frame by frame; it only opens and cancels things.
APP_FRAMES = ['apps', 'apps-filtered', 'app-menu', 'process-menu', 'app-properties',
              'app-confirmed', 'apps-linked', 'app-menu-linked', 'app-menu-service-open',
              'process-menu-linked', 'process-menu-service-open', 'process-menu-end-open',
              'end-task-warning', 'end-task-cancelled']
# Rows of the application list filtered by "netbird": the application group, its own process
# and the service's process under systemd; after confirming, the service's process is a member
# of the group. CONFIRM is the first suggestion's button in the centred Properties panel.
APP_ROW, APP_PROCESS_ROW, DAEMON_ROW = (91, 155), (91, 201), (91, 385)
CONFIRM, CLOSE_OVERLAY, APP_MENU_SERVICE, LINKED_DAEMON_ROW = (334, 422), (865, 93), (160, 196), (91, 201)
# Entries of the service process's menu, opened with a right-click at LINKED_DAEMON_ROW.
END_ENTRY, SERVICE_ENTRY, END_TASK_LEAF = (150, 218), (180, 242), (400, 218)


def launch(args):
    scope = Path(tempfile.mkdtemp(prefix='heresia-link-capture-'))
    for name in ('home', 'runtime', 'config', 'cache', 'state', 'data'):
        (scope / name).mkdir(mode=0o700)
    env = dict(os.environ)
    for name in ('DISPLAY', 'WAYLAND_DISPLAY', 'WAYLAND_SOCKET'):
        env.pop(name, None)
    env.update(HOME=str(scope / 'home'), XDG_RUNTIME_DIR=str(scope / 'runtime'),
               XDG_CONFIG_HOME=str(scope / 'config'), XDG_CACHE_HOME=str(scope / 'cache'),
               XDG_STATE_HOME=str(scope / 'state'), XDG_DATA_HOME=str(scope / 'data'))
    args.out.mkdir(parents=True, exist_ok=True)
    command = ['gamescope', '--backend', 'headless', '-W', str(W), '-H', str(H),
               '-w', str(W), '-h', str(H), '--', sys.executable, '-B', str(Path(__file__).resolve()),
               '--driver', str(args.binary), str(scope), str(args.out), args.theme, args.placement,
               args.filter, args.scenario, args.stop_after]
    result = subprocess.run(command, env=env, timeout=170)
    raise SystemExit(result.returncode)


def drive(binary, scope, out, theme, placement, needle, scenario, stop_after=''):
    scope, out = Path(scope), Path(out)
    config = scope / 'settings.toml'
    start = 'services' if scenario == 'services' else 'processes'
    config.write_text(
        'renderer = "vulkan"\n'
        f'dark = {"true" if theme == "dark" else "false"}\n'
        f'inspector_placement = "{placement}"\nlast_workspace = "{start}"\n'
        f'show_details = false\nquick_view_on_select = {"true" if scenario == "apps" else "false"}\n')
    process = subprocess.Popen([binary, '--config', str(config), '--renderer', 'vulkan',
                                '--smoke-seconds', '60'], stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE)
    prefix = f'{theme}-{placement}-'
    captured = []

    try:
        try:
            window = wait_window(process)
        except RuntimeError:
            output, errors = process.communicate(timeout=3) if process.poll() is not None else (b'', b'')
            sys.stderr.write((output + errors).decode(errors='replace')[-1500:])
            raise
        subprocess.run(['xdotool', 'windowsize', window, str(W), str(H)], check=True, timeout=3)
        time.sleep(4)

        def shot(name):
            frame = screenshot(scope, prefix + name)
            (out / frame.name).write_bytes(frame.read_bytes())
            captured.append(frame.name)

        def click(position, button=1):
            pointer_click(window, *position, button)

        def hover(position):
            subprocess.run(['xdotool', 'mousemove', '--window', window, *map(str, position)],
                           check=True, timeout=3)
            time.sleep(0.9)

        def keys(*names):
            subprocess.run(['xdotool', 'key', *names], check=True, timeout=3)
            time.sleep(0.4)

        def type_text(text):
            subprocess.run(['xdotool', 'type', '--clearmodifiers', '--delay', '40', text],
                           check=True, timeout=5)
            time.sleep(0.6)

        if scenario == 'services':
            shot('services')
            keys('ctrl+f')
            type_text(needle)
            shot('services-filtered')
            click(FIRST_ROW)
            time.sleep(1.5)
            shot('service-overlay-general')
            for name, position in OVERLAY_TABS[placement].items():
                if name != 'Overview':
                    click(position)
                    time.sleep(0.8)
                    shot(f'service-overlay-{name.lower()}')
            keys('Escape')
            frames = SERVICE_FRAMES
        else:
            shot('apps')
            keys('ctrl+f')
            type_text(needle)
            shot('apps-filtered')
            # Opening menus and overlays only: right-click the application group, then the
            # service's own process, and open the Properties panel of the application's process.
            click(APP_ROW, 3)
            time.sleep(0.8)
            shot('app-menu')
            keys('Escape')
            click(DAEMON_ROW, 3)
            time.sleep(0.8)
            shot('process-menu')
            keys('Escape')
            click(APP_PROCESS_ROW)
            time.sleep(4)
            shot('app-properties')
            if stop_after == 'app-properties':
                print(json.dumps({'captured': captured}))
                return
            # Confirming only changes this private profile, and joins the service's process to
            # the application group.
            click(CONFIRM)
            time.sleep(1.5)
            shot('app-confirmed')
            click(CLOSE_OVERLAY)
            time.sleep(1)
            shot('apps-linked')
            click(APP_ROW, 3)
            time.sleep(0.8)
            shot('app-menu-linked')
            subprocess.run(['xdotool', 'mousemove', '--window', window, *map(str, APP_MENU_SERVICE)],
                           check=True, timeout=3)
            time.sleep(0.9)
            shot('app-menu-service-open')
            keys('Escape')
            keys('Escape')
            click(LINKED_DAEMON_ROW, 3)
            time.sleep(0.8)
            shot('process-menu-linked')
            # The service's own process, now a member of the group: "Service" sits next to
            # "End". Ending a service member always asks first, and the warning is cancelled.
            hover(SERVICE_ENTRY)
            shot('process-menu-service-open')
            hover(END_ENTRY)
            shot('process-menu-end-open')
            click(END_TASK_LEAF)
            time.sleep(1)
            shot('end-task-warning')
            keys('Escape')
            time.sleep(0.6)
            shot('end-task-cancelled')
            frames = APP_FRAMES
        missing = [name for name in frames if not (out / f'{prefix}{name}.png').is_file()]
        if missing:
            raise RuntimeError(f'missing captures: {missing}')
        print(json.dumps({'captured': captured}))
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.communicate(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.communicate(timeout=3)


if sys.argv[1:2] == ['--driver']:
    drive(*sys.argv[2:])
else:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--theme', choices=['dark', 'light'], default='dark')
    parser.add_argument('--placement', choices=['centered', 'docked'], default='centered')
    parser.add_argument('--filter', default='netbird')
    parser.add_argument('--scenario', choices=['services', 'apps'], default='services')
    parser.add_argument('--stop-after', choices=['app-properties'], default='',
                        help='end the apps scenario once the application\'s Properties panel is shown: only '
                             'a row is selected, nothing in a menu is clicked (for calibrating positions)')
    arguments = parser.parse_args()
    arguments.binary = arguments.binary.resolve(strict=True)
    launch(arguments)
