#!/usr/bin/env python3
"""Exercise real native controls inside runtime-smoke.py's owned compositor."""
import json
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import time
import tomllib
from ui_test_support import wait_window, click as pointer_click, capture as screenshot

binary, scope, renderer = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
config = scope / 'settings.toml'
config.write_text(f'renderer = {json.dumps(renderer)}\nshow_details = false\nquick_cpu = false\nquick_view_on_select = true\ninspector_placement = "docked"\n')
SMOKE_SECONDS = 60
process = subprocess.Popen([str(binary), '--config', str(config), '--renderer', renderer,
                            '--smoke-seconds', str(SMOKE_SECONDS)],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
captures = []
# A point on each tab of a fresh profile at 1180 px wide, in its default order: Performance, Apps, Services, Containers.
PERFORMANCE_TAB = (417, 27)
APPS_TAB = (537, 27)
SERVICES_TAB = (652, 27)
SETTINGS = (1034, 27)
CLOSE_SETTINGS = (1055, 101)
EXTENSIONS = (181, 394)
try:
    window = wait_window(process)
    subprocess.run(['xdotool', 'windowsize', window, '1180', '780'], check=True, timeout=3)
    time.sleep(1.5)

    def click(x, y, button=1):
        pointer_click(window, x, y, button)

    def capture(name):
        frame = screenshot(scope, name)
        captures.append(name)
        return frame

    def pixels(frame, *points):
        identify = ['identify'] if shutil.which('identify') else ['magick', 'identify']
        locations = '|'.join(f'%[pixel:p{{{x},{y}}}]' for x, y in points)
        return subprocess.check_output([*identify, '-format', locations, str(frame)],
                                       text=True, timeout=4).split('|')

    def escape():
        subprocess.run(['xdotool', 'key', 'Escape'], check=True, timeout=3)
        time.sleep(0.2)

    def wait_workspace(expected):
        deadline = time.monotonic() + 4
        while tomllib.loads(config.read_text()).get('last_workspace') != expected:
            if time.monotonic() >= deadline:
                raise RuntimeError(f'header navigation did not persist {expected}')
            time.sleep(0.03)
    def dismiss_menu():
        click(1140, 770)


    capture('processes')
    click(100, 106)
    capture('group-collapsed')
    click(100, 106)
    capture('group-expanded')
    click(922, 27)
    click(728, 271)  # Switch to flat list, the sixth entry of App actions.
    capture('processes-flat')
    click(82, 145)
    time.sleep(0.8)
    capture('selection-details-automatic')
    click(82, 145, 3)
    capture('process-context-menu')
    dismiss_menu()
    capture('context-dismissed')

    click(*PERFORMANCE_TAB)
    wait_workspace('resources')
    capture('performance-cpu')
    click(112, 154)
    capture('performance-memory')
    click(25, 27)
    capture('performance-sidebar-hidden')
    click(25, 27)
    click(*PERFORMANCE_TAB, 3)
    click(620, 50)
    capture('device-customization')
    escape()

    click(*SERVICES_TAB)
    wait_workspace('services')
    capture('services')
    click(*APPS_TAB)
    wait_workspace('processes')
    click(922, 27)
    capture('toolbar-context-menu')
    dismiss_menu()
    subprocess.run([str(binary), '--config', str(config), 'performance',
                    '--command', json.dumps({'action': 'set_quick_graph', 'metric': 'cpu/utilization', 'enabled': True}),
                    '--command', json.dumps({'action': 'set_quick_graph', 'metric': 'memory/used', 'enabled': True}),
                    '--command', json.dumps({'action': 'set_byte_unit', 'unit': 'mib'})],
                   check=True, stdout=subprocess.DEVNULL, timeout=10)
    time.sleep(1.3)
    capture('toolbar-graphs')

    click(*SETTINGS)
    capture('preferences-dark')
    click(1032, 307)  # Dark theme switch below the language choice.
    capture('preferences-light')
    expected = {'dark': False, 'show_details': True, 'tree_view': False,
                'renderer': renderer, 'last_workspace': 'processes'}
    deadline = time.monotonic() + 4
    while True:
        saved = tomllib.loads(config.read_text())
        missing = [key for key, value in expected.items() if saved.get(key) != value]
        if not missing:
            break
        if time.monotonic() >= deadline:
            raise RuntimeError(f'visible preference changes did not autosave: {missing}')
        time.sleep(0.03)
    if (saved.get('performance', {}).get('quick_graphs') != ['cpu/utilization', 'memory/used']
            or saved['performance'].get('byte_unit') != 'mib'):
        raise RuntimeError('shared Performance API preferences were not preserved by Settings save')
    capture('preferences-saved')
    click(*CLOSE_SETTINGS)
    capture('settings-closed')

    click(1113, 77)  # float the docked Properties panel: the tabs below are those of the centred one
    for x, name in [(406, 'inspector-modules'), (476, 'inspector-threads'), (545, 'inspector-handles')]:
        click(x, 129)
        time.sleep(0.3)
        capture(name)
    click(822, 93)  # and dock it again so the table stays reachable

    click(*APPS_TAB, 3)
    capture('apps-tools-menu')
    dismiss_menu()
    click(*SETTINGS)
    click(*EXTENSIONS)
    time.sleep(0.5)
    capture('plugins-catalog')
    click(*CLOSE_SETTINGS)
    click(330, 185)
    time.sleep(0.8)
    capture('inspector-after-plugin-settings')

    click(*SETTINGS)
    click(200, 149)
    # Interface scaling is the fourth card of Appearance: twelve wheel steps bring its slider to y 506.
    subprocess.run(['xdotool', 'mousemove', '--window', window, '700', '480', 'click', '--repeat', '12',
                    '--delay', '30', '5'], check=True, timeout=4)
    time.sleep(0.6)
    before_scale = capture('preferences-scale-before')
    subprocess.run(['xdotool', 'mousemove', '--window', window, '375', '506', 'mousedown', '1',
                    'sleep', '0.12', 'mousemove', '--window', window, '539', '506'], check=True, timeout=3)
    time.sleep(0.35)
    preview = capture('preferences-scale-preview')
    if pixels(before_scale, SETTINGS) == pixels(preview, SETTINGS):
        raise RuntimeError('the window did not rescale while the pointer was held')
    if tomllib.loads(config.read_text()).get('scale', 1.) != 1.:
        raise RuntimeError('scale was saved while the preview was still being dragged')
    subprocess.run(['xdotool', 'mouseup', '1'], check=True, timeout=3)
    scale_deadline = time.monotonic() + 3
    # The slider's range follows the config (75–250%): the drag lands somewhere in it, and the
    # point of the check is that a released drag saved one in-range value, not one exact step.
    scale = None
    while True:
        scale = tomllib.loads(config.read_text()).get('scale')
        if scale is not None and scale != 1. and 0.75 <= scale <= 2.5:
            break
        if time.monotonic() >= scale_deadline:
            raise RuntimeError(f'dragged scale did not autosave in range: {scale}')
        time.sleep(0.05)
    expected['scale'] = scale
    escape()
    subprocess.run(['xdotool', 'key', 'ctrl+f', 'sleep', '.25', 'type',
                    '--clearmodifiers', '--delay', '40', 'ff'], check=True, timeout=3)
    time.sleep(0.26)
    compact_open = capture('search-compact-open')
    time.sleep(2.5)
    compact_docked = capture('search-compact-docked')
    # At the dragged scale, the action dots are covered by the field until it retracts. They are the
    # actions button, left of the search slot: from the right edge of the window, the header's padding
    # (6 px in a compact header), the window buttons (156), a gap (3), the search slot (34), a gap, the
    # target button in a window at least 560 wide (34 and a gap) and the button's own 34, the middle of
    # which is 17 in.
    padding = 6 if 1180 / scale < 820 else 8
    target = 34 + 3 if 1180 / scale >= 560 else 0
    dots_x = round(1180 - (padding + 156 + 3 + 34 + 3 + target + 34 - 17) * scale)
    dots_y = round(27 * scale)
    for frame, expected_visible in [(compact_open, False), (compact_docked, True)]:
        dots = pixels(frame, (dots_x - 10, dots_y), (dots_x, dots_y), (dots_x + 10, dots_y))
        if (len(set(dots)) == 3) != expected_visible:
            raise RuntimeError('the compact search dock overlaps the editor or is missing after retraction')
    escape()

    output, errors = process.communicate(timeout=SMOKE_SECONDS + 8)
    if process.returncode:
        raise RuntimeError('owned native application returned an error')
    records = [json.loads(line) for line in output.decode(errors='replace').splitlines() if line.startswith('{')]
    state = next((record['ui_state'] for record in reversed(records) if 'ui_state' in record), {})
    required = {'workspace': 'processes', 'settings_open': False, 'inspector_visible': True}
    if any(state.get(key) != value for key, value in required.items()):
        raise RuntimeError(f'native interaction did not reach expected state: {[key for key,value in required.items() if state.get(key)!=value]}')
    if state.get('plugins_running') != []:
        raise RuntimeError('a fresh profile started a plugin without any package installation')
    print(output.decode(errors='replace'), end='')
    restored = tomllib.loads(config.read_text())
    if any(restored.get(key) != value for key, value in expected.items()):
        raise RuntimeError('workspace autosave overwrote the saved preferences')

    process = subprocess.Popen([str(binary), '--config', str(config), '--renderer', renderer, '--smoke-seconds', '4'],
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    window = wait_window(process)
    time.sleep(0.7)
    capture('restored-apps')
    output, errors = process.communicate(timeout=10)
    if process.returncode:
        raise RuntimeError('restored native application returned an error')
    records = [json.loads(line) for line in output.decode(errors='replace').splitlines() if line.startswith('{')]
    # The program holds the scale as an f32. The settings file has its shortest decimal (1.9) and the
    # state report the same f32 widened (1.899999976158142): the same value is the same four bytes.
    saved_scale = struct.pack('<f', scale)
    if not any((ui := record.get('ui_state', {})).get('dark') is False
               and ui.get('workspace') == 'processes'
               and isinstance(ui.get('scale'), float) and struct.pack('<f', ui['scale']) == saved_scale
               for record in records):
        raise RuntimeError('native restart did not restore the saved appearance and workspace')
    print(output.decode(errors='replace'), end='')
    print(json.dumps({'captured_views': len(captures), 'preferences_save_verified': True,
                      'navigation_restart_verified': True, 'empty_plugin_catalog_verified': True}))
finally:
    if process.poll() is None:
        process.terminate()
        try:
            process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate(timeout=3)
