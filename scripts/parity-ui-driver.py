#!/usr/bin/env python3
"""Exercise the App actions menu, the quick graph drag, the slime choice and the About page in runtime-smoke's compositor.

The window is 1180x780 with the CPU and memory graphs pinned in the graph bar. Every step captures a picture, so that
what the menu and the graphs do can be looked at, and a few facts are checked on the pictures themselves.
"""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import time
import tomllib
from ui_test_support import wait_window, click as pointer_click, capture as screenshot

binary, scope, renderer = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
config = scope / 'settings.toml'
SMOKE_SECONDS = 28
config.write_text(
    f'renderer = {json.dumps(renderer)}\nshow_details = false\nquick_view_on_select = true\n'
    'toolbar_position = "bottom"\n[performance]\nquick_graphs = ["cpu/utilization", "memory/used"]\n')
def xdo(*arguments):
    subprocess.run(['xdotool', *arguments], check=True, timeout=4)


def placement(scale, header):
    """The Apps actions menu at one scale and header edge: where it opens must not depend on where the button is pressed."""
    name = f'{header}-{scale}'.replace('.', '_')
    settings = scope / f'{name}.toml'
    settings.write_text(f'renderer = {json.dumps(renderer)}\nshow_details = false\nscale = {scale}\n'
                        f'header_position = "{header}"\n')
    app = subprocess.Popen([str(binary), '--config', str(settings), '--renderer', renderer, '--smoke-seconds', '25'],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        window = wait_window(app)
        xdo('windowsize', window, '1180', '780')
        time.sleep(1.5)
        # The button is 258 logical px from the right edge, before the target and the search, and half a 54 px header
        # from its edge.
        x = 1180 - 258 * scale
        y = 27 * scale if header == 'top' else 780 - 27 * scale
        shots = {}
        for tag, dx, dy in (('centre', 0, 0), ('upper', 0, -10), ('lower', 0, 10), ('left', -8, 0), ('right', 8, 0)):
            pointer_click(window, round(x + dx * scale), round(y + dy * scale))
            shots[tag] = screenshot(scope, f'menu-{name}-{tag}')
            xdo('key', 'Escape')
            time.sleep(0.3)
        # Inside the menu, clear of its border and of the rows behind it, however it was reached.
        left = round(x + 16 * scale - 260 * scale + 12 * scale)
        width = round(236 * scale)
        top = round(54 * scale + 12 * scale) if header == 'top' else round(780 - 54 * scale - 150 * scale)
        height = round(140 * scale)
        crops = {}
        for tag, shot_path in shots.items():
            crop = scope / f'menu-{name}-{tag}-crop.png'
            subprocess.run([*magick, 'convert', str(shot_path), '-crop', f'{width}x{height}+{left}+{top}', '+repage', str(crop)],
                           check=True, timeout=5)
            crops[tag] = crop
        return {tag: same(crops['centre'], crop) for tag, crop in crops.items() if tag != 'centre'}
    finally:
        app.terminate()
        try:
            app.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            app.kill()
            app.communicate(timeout=3)


magick = ['magick'] if shutil.which('magick') else []


def same(first, second):
    result = subprocess.run([*magick, 'compare', '-metric', 'AE', str(first), str(second), 'null:'],
                            capture_output=True, text=True, timeout=5)
    return result.stderr.strip().split()[0] == '0'


placements = {}
for header_edge, ui_scale in (('top', 1.0), ('top', 1.5), ('top', 2.0), ('bottom', 1.0), ('bottom', 1.5)):
    placements[f'{header_edge} {ui_scale}'] = placement(ui_scale, header_edge)
print(json.dumps({'menu_placements': placements}), flush=True)
process = subprocess.Popen([str(binary), '--config', str(config), '--renderer', renderer, '--smoke-seconds', str(SMOKE_SECONDS)],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)


try:
    window = wait_window(process)
    xdo('windowsize', window, '1180', '780')
    time.sleep(1.5)
    click = lambda x, y, button=1: pointer_click(window, x, y, button)
    shot = lambda name: screenshot(scope, name)
    shot('start')
    views = ['start']
    def look(name):
        shot(name)
        views.append(name)

    def menu_crop(name):
        """The App actions menu, cropped from a capture, to compare where it opened."""
        crop = scope / f'{name}-crop.png'
        subprocess.run([*magick, 'convert', str(scope / f'{name}.png'), '-crop', '258x215+680+44', '+repage', str(crop)],
                       check=True, timeout=5)
        return crop

    def dismiss():
        xdo('key', 'Escape')
        time.sleep(0.3)

    # The page's actions menu hangs from its button: the same place whichever part of the button is pressed.
    click(922, 27)
    look('app-actions')
    dismiss()
    click(922, 17)
    look('app-actions-upper-edge')
    dismiss()
    click(922, 38)
    look('app-actions-lower-edge')
    dismiss()
    click(914, 27)
    look('app-actions-left-edge')
    dismiss()
    # Row positions assume the menu hangs flush under the header (top 54): the quick graphs entry is its last row.
    click(922, 27)
    click(763, 337)
    time.sleep(0.4)
    look('app-actions-graphs')
    dismiss()
    # Settings.
    click(1034, 27)
    time.sleep(0.6)
    look('settings')
    click(240, 239)
    time.sleep(0.5)
    look('settings-navigation')
    click(200, 644)
    time.sleep(0.5)
    look('settings-about')
    xdo('mousemove', '--window', window, '700', '400')
    for _ in range(40):
        xdo('click', '5')
        time.sleep(0.05)
    time.sleep(0.4)
    look('settings-about-notices')
    xdo('key', 'Escape')
    time.sleep(0.4)
    # The quick graphs: drag the first tile past the second.
    xdo('mousemove', '--window', window, '545', '757')
    time.sleep(0.2)
    xdo('mousedown', '1')
    for x in (555, 575, 600, 640, 690):
        xdo('mousemove', '--window', window, str(x), '757')
        time.sleep(0.12)
    look('quick-graph-drag')
    xdo('mouseup', '1')
    time.sleep(1.5)
    look('quick-graph-dropped')
    order = tomllib.loads(config.read_text()).get('performance', {}).get('quick_graphs')
    # A press on a tile that was not dragged opens its metric.
    click(545, 757)
    time.sleep(0.6)
    look('quick-graph-clicked')
    menus = [menu_crop(name) for name in ('app-actions', 'app-actions-upper-edge', 'app-actions-lower-edge', 'app-actions-left-edge')]
    anchored = all(same(menus[0], other) for other in menus[1:])
    output, _ = process.communicate(timeout=SMOKE_SECONDS + 10)
    if process.returncode:
        raise RuntimeError('owned native application returned an error')
    print(output.decode(errors='replace'), end='')
    print(json.dumps({'parity_views': views, 'parity_verified': (anchored and order == ['memory/used', 'cpu/utilization']
                                        and all(all(row.values()) for row in placements.values())),
                      'actions_menu_anchored': anchored, 'quick_graph_order': order}))
finally:
    if process.poll() is None:
        process.terminate()
        try:
            process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate(timeout=3)
