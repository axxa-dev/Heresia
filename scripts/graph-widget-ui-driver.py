#!/usr/bin/env python3
"""Exercise a graph carried out of the graph bar: into the page's own panel, and into a window over the other windows.

In runtime-smoke's private desktop the real window starts with two measurements pinned in the graph
bar and two columns of the process list drawn over a graph. The first tile is carried over the upper
half of the page and let go: the page makes room for it above its list and it is saved as a card of the
page's graph panel, with no program of its own. That card is carried to the edge of the screen, past
which the window does not reach: a second program shows it in a window nobody manages, which leaves when
the window that started it ends. A widget attached to a side of the window needs a desktop that shows
one, which this one does not; the interface tests and a GNOME session cover it.

The private compositor hands the pointer to the window in front only and counts from its corner,
so what is done inside a widget over the other windows is tried on a plain X server of its own
(xvfb-run), with the program started as the window starts it and told what to show over its pipes:
a press on a card, its cross, a card dragged to another place in the stack, a card pulled out of the
widget and the widget moved by its grip, each answered in words; a new widget told where the others
stand, which starts clear of them; the widget carried over another, which stands against it, lit,
and says it joined it when let go; and the button that attaches it to the window. Where a widget is
carried it says as it goes, for the window to know whether it was brought to it.
"""
import json
import math
from pathlib import Path
import subprocess
import sys
import time
import tomllib

PANEL = '^Heresia graph$'
SCREEN = (1180, 780)
# A graph widget: 232 wide, and 16 from the right edge until it is moved.
PANEL_WIDTH = 232
MARGIN = 16


def xdo(*arguments, check=False):
    return subprocess.run(['xdotool', *arguments], capture_output=True, text=True, timeout=4, check=check)


def panels():
    return xdo('search', '--onlyvisible', '--name', PANEL).stdout.split()


def wait_for(what, condition, timeout):
    deadline = time.monotonic() + timeout
    while True:
        value = condition()
        if value:
            return value
        if time.monotonic() >= deadline:
            raise RuntimeError(f'{what} did not happen within {timeout} s')
        time.sleep(0.05)


def geometry(window):
    info = subprocess.check_output(['xwininfo', '-id', window], text=True, timeout=4)
    field = lambda name: next(line.split(':', 1)[1].strip() for line in info.splitlines()
                              if line.strip().startswith(name))
    return {
        'x': int(field('Absolute upper-left X')), 'y': int(field('Absolute upper-left Y')),
        'width': int(field('Width')), 'height': int(field('Height')),
        'override_redirect': field('Override Redirect State'), 'map_state': field('Map State'),
    }


def drag(start, end, *, window=None, held=None):
    """Press at `start`, move to `end` in steps a person's hand would make, and let go there."""
    target = ['--window', window] if window else []
    xdo('mousemove', *target, str(start[0]), str(start[1]), check=True)
    time.sleep(0.2)
    xdo('mousedown', '1', check=True)
    for step in range(1, 11):
        x = start[0] + (end[0] - start[0]) * step / 10
        y = start[1] + (end[1] - start[1]) * step / 10
        xdo('mousemove', *target, str(round(x)), str(round(y)), check=True)
        time.sleep(0.05)
    time.sleep(0.3)
    if held:
        held()
    xdo('mouseup', '1', check=True)
    time.sleep(0.5)


def alone(binary, scope):
    """A graph widget with two graphs as the only window of a plain X server."""
    now = 1_766_300_000_000
    card = lambda name, legend, phase: {
        'id': name, 'legend': legend, 'value': '30.0%', 'kind': 'cpu', 'available': True, 'bounds': [0.0, 100.0],
        'history': [[now + second * 1000, 40 + 30 * math.sin(second / 5 + phase)] for second in range(60)]}
    frame = {
        'look': {'dark': True, 'accent': [10, 132, 255], 'scale': 1.0, 'text': 1.0},
        'widget': 1, 'position': [40, 30], 'slot': 0,
        'cards': [card('probe/first', 'CPU · Core 0', 0.0), card('probe/second', 'CPU · Core 1', 1.5)],
    }
    panel = subprocess.Popen([str(binary), '--renderer', 'software', 'graph-widget'], stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    try:
        panel.stdin.write(json.dumps(frame) + '\n')
        panel.stdin.flush()
        window = wait_for('the window started by hand', panels, 8)[0]
        placed = wait_for('that window standing where it was told', lambda: (
            (found := geometry(window))['x'] == 40 and found['y'] == 30 and found), 3)
        if placed['width'] != PANEL_WIDTH or placed['override_redirect'] != 'yes':
            raise RuntimeError(f'the window is not the unmanaged one it should be: {placed}')
        time.sleep(0.8)
        subprocess.run(['import', '-window', 'root', str(scope / 'graph-widget-alone.png')], check=True, timeout=8)
        # The card is 55 tall under the grip; its cross is at its upper right corner while the pointer is on it.
        card, cross, grip = (156, 85), (251, 65), (156, 39)
        xdo('mousemove', str(card[0]), str(card[1]), check=True)
        time.sleep(0.3)
        xdo('click', '1', check=True)
        time.sleep(0.4)
        xdo('mousemove', str(cross[0]), str(cross[1]), check=True)
        time.sleep(0.3)
        xdo('click', '1', check=True)
        time.sleep(0.4)
        # Let go under the second card: the first is now below it.
        drag(card, (card[0], card[1] + 80))
        # The card now second is pulled out through the right side of the widget, the button held.
        second = (card[0], card[1] + 68)
        drag(second, (card[0] + 420, second[1]))
        # By its grip the widget goes where it is taken, and no further than the screen.
        drag(grip, (grip[0] + 100, grip[1] + 50))
        moved = geometry(window)
        drag((grip[0] + 100, grip[1] + 50), (SCREEN[0] - 40, SCREEN[1] - 40))
        kept = geometry(window)
        panel.stdin.close()
        said = [json.loads(line) for line in panel.stdout.read().splitlines()]
        if panel.wait(timeout=5) != 0:
            raise RuntimeError('the widget did not end cleanly with its pipe')
        # Where it stands is said as it is placed and as its size changes, and where it is carried as it goes; the rest
        # is what was done in it.
        placed = [answer for answer in said if 'placed' in answer]
        carried = [answer['carried'] for answer in said if 'carried' in answer]
        said = [answer for answer in said if 'placed' not in answer and 'carried' not in answer]
        let_go = [step for step in carried if not step['held']]
        if (len(let_go) != 2 or carried[-1]['held'] or not carried[0]['held']
                or [round(at) for at in let_go[0]['corner']] != [140, 80]):
            raise RuntimeError(f'the widget did not say where it was carried: {carried}')
        if not placed or placed[0]['placed'] != {'x': 40, 'y': 30, 'width': PANEL_WIDTH, 'height': 156}:
            raise RuntimeError(f'the widget did not say where it stands: {placed}')
        pulled = next((answer['detach'] for answer in said if 'detach' in answer), None)
        if (not pulled or pulled['id'] != 'probe/first' or not 0 <= pulled['x'] < SCREEN[0]
                or not 0 <= pulled['y'] < SCREEN[1]):
            raise RuntimeError(f'the card was not pulled out of the widget: {said}')
        expected = [
            {'open': {'id': 'probe/first'}},
            {'return': {'id': 'probe/first'}},
            {'arrange': {'graphs': ['probe/second', 'probe/first']}},
            {'detach': pulled},
            {'moved': {'x': 140, 'y': 80, 'width': PANEL_WIDTH, 'height': 88}},
            {'moved': {'x': kept['x'], 'y': kept['y'], 'width': PANEL_WIDTH, 'height': 88}},
        ]
        if said != expected:
            raise RuntimeError(f'the widget answered {said}, not {expected}')
        if (moved['x'], moved['y']) != (140, 80):
            raise RuntimeError(f'the window was taken to {moved}, not 100 right and 50 down')
        if (kept['x'] + kept['width'] > SCREEN[0] or kept['y'] + kept['height'] > SCREEN[1]
                or kept['x'] <= moved['x'] or kept['y'] <= moved['y']):
            raise RuntimeError(f'the window was not kept on the screen: {kept}')
        print(json.dumps({'graph_widget_alone_verified': True, 'kept_on_screen': kept}))
    finally:
        if panel.poll() is None:
            panel.kill()
            panel.wait(timeout=3)


def alongside(binary, scope):
    """A graph widget told where another widget stands: it starts clear of it, it stands against it, lit, when carried
    over it and says it joined it when let go, and the button of its strip asks to be attached to the window."""
    now = 1_766_300_000_000
    card = {'id': 'probe/first', 'legend': 'CPU · Core 0', 'value': '30.0%', 'kind': 'cpu', 'available': True,
            'bounds': [0.0, 100.0],
            'history': [[now + second * 1000, 40 + 30 * math.sin(second / 5)] for second in range(60)]}
    other = {'widget': 2, 'x': 840, 'y': 56, 'width': PANEL_WIDTH, 'height': 88}
    frame = {
        'look': {'dark': True, 'accent': [10, 132, 255], 'scale': 1.0, 'text': 1.0},
        'widget': 1, 'slot': 1, 'others': [other], 'cards': [card],
    }
    panel = subprocess.Popen([str(binary), '--renderer', 'software', 'graph-widget'], stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    try:
        panel.stdin.write(json.dumps(frame) + '\n')
        panel.stdin.flush()
        window = wait_for('the window started by hand', panels, 8)[0]
        # Not told where it was left, the top right corner is taken by the other, so it starts under it.
        started = wait_for('that window standing', lambda: (found := geometry(window)) and found['y'] > 0 and found, 3)
        under = (SCREEN[0] - PANEL_WIDTH - MARGIN, other['y'] + other['height'] + 6)
        if (started['x'], started['y']) != under:
            raise RuntimeError(f'the new widget did not start clear of the other, under it at {under}: {started}')
        time.sleep(0.6)
        grip = (started['x'] + 116, started['y'] + 8)
        centre = (other['x'] + other['width'] // 2, other['y'] + 44)
        seen = {}

        def while_held():
            time.sleep(0.5)
            seen['geometry'] = geometry(window)
            subprocess.run(['import', '-window', 'root', str(scope / 'graph-widget-joining.png')], check=True, timeout=8)
        drag(grip, centre, held=while_held)
        # Stood against the other, under it and flush with its left side, which is where it is attached.
        against = (other['x'], other['y'] + other['height'] + 6)
        if (seen['geometry']['x'], seen['geometry']['y']) != against:
            raise RuntimeError(f'the widget carried over the other did not stand against it at {against}: {seen}')
        time.sleep(0.4)
        # The button of its strip, at its right end, asks for the widget to be attached to the window.
        shown = geometry(window)
        button = (shown['x'] + PANEL_WIDTH - 14, shown['y'] + 9)
        xdo('mousemove', str(button[0]), str(button[1]), check=True)
        time.sleep(0.3)
        xdo('click', '1', check=True)
        time.sleep(0.6)
        panel.stdin.close()
        said = [json.loads(line) for line in panel.stdout.read().splitlines()]
        if panel.wait(timeout=5) != 0:
            raise RuntimeError('the widget did not end cleanly with its pipe')
        said = [answer for answer in said if not (isinstance(answer, dict) and ('placed' in answer or 'carried' in answer))]
        if said != [{'join': {'to': 2}}, 'attach']:
            raise RuntimeError(f'the widget answered {said}, not that it joined the other and asked to be attached')
        print(json.dumps({'graph_widget_alongside_verified': True}))
    finally:
        if panel.poll() is None:
            panel.kill()
            panel.wait(timeout=3)


if sys.argv[1] == '--alone':
    alone(Path(sys.argv[2]), Path(sys.argv[3]))
    alongside(Path(sys.argv[2]), Path(sys.argv[3]))
    raise SystemExit(0)

from ui_test_support import capture, wait_window  # noqa: E402

binary, scope, renderer = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
config = scope / 'settings.toml'
config.write_text(
    f'renderer = {json.dumps(renderer)}\nshow_details = false\ntoolbar_position = "bottom"\n'
    'process_graph_columns = ["cpu", "memory"]\n'
    '[performance]\nquick_graphs = ["cpu/utilization", "memory/used"]\n')
process = subprocess.Popen([str(binary), '--config', str(config), '--smoke-seconds', '24'],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
checks = {}
try:
    window = wait_window(process)
    xdo('windowsize', '--sync', window, str(SCREEN[0]), str(SCREEN[1]), check=True)
    # A few samples, so that the graphs of the columns and of the tiles have a line to draw.
    time.sleep(4)
    capture(scope, 'graphs-pinned')
    if panels():
        raise RuntimeError('a window of detached graphs was shown although nothing is detached')
    # The first tile of the bar, carried over the upper half of the page: a card of the page's own panel above the list.
    drag((545, 757), (590, 300), window=window, held=lambda: capture(scope, 'graphs-over-the-page'))

    def kept():
        performance = tomllib.loads(config.read_text()).get('performance', {})
        return performance.get('quick_graphs'), performance.get('panel', {}).get('top', []), performance.get('widgets', [])
    wait_for('the graph being put in the page', lambda: kept() == (['memory/used'], ['cpu/utilization'], []), 6)
    time.sleep(0.6)
    if panels():
        raise RuntimeError('a window of its own was made for a graph that is in the page')
    checks['in_the_page'] = True
    capture(scope, 'graphs-in-the-page')
    # That card, carried to the last line of the screen: the window goes no further, so it is out of it.
    drag((590, 100), (SCREEN[0] - 1, 300), window=window)
    panel = wait_for('the window of the detached graphs', panels, 6)[0]
    owner = xdo('getwindowpid', panel).stdout.strip()
    if not owner or owner == str(process.pid):
        raise RuntimeError('the detached graphs are not shown by a program of their own')
    placed = wait_for('that window standing at the right edge', lambda: (
        (found := geometry(panel))['x'] + found['width'] == SCREEN[0] - MARGIN and found), 3)
    if (placed['width'] != PANEL_WIDTH or placed['override_redirect'] != 'yes'
            or placed['map_state'] != 'IsViewable'):
        raise RuntimeError(f'the detached graphs are not in an unmanaged visible window: {placed}')
    checks['panel_shown'] = placed

    if not wait_for('the card being kept as a widget', lambda: kept()[2], 6) or kept() != (
            ['memory/used'], [], [{'id': 1, 'graphs': ['cpu/utilization']}]):
        raise RuntimeError(f'the card did not become a widget: {kept()}')
    checks['saved'] = True
    capture(scope, 'graphs-detached')

    output, errors = process.communicate(timeout=30)
    if process.returncode:
        sys.stderr.buffer.write(errors)
        raise RuntimeError('the detached graphs test exited with an application error')
    # Its pipe closed with the window that started it: the program of the detached graphs ends too.
    wait_for('the detached graphs leaving with the window', lambda: not panels(), 4)
    checks['panel_left_with_the_window'] = True
    sys.stdout.buffer.write(output)

    inside = subprocess.run(
        ['xvfb-run', '-a', '-s', f'-screen 0 {SCREEN[0]}x{SCREEN[1]}x24', sys.executable, __file__, '--alone',
         str(binary.with_name('heresia-ui')), str(scope)],
        capture_output=True, text=True, timeout=40)
    if inside.returncode:
        sys.stderr.write(inside.stderr[-3000:])
        raise RuntimeError('the window of the detached graphs did not do what was asked inside it')
    sys.stdout.write(inside.stdout)
    print(json.dumps({'graph_widget_verified': True, **checks}))
finally:
    if process.poll() is None:
        process.terminate()
        try:
            process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate(timeout=3)
