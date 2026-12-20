#!/usr/bin/env python3
"""Capture the Properties panel of a process, its right-click menu and the Customize popover.

Runs the application in the private test compositor and PID namespace of runtime-smoke.py
with a disposable profile, so only the test namespace's own processes are listed and nothing
of the user's desktop is captured. Each theme and placement gets its own application run. The
driver only opens the panel and a tab, the menu and the popover; it never chooses an action.

    panel-capture.py --binary PATH

Prints the directory of the captures: {dark,light}-{docked,centered}-{overview,modules}.png
and {dark,light}-{menu,customize}.png.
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
# Positions in the 1180x780 window, read from frames of the layout: the first process row, the
# tabs of the docked pane and of the centred 600x640 panel, and the last entry of the menu
# opened by right-clicking the row.
FIRST_ROW = (82, 145)
MODULES = {'docked': (916, 113), 'centered': (406, 129)}
CUSTOMIZE_ENTRY = (150, 330)


def launch(binary):
    scope = Path(tempfile.mkdtemp(prefix='heresia-panel-capture-'))
    for name in ('home', 'runtime'):
        (scope / name).mkdir(mode=0o700)
    command = [
        'bwrap', '--die-with-parent', '--new-session', '--unshare-net', '--unshare-pid',
        '--unshare-ipc', '--unshare-uts', '--ro-bind', '/', '/', '--dev-bind', '/dev', '/dev',
        '--proc', '/proc', '--tmpfs', '/tmp', '--bind', str(scope), str(scope), '--',
        'gamescope', '--backend', 'headless', '-W', str(W), '-H', str(H), '-w', str(W),
        '-h', str(H), '--', sys.executable, '-B', str(Path(__file__).resolve()),
        '--inside', str(binary), str(scope),
    ]
    environment = {
        'HOME': str(scope / 'home'), 'XDG_RUNTIME_DIR': str(scope / 'runtime'),
        'PATH': os.environ.get('PATH', '/usr/bin:/bin'), 'LANG': 'C.UTF-8',
    }
    result = subprocess.run(command, env=environment, timeout=240)
    print(json.dumps({'views_directory': str(scope), 'exit_code': result.returncode,
                      'views': sorted(path.name for path in scope.glob('*.png'))}))
    raise SystemExit(result.returncode)


def run(binary, scope, theme, placement):
    config = scope / f'{theme}-{placement}.toml'
    config.write_text(
        'renderer = "vulkan"\n'
        f'dark = {"true" if theme == "dark" else "false"}\n'
        'show_details = false\nquick_view_on_select = true\n'
        f'inspector_placement = "{placement}"\n')
    process = subprocess.Popen([binary, '--config', str(config), '--renderer', 'vulkan',
                                '--smoke-seconds', '45'],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        window = wait_window(process)
        subprocess.run(['xdotool', 'windowsize', window, str(W), str(H)], check=True, timeout=3)
        time.sleep(2.0)

        def click(position, button=1):
            pointer_click(window, *position, button)

        def shot(name):
            screenshot(scope, f'{theme}-{name}')

        click(FIRST_ROW)  # Selecting a row opens its panel: Settings asks for that in this profile.
        time.sleep(1.2)
        shot(f'{placement}-overview')
        click(MODULES[placement])
        time.sleep(1.2)
        shot(f'{placement}-modules')
        if placement == 'docked':
            click(FIRST_ROW, 3)
            time.sleep(0.8)
            shot('menu')
            click(CUSTOMIZE_ENTRY)
            time.sleep(0.8)
            shot('customize')
            subprocess.run(['xdotool', 'key', 'Escape'], check=True, timeout=3)
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.communicate(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.communicate(timeout=5)


if sys.argv[1:2] == ['--inside']:
    for theme_name in ('dark', 'light'):
        for placement_name in ('docked', 'centered'):
            run(sys.argv[2], Path(sys.argv[3]), theme_name, placement_name)
else:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    launch(parser.parse_args().binary.resolve(strict=True))
