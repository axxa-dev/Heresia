#!/usr/bin/env python3
"""Exercise the notification panel outside the window in runtime-smoke's isolated desktop.

A disposable extension posts notifications that reach outside. The window announces them itself
while it is in front; behind another window (a plain dialog of the test, started inside the same
private desktop) they are shown by the panel, which follows the announcement and leaves when the
window comes forward. The private compositor hands the pointer to the window in front only, so
the panel's own controls are pressed with the panel as the only window: started as the window
starts it, it draws the card, says what was pressed and ends with its pipe.
"""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import time
from ui_test_support import capture, wait_window

MANIFEST = '''api_version = 2
id = "notice-probe"
name = "Notice probe"
version = "1.0.0"
capabilities = ["notifications"]
[[actions]]
id = "announce-first"
label = "Announce first"
[[actions]]
id = "announce-second"
label = "Announce second"
[[actions]]
id = "announce-third"
label = "Announce third"
[service]
command = ["./service"]
'''

SERVICE = '''#!/usr/bin/env python3
import json, sys
WORDS = {"announce-first": "First probe notice", "announce-second": "Second probe notice",
         "announce-third": "Third probe notice"}
for line in sys.stdin:
    event = json.loads(line)
    if event['event'] == 'stop':
        break
    if event['event'] == 'action' and event['action'] in WORDS:
        print(json.dumps({"op": "notify", "message": WORDS[event['action']],
                          "severity": "warning", "reach": "outside"}), flush=True)
'''

PANEL = '^Heresia notifications$'
# The panel's place on the private 1180x780 screen with the default edge: 330 wide, centred
# across, its lower edge 56 from the bottom.
PANEL_WIDTH = 330
PANEL_X, PANEL_BOTTOM = (1180 - PANEL_WIDTH) // 2, 780 - 56

binary, scope, renderer = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
package = scope / 'notice-settings.toml.profile/plugins/notice-probe'
package.mkdir(parents=True)
(package / 'heresia-plugin.toml').write_text(MANIFEST)
(package / 'service').write_text(SERVICE)
(package / 'service').chmod(0o700)
digest = hashlib.sha256(b'heresia-package-v2\0')
for file in sorted(package.iterdir()):
    name, data = file.name.encode(), file.read_bytes()
    digest.update(len(name).to_bytes(8, 'little') + name + len(data).to_bytes(8, 'little') + data)
config = scope / 'notice-settings.toml'
config.write_text(f'renderer = {json.dumps(renderer)}\n[plugins.notice-probe]\nenabled = true\n'
                  f'digest = "{digest.hexdigest()}"\ngranted_capabilities = ["notifications"]\n')


def cli(*arguments):
    return json.loads(subprocess.check_output(
        [str(binary), '--config', str(config), *arguments], text=True, timeout=6))


def announce(which):
    if cli('run', 'notice-probe', f'announce-{which}')['status'] != 'delivered':
        raise RuntimeError(f'the {which} announcement was not delivered to the extension')


def xdo(*arguments):
    return subprocess.run(['xdotool', *arguments], capture_output=True, text=True, timeout=4)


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


def focused():
    return xdo('getwindowfocus').stdout.strip()


def geometry(window):
    info = subprocess.check_output(['xwininfo', '-id', window], text=True, timeout=4)
    field = lambda name: next(line.split(':', 1)[1].strip() for line in info.splitlines()
                              if line.strip().startswith(name))
    return {
        'x': int(field('Absolute upper-left X')), 'y': int(field('Absolute upper-left Y')),
        'width': int(field('Width')), 'height': int(field('Height')),
        'override_redirect': field('Override Redirect State'), 'map_state': field('Map State'),
    }


def press(x, y):
    """Press at a place of the window in front: the private compositor counts from its corner."""
    subprocess.run(['xdotool', 'mousemove', str(x), str(y)], check=True, timeout=3)
    time.sleep(0.25)
    subprocess.run(['xdotool', 'click', '1'], check=True, timeout=3)
    time.sleep(0.4)


process = subprocess.Popen([str(binary), '--config', str(config), '--smoke-seconds', '16'],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
cover = None
checks = {}
try:
    window = wait_window(process)
    subprocess.run(['xdotool', 'windowsize', '--sync', window, '1180', '780'], check=True, timeout=4)
    wait_for('the extension start', lambda: 'notice-probe' in cli('status')['running'], 6)
    wait_for('the window taking the focus', lambda: int(focused() or 0) == int(window), 4)

    # In front: the window announces it itself, and no panel is started.
    announce('first')
    first_posted = time.monotonic()
    time.sleep(1.5)
    if panels():
        raise RuntimeError('a panel was shown although the window is in front')
    capture(scope, 'notice-inside')
    checks['no_panel_while_in_front'] = True

    # Behind another window: the same announcement moves outside for the time it has left.
    cover = subprocess.Popen(['yad', '--title=Cover', '--text=Another window', '--no-buttons',
                              '--width=1180', '--height=780'],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait_for('another window taking the focus', lambda: int(focused() or 0) != int(window), 6)
    panel = wait_for('the panel', panels, 5)[0]
    owner = xdo('getwindowpid', panel).stdout.strip()
    if not owner or owner == str(process.pid):
        raise RuntimeError('the panel is not a program of its own')
    placed = wait_for('the panel standing at its edge', lambda: (
        (found := geometry(panel)) and found['x'] == PANEL_X
        and found['y'] + found['height'] == PANEL_BOTTOM
        and found['width'] == PANEL_WIDTH and 30 <= found['height'] <= 60 and found), 3)
    if placed['override_redirect'] != 'yes' or placed['map_state'] != 'IsViewable':
        raise RuntimeError(f'the panel is not an unmanaged visible window: {placed}')
    kind = subprocess.check_output(['xprop', '-id', panel, '_NET_WM_WINDOW_TYPE'], text=True, timeout=4)
    if '_NET_WM_WINDOW_TYPE_NOTIFICATION' not in kind:
        raise RuntimeError(f'the panel does not say it is a notification: {kind.strip()}')
    checks['panel_shown_behind_another_window'] = placed

    # The panel follows the announcement: a notification that stays listed does not hold it up.
    wait_for('the panel leaving with the announcement', lambda: not panels(), 9)
    lived = time.monotonic() - first_posted
    if not 6 <= lived <= 10:
        raise RuntimeError(f'the panel left {lived:.1f} s after the notification, not with its announcement')
    checks['panel_left_with_announcement_s'] = round(lived, 2)

    # A notification that arrives while the window is behind is shown; when the window comes
    # forward (the other window closes) the panel leaves at once, long before its announcement ends.
    announce('second')
    second_posted = time.monotonic()
    panel = wait_for('the panel of the second notification', panels, 8)[0]
    wait_for('the second panel standing', lambda: geometry(panel)['x'] == PANEL_X, 3)
    cover.terminate()
    cover.wait(timeout=3)
    cover = None
    wait_for('the window taking the focus back', lambda: int(focused() or 0) == int(window), 4)
    wait_for('the panel leaving when the window is in front', lambda: not panels(), 3)
    if time.monotonic() - second_posted > 6:
        raise RuntimeError('the panel may have left by itself: the window coming forward is not verified')
    time.sleep(0.4)
    capture(scope, 'notice-window-forward')
    checks['panel_left_when_window_came_forward'] = True

    output, errors = process.communicate(timeout=20)
    if process.returncode:
        sys.stderr.buffer.write(errors)
        raise RuntimeError('desktop notification test exited with an application error')
    records = [json.loads(line) for line in output.decode().splitlines() if line.startswith('{')]
    state = next((record['ui_state'] for record in records if 'ui_state' in record), {})
    # Both stay listed: the panel follows the announcement, the list keeps the notification.
    if state.get('notices') != 2:
        raise RuntimeError(f'the list holds {state.get("notices")} notifications, not the two that were kept')
    sys.stdout.buffer.write(output)

    # The panel by itself, as the only window of the private desktop, so that the compositor's
    # picture is the panel's own: started as the window starts it and told what to show over its
    # pipes, it draws the card, says what was pressed and ends when its pipe closes.
    frame = {'look': {'dark': True, 'accent': [10, 132, 255], 'scale': 1.0, 'text': 1.0,
                      'reduce_motion': True, 'place': 'right'},
             'cards': [{'id': 7, 'source': 'Notice probe', 'message': 'A notice drawn outside the window',
                        'severity': 'warning', 'count': 3}]}
    alone = subprocess.Popen([str(binary.with_name('heresia-ui')), '--renderer', renderer, 'notice-panel'],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    try:
        alone.stdin.write(json.dumps(frame) + '\n')
        alone.stdin.flush()
        panel = wait_for('the panel started by hand', panels, 6)[0]
        # Told to stand at the right side: 16 from it, centred down once it is as tall as its card.
        wait_for('that panel standing at the side it was told', lambda: (
            (found := geometry(panel))['x'] == 1180 - PANEL_WIDTH - 16
            and found['height'] <= 60 and abs(found['y'] * 2 + found['height'] - 780) <= 1), 3)
        time.sleep(0.6)
        capture(scope, 'notice-panel-alone')
        press(110, 40)
        press(PANEL_WIDTH - 22, 18)
        said, _ = alone.communicate(timeout=4)
        # Its words open, its cross removes, and a press on one is never a press on the other.
        if said.splitlines() != ['"open"', '{"dismiss":{"id":7}}']:
            raise RuntimeError(f'the panel answered {said!r}')
        if alone.returncode != 0:
            raise RuntimeError('the panel did not end cleanly with its pipe')
        checks['panel_alone_draws_answers_and_ends'] = True
    finally:
        if alone.poll() is None:
            alone.kill()
            alone.wait(timeout=3)
    print(json.dumps({'notice_panel_verified': True, **checks}))
finally:
    for child in (cover, process):
        if child is not None and child.poll() is None:
            child.terminate()
            try:
                child.communicate(timeout=3)
            except subprocess.TimeoutExpired:
                child.kill()
                child.communicate(timeout=3)
