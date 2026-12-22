#!/usr/bin/env python3
"""Capture the native UI at the reference preview size, using real isolated processes."""
import json
from pathlib import Path
import subprocess
import shutil
import sys
import time
import tomllib
from ui_test_support import wait_window, click, capture

binary, scope, renderer = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
# Isolated settings and real pointer events, at the native UI scale.
config = scope / 'reference-settings.toml'
config.write_text(f'renderer = {json.dumps(renderer)}\nshow_details = true\namoled = false\ninspector_placement = "docked"\n')
process = subprocess.Popen([str(binary), '--config', str(config), '--renderer', renderer, '--smoke-seconds', '24'],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
try:
    window = wait_window(process)
    subprocess.run(['xdotool', 'windowsize', '--sync', window, '1568', '880'], check=True, timeout=4)

    def drag(start, end):
        x, y = map(str, start)
        dx, dy = map(str, end)
        subprocess.run(['xdotool', 'mousemove', '--window', window, x, y, 'sleep', '0.1',
                        'mousedown', '1', 'sleep', '0.1', 'mousemove', '--window', window, dx, dy,
                        'sleep', '0.2', 'mouseup', '1'], check=True, timeout=4)

    def wait_for_config(predicate, error):
        deadline = time.monotonic() + 4
        while time.monotonic() < deadline:
            saved = tomllib.loads(config.read_text())
            if predicate(saved):
                return
            time.sleep(0.06)
        raise RuntimeError(error)

    def assert_black(image, *points):
        identify = ['identify'] if shutil.which('identify') else ['magick', 'identify']
        pixels = '|'.join(f'%[pixel:p{{{x},{y}}}]' for x, y in points)
        result = subprocess.check_output([*identify, '-format', pixels, str(image)], text=True, timeout=4)
        if any(pixel not in ('srgba(0,0,0,1)', 'srgb(0,0,0)') for pixel in result.split('|')):
            raise RuntimeError(f'non-black surface in {image.name}: {result}')

    def dimensions():
        data = subprocess.check_output(['xdotool', 'getwindowgeometry', '--shell', window], text=True, timeout=3)
        values = dict(line.split('=', 1) for line in data.splitlines() if '=' in line)
        return int(values['WIDTH']), int(values['HEIGHT'])

    time.sleep(1.5)
    before = capture(scope, 'reference-before')
    assert_black(before, (300, 10), (600, 10), (225, 24), (4, 58), (1370, 107))
    drag((845, 27), (612, 27))  # Services onto Performance, the first tab of a fresh profile at 1568 px
    wait_for_config(lambda settings: (
        order := settings.get('tab_order', [])
    ) and order.index('services') < order.index('resources')
        and settings.get('last_workspace') == 'processes',
        'tab drag did not reorder independently of navigation')
    capture(scope, 'reference-tabs-reordered')
    drag((796, 27), (842, 27))  # the divider of Performance, which Services now precedes
    wait_for_config(lambda settings: settings.get('tab_widths', {}).get('resources', 0) >= 155,
                    'tab divider did not persist a different width')
    # The page stands in its panel: its border and the room around it move what is anchored to the left
    # edge 7 points right and what is anchored to the right edge 7 points left, and the table 7 points down.
    drag((714, 77), (762, 77))
    wait_for_config(lambda settings: settings.get('column_widths', [0, 0])[1] >= 105,
                    'PID divider did not persist a different width')
    capture(scope, 'reference-pid-resized')
    drag((669, 77), (898, 77))
    wait_for_config(lambda settings: (
        order := settings.get('column_order', [])
    ) and order.index(2) < order.index(1), 'column header did not move PID after CPU')
    click(window, 89, 152, 3)
    assert_black(capture(scope, 'reference-menu'), (275, 212))
    # Properties is the last contextual command before Customize.
    click(window, 133, 345)
    drag((1177, 345), (1097, 345))
    wait_for_config(lambda settings: settings.get('inspector_width', 0) >= 450,
                    'the Properties splitter did not resize the right-hand pane')
    assert_black(capture(scope, 'reference-layout'), (1490, 720), (500, 129))
    click(window, 89, 152, 3)
    click(window, 134, 316)  # Executable ▸
    capture(scope, 'reference-submenu')
    click(window, 427, 313)  # Inspect executable / API
    wait_for_config(lambda settings: settings.get('last_workspace') == 'inspect',
                    'executable inspection did not open from the real process menu')
    time.sleep(0.7)
    assert_black(capture(scope, 'reference-inspection'), (1230, 163))
    click(window, 868, 27)  # Apps, now after Performance, which is 46 px wider
    click(window, 89, 152)
    wait_for_config(lambda settings: settings.get('last_workspace') == 'processes',
                    'the Apps workspace did not reopen')
    click(window, 1422, 27)
    assert_black(capture(scope, 'reference-settings'), (1500, 600))
    click(window, 400, 554)  # Diagnostics, the last section above About
    assert_black(capture(scope, 'reference-diagnostics'), (1200, 500))
    click(window, 1422, 27)
    size = dimensions()
    drag((size[0] - 7, size[1] - 7), (size[0] - 150, size[1] - 100))
    edge_drag_resized = dimensions() != size
    subprocess.run(['xdotool', 'windowsize', '--sync', window, '1280', '760'], check=True, timeout=4)
    if dimensions() != (1280, 760):
        raise RuntimeError('the native window did not accept the new size')
    capture(scope, 'reference-resized')
    output, errors = process.communicate(timeout=22)
    if process.returncode:
        raise RuntimeError('native reference layout failed')
    records = [json.loads(line) for line in output.decode(errors='replace').splitlines() if line.startswith('{')]
    if not any(record.get('ui_state', {}).get('inspector_visible') is True for record in records):
        raise RuntimeError('reference input did not open the integrated inspector')
    print(output.decode(errors='replace'), end='')
    print(json.dumps({'reference_capture_verified': True, 'pure_black_pixels_verified': True,
                      'window_resize_verified': True, 'client_edge_drag_resized': edge_drag_resized}))
finally:
    if process.poll() is None:
        process.terminate()
        try:
            process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate(timeout=3)
