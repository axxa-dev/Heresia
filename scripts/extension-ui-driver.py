#!/usr/bin/env python3
"""Exercise an approved disposable extension in runtime-smoke's isolated desktop."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import time
import tomllib
from ui_test_support import BlankFrame, capture, click, wait_window

MANIFEST = '''api_version = 2
id = "page-probe"
name = "Page probe"
version = "1.0.0"
capabilities = ["workspace", "hosted-page", "canvas", "side-panel", "status", "app-control"]
[[actions]]
id = "increment"
label = "Increment"
[[actions]]
id = "confirm-test"
label = "Confirm test"
confirm = "Approve one isolated fixture action?"
[[actions]]
id = "open-settings-test"
label = "Open settings"
[workspace_options]
scope = "show_probe_page"
[[settings]]
key = "show_probe_page"
label = "Show probe page"
kind = { type = "toggle" }
default = false
[[items]]
id = "scope"
placement = "workspace"
title = "Probe page"
elements = [{ k = "card", title = "Extension card", c = [
    { k = "button", text = "Increment", action = "increment" },
    { k = "canvas", id = "surface", label = "Interactive probe", height = 252 },
] }]
[[items]]
id = "ink"
placement = "side-panel"
title = "Ink panel"
elements = [{ k = "canvas", id = "pad", label = "Ink pad", height = 160 }]
[[items]]
id = "counter"
placement = "status"
title = "Probe status"
elements = [{ k = "text", text = "Probe ready" }]
[service]
command = ["./service"]
'''

SERVICE = '''#!/usr/bin/env python3
import json, sys
from pathlib import Path
count = 0
# page -> its canvas, the height the canvas is told, the least height its page area is told, its two colours, and
# where a press at the middle of the canvas must fall: the range of x, then of y
PAGES = {
    "scope": ("surface", 252, 253, [30, 143, 235, 255], [29, 201, 97, 255], (4400, 5600), (2500, 8500)),
    "ink": ("pad", 160, 1, [235, 143, 30, 255], [160, 60, 220, 255], (4000, 6000), (4000, 6000)),
}
mounts = {}
retired = set()
point = lambda x, y: {"x": x, "y": y}

def emit(op, **value):
    print(json.dumps({"op": op, **value}), flush=True)

def content():
    emit("upsert", item={"id":"scope", "placement":"workspace", "title":"Probe page", "elements":[
        {"k":"card","title":"Extension card","c":[
            {"k":"button","text":"Increment", "action":"increment"},
            {"k":"canvas","id":"surface","label":"Interactive probe","height":252}
        ]}
    ]})
    emit("upsert", item={"id":"ink", "placement":"side-panel", "title":"Ink panel", "elements":[
        {"k":"canvas","id":"pad","label":"Ink pad","height":160}
    ]})
    emit("upsert", item={"id":"counter", "placement":"status", "title":"Probe status", "elements":[
        {"k":"text","text":f"Probe count: {count}"}
    ]})

def frame(page, token, seq, color):
    emit("canvas-frame", frame={"page":page, "mount":token, "canvas":PAGES[page][0], "sequence":seq, "shapes":[
        {"shape":"rect", "from":point(500, 500), "to":point(9500, 9500), "rgba":color}
    ]})

for line in sys.stdin:
    event = json.loads(line)
    if event['event'] == 'stop':
        break
    if event['event'] == 'start' and (Path.cwd() != Path('/extension') or Path.home() != Path('/tmp/home')):
        raise RuntimeError('native plugin is not running inside its package sandbox')
    if event['event'] == 'start':
        columns = {item['id']: item['label'] for item in event['elements']
                   if item['placement'] == 'process-column'}
        if (columns.get('core/column/cpu') != 'CPU %'
                or columns.get('core/column/i-o') != 'I/O · interval'
                or columns.get('core/column/threads') != 'Threads'
                or 'core/column/name' in columns or 'core/column/' in columns
                or 'select-process' not in {item['name'] for item in event['commands']}):
            raise RuntimeError('desktop start did not advertise its existing host API')
        content()
    elif event['event'] == 'page':
        page, kind, token = event['page'], event['input']['type'], event['mount']
        canvas, height, least, first, active, across, down = PAGES[page]
        slot = mounts.get(page)
        if kind == 'open':
            if slot or token in retired:
                raise RuntimeError('opening reused a live or retired page mount')
            mounts[page] = {"token": token, "sequence": 0, "ready": set()}
        elif slot and token == slot["token"]:
            if kind == 'resize' and event['input']['height'] >= least:
                slot["ready"].add('page')
            elif kind == 'focus':
                slot["ready"].add('focus')
            elif kind == 'canvas-resize' and event['input']['height'] == height:
                slot["ready"].add('canvas')
            elif kind == 'activate':
                hit = event['input']['point']
                if not (across[0] <= hit['x'] <= across[1] and down[0] <= hit['y'] <= down[1]):
                    raise RuntimeError('pointer was not normalized relative to the canvas')
                slot["sequence"] += 1
                frame(page, token, slot["sequence"], active)
                frame(page, token, slot["sequence"] - 1, [242, 40, 40, 255])
            elif kind == 'close':
                frame(page, token, slot["sequence"] + 10, [242, 40, 40, 255])
                retired.add(token)
                del mounts[page]
                continue
            if slot["sequence"] == 0 and slot["ready"] == {'page', 'focus', 'canvas'}:
                slot["sequence"] = 1
                frame(page, token, 1, first)
    elif event['event'] == 'action' and event['action'] in ('increment', 'confirm-test'):
        count += 1
        content()
    elif event['event'] == 'action' and event['action'] == 'open-settings-test':
        emit("command", name="open-settings", args={"section": "extensions"})
'''

binary, scope, renderer = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
package = scope / 'extension-settings.toml.profile/plugins/page-probe'
package.mkdir(parents=True)
(package / 'heresia-plugin.toml').write_text(MANIFEST)
(package / 'service').write_text(SERVICE)
(package / 'service').chmod(0o700)
digest = hashlib.sha256(b'heresia-package-v2\0')
for file in sorted(package.iterdir()):
    name, data = file.name.encode(), file.read_bytes()
    digest.update(len(name).to_bytes(8, 'little') + name + len(data).to_bytes(8, 'little') + data)
config = scope / 'extension-settings.toml'
# The ink panel stands beside Apps, and beside the probe page: there, two pages are mounted at once.
config.write_text(f'renderer = {json.dumps(renderer)}\n[plugins.page-probe]\nenabled = true\n'
                  f'digest = "{digest.hexdigest()}"\n'
                  'granted_capabilities = ["workspace", "hosted-page", "canvas", "side-panel", "status", "app-control"]\n'
                  'workspace_options = ["show_probe_page"]\n'
                  '[side_panels.apps]\nright = "plugin:page-probe/ink"\n'
                  '[side_panels."plugin:page-probe/scope"]\nright = "plugin:page-probe/ink"\n')


def cli(*arguments):
    return json.loads(subprocess.check_output(
        [str(binary), '--config', str(config), *arguments], text=True, timeout=6))


def contains_color(image, color, at=(590, 310)):
    magick = ['magick'] if shutil.which('magick') else ['convert']
    pixels = subprocess.check_output([*magick, str(image), '-crop', f'1x1+{at[0]}+{at[1]}', '+repage', 'txt:-'],
                                     text=True, timeout=3)
    return color in pixels.upper()


def capture_until(scope, name, accepted):
    """Capture fresh attempts until one is accepted, then keep it under the expected evidence name."""
    deadline = time.monotonic() + 4
    attempt = 0
    while True:
        attempt += 1
        # The window can be mapped before its first frame is presented; a frame that stays blank still fails.
        try:
            image = capture(scope, f'{name}-attempt-{attempt}')
        except BlankFrame:
            if time.monotonic() >= deadline:
                raise
        else:
            if accepted(image):
                return image.replace(scope / f'{name}.png')
        if time.monotonic() >= deadline:
            return None
        time.sleep(0.12)


def expect_canvas(scope, name, color, at=(590, 310), *, beside=None):
    """The canvas shows `color` at `at`; with `beside`, another canvas shows its (color, point) in the same frame."""
    def accepted(image):
        return contains_color(image, color, at) and (
            beside is None or contains_color(image, beside[0], beside[1]))
    if not capture_until(scope, name, accepted):
        raise RuntimeError(f'canvas did not render the expected frame in {name}')


def status_ink(image):
    magick = ['magick'] if shutil.which('magick') else ['convert']
    pixels = subprocess.check_output([*magick, str(image), '-gravity', 'southwest',
                                      '-crop', '122x19+7+6', '+repage', '-depth', '8',
                                      'gray:-'], timeout=3)
    ink = bytes(value > 128 for value in pixels)
    return ink if sum(ink) >= 50 else None


APPS_TAB_X = 473
PROBE_TAB_X = 797
# The middle of the ink panel's canvas, beside the Apps view and beside the probe page alike, and the middle of the
# probe page's canvas when that panel is beside it.
PANEL = (1059, 176)
PAGE_MIDDLE = (468, 310)


process = subprocess.Popen([str(binary), '--config', str(config), '--smoke-seconds', '17'],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
try:
    window = wait_window(process)
    subprocess.run(['xdotool', 'windowsize', '--sync', window, '1180', '780'], check=True, timeout=4)
    deadline = time.monotonic() + 4
    while 'page-probe' not in cli('status')['responded']:
        if time.monotonic() >= deadline:
            raise RuntimeError('the executable started but did not send an admitted contribution')
        time.sleep(.08)
    status = capture_until(scope, 'extension-status', status_ink)
    if status is None:
        raise RuntimeError('no readable extension status')
    before = status_ink(status)
    # Beside Apps the panel is the only page mounted, and its guest drew on it.
    expect_canvas(scope, 'extension-panel', '#EB8F1E', PANEL)
    # Beside the probe page the two are mounted together. The panel is still the mount it was: it is shown on both
    # views. A press on the page reaches the page and leaves the panel as it was, and a press on the panel the other
    # way round, so each frame went to the mount it names.
    click(window, PROBE_TAB_X, 27)
    expect_canvas(scope, 'extension-canvas', '#1E8FEB', beside=('#EB8F1E', PANEL))
    click(window, *PAGE_MIDDLE)
    expect_canvas(scope, 'extension-updated', '#1DC961', beside=('#EB8F1E', PANEL))
    click(window, *PANEL)
    expect_canvas(scope, 'extension-both-updated', '#1DC961', beside=('#A03CDC', PANEL))
    # The page stands in its panel: its border and the room around it are 7 points on each side.
    click(window, 77, 153)
    if not capture_until(
            scope, 'extension-status-updated', lambda image: (ink := status_ink(image)) and ink != before):
        raise RuntimeError('the action did not update the status outside the extension page')
    click(window, APPS_TAB_X, 27)
    click(window, PROBE_TAB_X, 27)
    expect_canvas(scope, 'extension-reopened', '#1E8FEB')
    page = cli('page', 'page-probe', 'scope')['page']
    if page['id'] != 'scope' or not page['elements']:
        raise RuntimeError('the live CLI did not return the mounted page')
    pending = cli('run', 'page-probe', 'confirm-test')
    if pending['status'] != 'awaiting-confirmation':
        raise RuntimeError('the CLI bypassed the extension action confirmation')
    if cli('status')['confirmation']['id'] != pending['confirmation']:
        raise RuntimeError('CLI consent was not routed to the desktop owner')
    cli('answer', str(pending['confirmation']), '--refuse')
    if cli('status')['confirmation'] is not None:
        raise RuntimeError('the owner did not retire the refused action')
    grants = ['workspace', 'hosted-page', 'canvas', 'app-control']
    revoked = cli('grant', 'page-probe', *(part for value in grants for part in ('--allow', value)))
    if not revoked['running'] or set(revoked['grants']) != set(grants):
        raise RuntimeError('CLI revocation did not restart the approved plugin with the new grants')
    click(window, APPS_TAB_X, 27)
    deadline = time.monotonic() + 4
    while tomllib.loads(config.read_text()).get('last_workspace') != 'processes':
        if time.monotonic() >= deadline:
            raise RuntimeError('desktop did not save another preference after CLI revocation')
        time.sleep(0.04)
    recorded = tomllib.loads(config.read_text())['plugins']['page-probe']['granted_capabilities']
    if set(recorded) != set(grants):
        raise RuntimeError('desktop preference save overwrote the CLI grants')
    if cli('run', 'page-probe', 'open-settings-test')['status'] != 'delivered':
        raise RuntimeError('the Settings action was not delivered')
    output, errors = process.communicate(timeout=20)
    if process.returncode:
        sys.stderr.buffer.write(errors)
        raise RuntimeError('desktop extension test exited with an application error')
    if not any(json.loads(line).get('ui_state', {}).get('settings_open') is True
               for line in output.decode().splitlines() if line.startswith('{')):
        raise RuntimeError('the admitted extension command did not open native Settings')
    sys.stdout.buffer.write(output)
    print(json.dumps({'hosted_extension_verified': True, 'plugin_cli_owner_verified': True}))
finally:
    if process.poll() is None:
        process.terminate()
        try:
            process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate(timeout=3)
