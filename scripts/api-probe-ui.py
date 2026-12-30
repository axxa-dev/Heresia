#!/usr/bin/env python3
"""Run the interactive probe inside a private compositor with a disposable configuration."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import signal
import sys
import tempfile
import time
import tomllib

from ui_test_support import capture, click, wait_window

probe = 'test'
peer = 'api-test-peer'
root = Path(__file__).resolve().parents[1]
peer_manifest = root / 'crates/heresia-plugins/tests/fixtures' / peer / 'heresia-plugin.toml'
TEST_TAB_X = 800
SECOND_TEST_TAB_X = 840
SETTINGS = (1034, 27)
EXTENSIONS = (184, 404)
PERMISSIONS = (184, 454)


def stage_peer_fixture(package, module, destination):
    metadata = tomllib.loads(peer_manifest.read_text(encoding='utf-8'))
    if destination.name != metadata['id']:
        raise RuntimeError('peer fixture directory must match its manifest ID')
    destination.mkdir(parents=True)
    shutil.copy2(peer_manifest, destination / peer_manifest.name)
    shutil.copy2(module, destination / metadata['service']['file'])
    for name in ('LICENSE', 'NOTICE'):
        shutil.copy2(package / name, destination / name)


def review(binary, source, *, env=None, config=None):
    args = [binary, '--config', config] if config else [binary]
    def cli(*command):
        result = subprocess.run([*args, *command], env=env, text=True, capture_output=True, timeout=8)
        if result.returncode:
            raise RuntimeError(f'plugin setup failed: {command[0]}: {result.stderr.strip()}')
        return json.loads(result.stdout)
    source = source.resolve(strict=True)
    preview = cli('plugin-install', source)
    state = cli('plugin-install', source, '--accept', preview['accept'], '--accept-outside-store-risk')
    assert state['status'] == 'needs-approval' and not state['grants']


def activate(plugin):
    entry, = [row for row in command('plugins') if row['id'] == plugin]
    assert entry['status'] == 'needs-approval' and not entry['running'] and not entry['grants']
    command('approve-plugin', plugin, '--program', entry['digest'])
    caps = [option['id'] for option in entry['permissions']]
    command('grant', plugin, *(part for cap in caps for part in ('--allow', cap)))
    command('enable-plugin', plugin)


def run_isolated(binary, package, captures=None, *, lifecycle=False):
    with tempfile.TemporaryDirectory(prefix='heresia-api-test-') as directory:
        profile = Path(directory)
        (profile / 'runtime').mkdir(mode=0o700)
        env = {'PATH': os.environ['PATH'], 'HOME': directory, 'LANG': 'C.UTF-8',
               'XDG_CONFIG_HOME': str(profile / 'config'), 'XDG_RUNTIME_DIR': str(profile / 'runtime')}
        source = profile / 'packages'
        main = source / probe
        if package is None:
            package = Path(subprocess.check_output(
                [sys.executable, root / 'scripts/package-plugin.py', root / 'plugins/test',
                 '--out', profile / 'built'],
                text=True,
            ).strip())
        if not package.is_dir():
            raise RuntimeError('expected the staged Test package directory')
        shutil.copytree(package, main, symlinks=True)
        metadata = tomllib.loads((main / 'heresia-plugin.toml').read_text(encoding='utf-8'))
        if (metadata['id'], metadata['service']['kind']) != (probe, 'wasm'):
            raise RuntimeError('expected the standalone Test WASM package')
        module = main / metadata['service']['file']
        if not lifecycle:
            stage_peer_fixture(main, module, source / peer)
            review(binary, main, env=env, config=profile / 'settings.toml')
        else:
            # A saved selection from an older host is not permission to recreate its page.
            (profile / 'settings.toml').write_text(
                'last_workspace = "plugin"\nplugin_view = "plugin:test/surface"\n')
        result = subprocess.run([
            'bwrap', '--die-with-parent', '--new-session', '--unshare-net', '--unshare-pid',
            '--unshare-ipc', '--unshare-uts', '--ro-bind', '/', '/', '--dev-bind', '/dev', '/dev',
            '--proc', '/proc', '--tmpfs', '/tmp', '--tmpfs', '/run', '--bind', directory, directory,
            '--', 'gamescope', '--backend', 'headless', '-W', '1180', '-H', '780', '-w', '1180',
            '-h', '780', '--', sys.executable, '-B', str(Path(__file__).resolve()), '--inside',
            binary, directory, 'vulkan',
            *(['--lifecycle'] if lifecycle else []),
        ], env=env, capture_output=True, text=True, timeout=72)
        if captures:
            captures.mkdir(parents=True)
            for image in profile.glob('*.png'):
                shutil.copy2(image, captures / image.name)
        if result.returncode == 0:
            for line in result.stdout.splitlines():
                if line.startswith('{"native_api_probe_verified":'):
                    print(line)
                    return
        failures = [line for line in result.stderr.splitlines()
                    if line.startswith(('RuntimeError:', 'AssertionError:', 'ValueError:',
                                        'subprocess.TimeoutExpired:', 'subprocess.CalledProcessError:'))]
        detail = failures[-1] if failures else 'no completion marker'
        raise RuntimeError(f'native API scenario exit {result.returncode}: {detail}')


if sys.argv[1:2] != ['--inside']:
    arguments = sys.argv[1:]
    lifecycle = arguments[:1] == ['--lifecycle']
    if lifecycle:
        arguments.pop(0)
    if not 1 <= len(arguments) <= 3:
        raise SystemExit(f'Usage: {Path(sys.argv[0]).name} [--lifecycle] DESKTOP [PACKAGE_DIRECTORY [NEW_CAPTURE_DIR]]')
    package = Path(arguments[1]).resolve(strict=True) if len(arguments) >= 2 else None
    captures = Path(arguments[2]) if len(arguments) == 3 else None
    run_isolated(Path(arguments[0]).resolve(strict=True), package, captures, lifecycle=lifecycle)
    raise SystemExit(0)

binary, profile, renderer = Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4]
scope = profile / 'settings.toml'


def command(*args, ok=True):
    result = subprocess.run([binary, '--config', scope, *args], capture_output=True, text=True, timeout=5)
    if ok:
        if result.returncode:
            raise RuntimeError(f'CLI command rejected: {args[0]}: {result.stderr.strip()}')
        return json.loads(result.stdout)
    if not result.returncode:
        raise RuntimeError(f'CLI command unexpectedly succeeded: {args[0]}')
    return result.stderr.strip()


def wait(check, label):
    deadline = time.monotonic() + 3
    while time.monotonic() < deadline:
        try:
            if (result := check()):
                return result
        except RuntimeError:
            pass
        time.sleep(.04)
    raise RuntimeError(f'API result not observed: {label}')


def page():
    return command('page', probe, 'main')['page']


def entries():
    return dict(next(node['pairs'] for node in page()['elements'] if node['k'] == 'fields'))


def page_is_withdrawn(item):
    result = subprocess.run([binary, '--config', scope, 'page', probe, item],
                            text=True, capture_output=True, timeout=5)
    return result.returncode != 0 and 'plugin workspace is unavailable' in result.stderr


def expect(label, predicate):
    wait(lambda: predicate(entries().get(label, '')), label)


def action(name, owner=probe):
    return command('run', owner, name)


def drawing(name, color):
    deadline = time.monotonic() + 4
    magick = ['magick'] if shutil.which('magick') else ['convert']
    attempt = 0
    while time.monotonic() < deadline:
        attempt += 1
        image = capture(profile, f'{name}-{attempt}')
        histogram = subprocess.check_output([*magick, image, '-format', '%c', 'histogram:info:-'],
                                            text=True, timeout=3)
        if color in histogram.upper():
            return
        time.sleep(.06)
    raise RuntimeError(f'canvas did not draw the expected {name} color')


def search(text, submit=True):
    subprocess.run(['xdotool', 'key', 'ctrl+f', 'sleep', '.25',
                    'type', '--clearmodifiers', '--delay', '25', text], check=True, timeout=3)
    if submit:
        subprocess.run(['xdotool', 'key', 'Return'], check=True, timeout=3)


def screen_pixels(image, region):
    magick = ['magick'] if shutil.which('magick') else ['convert']
    return subprocess.check_output([*magick, image, '-crop', region,
                                    '+repage', '-depth', '8', 'rgb:-'], timeout=3)


def spark_pixels(image):
    rgb = screen_pixels(image, '460x110+520+45')
    return sum(r > 190 and 135 < g < 225 and b < 150
               for r, g, b in zip(rgb[::3], rgb[1::3], rgb[2::3]))


def saved():
    return tomllib.loads(scope.read_text())


def workspace_choice(key):
    return key in saved().get('plugins', {}).get(probe, {}).get('workspace_options', [])


def installed_probe():
    return next((row for row in command('plugins') if row['id'] == probe), None)


def wheel(window, count, x=924, y=570):
    subprocess.run(['xdotool', 'mousemove', '--window', window, str(x), str(y),
                    'click', '--repeat', str(abs(count)), '--delay', '36',
                    '5' if count > 0 else '4'], check=True, timeout=4)
    time.sleep(.35)


def plugin_process_tree(window_pid):
    processes = {}
    for task in Path('/proc').iterdir():
        if not task.name.isdecimal():
            continue
        try:
            name = Path(os.readlink(task / 'exe')).name
            if name not in {'heresia', 'heresia-wasm-host', 'heresia-wasm-canvas-host'}:
                continue
            args = (task / 'cmdline').read_bytes().split(b'\0')
            parent = next(line.split()[1] for line in (task / 'status').read_text().splitlines()
                          if line.startswith('PPid:'))
            processes[int(task.name)] = (int(parent), name, args)
        except (OSError, StopIteration):
            pass
    assert Path(os.readlink(f'/proc/{window_pid}/exe')).name == 'heresia-ui'
    desktop_owners = {pid for pid, (parent, name, args) in processes.items()
                      if parent == window_pid and name == 'heresia' and b'owner' in args}
    assert len(desktop_owners) == 1, 'the native UI did not start one headless desktop owner'
    desktop = next(iter(desktop_owners))
    assert not any(parent == desktop and name == 'heresia'
                   for parent, name, _ in processes.values()), 'a second Heresia process owns the workers'
    assert not any(parent == window_pid and name.startswith('heresia-wasm-')
                   for parent, name, _ in processes.values()), 'the window spawned plugin workers'
    return (desktop, {pid: name for pid, (parent, name, _) in processes.items()
                      if parent == desktop and name.startswith('heresia-wasm-')})


def wasm_workers(window_pid, executable=None):
    _, workers = plugin_process_tree(window_pid)
    return {pid for pid, name in workers.items() if executable is None or name == executable}


def assert_owner_shutdown(process):
    def inspect():
        desktop, workers = plugin_process_tree(process.pid)
        return (desktop, workers) if len(workers) == 2 else None

    desktop, workers = wait(inspect, 'two live workers directly beneath the desktop owner')
    capture(profile, 'before-desktop-owner-exit')
    os.kill(desktop, signal.SIGTERM)
    _, stderr = process.communicate(timeout=8)
    assert process.returncode != 0 and b'desktop owner stopped' in stderr.lower(), \
        'the native window did not fail closed after its owner exited'

    def stopped():
        for pid in (desktop, *workers):
            try:
                state = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()[0]
            except FileNotFoundError:
                continue
            if state not in {'Z', 'X', 'x'}:
                return False
        return True

    wait(stopped, 'the exact owner and worker processes stopped')


def native_package_lifecycle(window, owner):
    subprocess.run(['xdotool', 'windowsize', window, '1180', '780'], check=True, timeout=3)
    time.sleep(1.5)
    assert installed_probe() is None
    assert saved()['last_workspace'] == 'processes', 'restored an unavailable plugin workspace'
    assert page_is_withdrawn('surface')
    click(window, *SETTINGS)
    capture(profile, 'install-settings')
    click(window, *EXTENSIONS)
    catalogue = capture(profile, 'install-catalogue')
    click(window, 560, 210)  # Install local extension
    source_form = capture(profile, 'install-input')
    assert screen_pixels(source_form, '550x80+350+135') != screen_pixels(
        catalogue, '550x80+350+135'), 'the install source form did not open'
    subprocess.run(['xdotool', 'type', '--clearmodifiers',
                    str(profile / 'packages' / probe / 'heresia-plugin.toml')],
                   check=True, timeout=3)
    subprocess.run(['xdotool', 'key', 'Return'], check=True, timeout=3)
    time.sleep(.6)
    warning = capture(profile, 'install-warning')
    assert installed_probe() is None
    hold_x, hold_y = '947', '437'
    heading = '610x50+320+141'
    control = '205x44+850+415'
    subprocess.run(['xdotool', 'mousemove', '--window', window, hold_x, hold_y, 'sleep', '.15',
                    'mousedown', '1'], check=True, timeout=3)
    try:
        time.sleep(.8)
        partial = capture(profile, 'install-hold-in-progress')
    finally:
        subprocess.run(['xdotool', 'mouseup', '1'], check=True, timeout=3)
    time.sleep(1.8)
    released = capture(profile, 'install-hold-released-early')
    assert screen_pixels(partial, control) != screen_pixels(released, control), 'hold progress not shown'
    assert screen_pixels(warning, heading) == screen_pixels(released, heading), 'early release advanced terms'
    assert installed_probe() is None and not wasm_workers(owner)
    subprocess.run(['xdotool', 'mousemove', '--window', window, hold_x, hold_y,
                    'sleep', '.15', 'mousedown', '1', 'sleep', '3.2', 'mouseup', '1'], check=True, timeout=6)
    time.sleep(.3)
    license_page = capture(profile, 'install-license')
    assert screen_pixels(license_page, heading) != screen_pixels(warning, heading), 'hold did not open the license'
    click(window, 976, 437)  # The acknowledged warning is no longer reachable.
    still_license = capture(profile, 'install-license-no-back')
    assert screen_pixels(license_page, heading) == screen_pixels(still_license, heading)
    click(window, 443, 397)  # Next, from license to the package notice.
    notice = capture(profile, 'install-notice')
    assert screen_pixels(notice, heading) != screen_pixels(license_page, heading), 'Next did not open the notice'
    click(window, 443, 397)  # Back to the license, not the warning.
    back = capture(profile, 'install-back-to-license')
    assert screen_pixels(back, heading) == screen_pixels(license_page, heading)
    click(window, 443, 397)
    assert installed_probe() is None and not wasm_workers(owner)
    click(window, 520, 397)  # Accept TOS (no plugin permissions).
    entry = wait(installed_probe, 'WASM package installed from Settings')
    shipped_version = tomllib.loads((profile / 'packages' / probe / 'heresia-plugin.toml').read_text())['version']
    assert entry['version'] == shipped_version
    assert entry['status'] == 'needs-approval' and not entry['running'] and not entry['grants']
    assert not wasm_workers(owner)
    capture(profile, 'installed-awaiting-permissions')
    command('enable-plugin', probe, ok=False)
    click(window, 640, 473)  # Review permissions directly from the installed extension card.
    capture(profile, 'permissions-expanded')
    assert installed_probe()['grants'] == []
    click(window, 1020, 379)  # Workspace: a switch is saved as it is changed, and the first one approves the package.
    wait(lambda: installed_probe()['grants'] == ['workspace'], 'the first switch approved exactly what it shows')
    time.sleep(.3)
    capture(profile, 'permissions-first-switch')
    for row in (364, 447):  # Page lifecycle, Device cards.
        click(window, 1020, row)
        time.sleep(.3)
    wheel(window, 35)
    capture(profile, 'permissions-bottom')
    click(window, 1020, 426)  # Search commands, above the peer and host clock imports.
    capture(profile, 'permissions-switched')
    expected = {'workspace', 'hosted-page', 'device-card', 'search-commands'}
    entry = wait(lambda: (row := installed_probe()) and row['status'] == 'disabled' and
                 not row['running'] and set(row['grants']) == expected and row,
                 'host permissions saved without enabling the package')
    assert not wasm_workers(owner)
    click(window, *EXTENSIONS)  # Settings → Extensions.
    capture(profile, 'catalogue-before-enable')
    click(window, 382, 472)  # Enable, separately from permissions.
    entry = wait(lambda: (row := installed_probe()) and row['running'] and row,
                 'the natively approved worker started')
    assert set(entry['grants']) == expected
    wait(lambda: len(wasm_workers(owner, 'heresia-wasm-host')) == 1,
         'one supervised WASM worker without the unapproved canvas capability')
    capture(profile, 'catalogue-worker-running')
    for item in ('main', 'surface', 'second'):
        command('page', probe, item, ok=False)
    click(window, 370, 505)  # Add Test to page before the fixture's first response.
    wait(lambda: page()['id'] == 'main', 'the user opted in to a Test tab')
    wait(lambda: installed_probe()['responded'], 'the opt-in workspace is a real worker response')
    wait(lambda: workspace_choice('add_to_page'), 'the page preference was saved')
    click(window, TEST_TAB_X, 27)  # Open the Test tab created by the opt-in.
    wait(lambda: saved().get('plugin_view') == 'plugin:test/main',
         'the visible Test tab opens the actual workspace')
    capture(profile, 'opened-from-test-tab')
    expect('Host API', lambda text: text.startswith('2 · '))
    assert page()['title'] == 'Test', 'the installed test exposed a different workspace name'
    expect('Effective permissions', lambda text: text == str(len(expected)))
    quick = next(node for node in page()['elements'] if node['k'] == 'card')
    buttons = {button['action']: button for row in quick['c'] if row['k'] == 'row'
               for button in row['c'] if button['k'] == 'button'}
    assert buttons['card-add']['enabled'] and not buttons['read-graph']['enabled']
    assert 'open-canvas' not in buttons
    command('page', probe, 'surface', ok=False)
    search('SPARKLE')
    capture(profile, 'installed-search-command')
    expect('SPARKLE executions', lambda text: text == '1')
    click(window, 78, 203)  # Card add
    expect('Device card', lambda text: text == 'requested')
    click(window, *SETTINGS)
    capture(profile, 'uninstall-catalogue-top')
    previous_worker = wasm_workers(owner)
    assert len(previous_worker) == 1
    click(window, 382, 494)  # Disable
    wait(lambda: (row := installed_probe()) and row['status'] == 'disabled' and
         not row['running'] and not row['responded'] and not wasm_workers(owner),
         'Disable stops the worker without uninstalling the package')
    wait(lambda: not saved()['plugins'][probe]['enabled'], 'disabled state persisted')
    assert set(installed_probe()['grants']) == expected
    command('page', probe, 'main', ok=False)
    disabled_card = capture(profile, 'disabled-worker-stopped')
    click(window, *PERMISSIONS)  # Settings → Permissions.
    click(window, 382, 260)  # Expand Test while it is stopped.
    disabled_review = capture(profile, 'disabled-permissions-review')
    assert screen_pixels(disabled_review, heading) != screen_pixels(disabled_card, heading)
    assert not installed_probe()['running'] and not wasm_workers(owner)
    click(window, *EXTENSIONS)
    click(window, 382, 494)  # Enable after this package has a recorded startup time.
    wait(lambda: (row := installed_probe()) and row['running'] and row['responded'] and
         (workers := wasm_workers(owner)) and len(workers) == 1 and workers.isdisjoint(previous_worker),
         'Enable starts a new WASM worker with the previous approval')
    wait(lambda: saved()['plugins'][probe]['enabled'], 'enabled state persisted')
    assert set(installed_probe()['grants']) == expected
    capture(profile, 'enabled-worker-running')
    assert page()['title'] == 'Test'  # Reading neither closes Settings nor mounts the page.
    capture(profile, 'uninstall-catalogue')
    click(window, 513, 494)  # Manifest
    capture(profile, 'installed-manifest')
    click(window, 369, 186)  # Back to extensions
    click(window, 586, 494)  # Uninstall…
    capture(profile, 'uninstall-confirmation')
    assert installed_probe()['running']
    plugin_root = profile / 'plugins'
    source = profile / 'packages' / probe
    installed = {p.name: p.read_bytes() for p in (plugin_root / probe).iterdir()}
    shipped = {p.name: p.read_bytes() for p in source.iterdir()}
    assert installed.get('.installation'), 'the host did not stamp the reviewed installation'
    assert installed.keys() == shipped.keys() | {'.installation'}, 'unexpected installed files'
    assert all(installed[name] == content for name, content in shipped.items()), 'installed payload differs'
    click(window, 373, 300)  # Uninstall plugin (the storage sentence wraps the text to three lines)
    wait(lambda: installed_probe() is None, 'uninstalled package is no longer discoverable')
    assert probe not in command('status')['running']
    wait(lambda: not wasm_workers(owner), 'the uninstalled WASM worker process exited')
    command('page', probe, 'main', ok=False)
    wait(lambda: saved().get('last_workspace') == 'processes', 'returned to Apps after removing the active plugin view')
    archived, = plugin_root.glob(f'.removed-*/{probe}')
    assert {p.name: p.read_bytes() for p in archived.iterdir()} == installed, 'archive differs from installed package'
    assert not (plugin_root / probe).exists()
    capture(profile, 'uninstalled-catalogue')
    click(window, 1055, 101)  # Close settings and expose the restored Apps workspace.
    capture(profile, 'uninstalled-apps')


process = subprocess.Popen([binary, '--config', scope, '--renderer', renderer, '--smoke-seconds', '60'],
                           stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
try:
    window = wait_window(process)
    if '--lifecycle' in sys.argv[5:]:
        native_package_lifecycle(window, process.pid)
        print(json.dumps({'native_api_probe_verified': True, 'native_package_lifecycle_verified': True}))
        raise SystemExit(0)
    wait(lambda: command('status')['running'] == [], 'package installation did not start the guest')
    activate(probe)
    wait(lambda: set(command('status')['running']) == {probe}, 'one approved guest started')
    wait(lambda: len(wasm_workers(process.pid, 'heresia-wasm-canvas-host')) == 1,
         'the approved canvas guest runs in the dedicated host beneath the headless owner')
    wait(lambda: installed_probe()['responded'], 'the native guest published its contributions')
    for item, key in [('main', 'add_to_page'), ('surface', 'add_canvas_page'), ('second', 'add_second_page')]:
        command('page', probe, item, ok=False)
        refused = 'change workspace visibility in native Settings'
        assert refused in command('set', probe, key, 'true', ok=False)
        assert refused in command('call', json.dumps({
            'command': 'set', 'plugin': probe, 'setting': key, 'value': 'true',
        }), ok=False)
        command('page', probe, item, ok=False)
    assert 'page-event' not in command('commands')
    action_unregistered = ('open-canvas', 'page-add', 'page-open')
    for name in action_unregistered:
        command('run', probe, name, ok=False)
    click(window, *SETTINGS)
    click(window, *EXTENSIONS)
    capture(profile, 'workspace-options-off')
    click(window, 370, 487)  # Add Test Canvas to page.
    wait(lambda: command('page', probe, 'surface')['page']['id'] == 'surface', 'native canvas opt-in')
    wait(lambda: workspace_choice('add_canvas_page'), 'canvas opt-in saved')
    command('page', probe, 'main', ok=False)
    command('page', probe, 'second', ok=False)
    click(window, TEST_TAB_X, 27)
    wait(lambda: saved().get('plugin_view') == 'plugin:test/surface', 'native Canvas tab')
    drawing('canvas-base', '#092533')
    click(window, 590, 155)
    drawing('canvas-activation', '#64E797')
    subprocess.run(['xdotool', 'key', 'Return'], check=True, timeout=3)
    click(window, *SETTINGS)
    capture(profile, 'canvas-opted-in')
    click(window, 370, 487)  # Revoke while Canvas was selected.
    wait(lambda: page_is_withdrawn('surface'), 'canvas opt-out removes the page')
    wait(lambda: saved().get('last_workspace') == 'processes', 'closed canvas leaves a real workspace')
    capture(profile, 'canvas-opted-out')
    click(window, 370, 444)  # Add Test to page independently.
    wait(lambda: page()['id'] == 'main', 'Add Test to page published the workspace')
    wait(lambda: workspace_choice('add_to_page'), 'the page preference was saved')
    capture(profile, 'catalogue-opted-in')
    click(window, TEST_TAB_X, 27)  # Use the visible Test tab, not a duplicate Settings shortcut.
    wait(lambda: saved().get('plugin_view') == 'plugin:test/main', 'Test is visibly reachable')
    expect('Host API', lambda text: text.startswith('2 · '))
    time.sleep(.25)
    baseline = capture(profile, 'test-workspace')
    def graph_samples():
        for node in page()['elements']:
            if node['k'] == 'card':
                for child in node['c']:
                    if child['k'] == 'sparkline' and child['label'] == 'Live process count':
                        return child['values']
        return []
    assert not graph_samples(), 'no graph data was fabricated before requesting a sample'
    click(window, 74, 231)
    wait(lambda: (samples := graph_samples()) and samples[-1] > 0, 'live process count')
    capture(profile, 'test-live-graph')
    time.sleep(1.6)
    click(window, 74, 231)
    wait(lambda: len(graph_samples()) >= 2, 'a second real collection sample')
    search('SPARK')
    expect('SPARKLE executions', lambda text: text == '0')
    subprocess.run(['xdotool', 'key', 'Escape'], check=True, timeout=3)
    search('sPaRkLe', submit=False)
    expect('SPARKLE executions', lambda text: text == '0')
    subprocess.run(['xdotool', 'key', 'Return', 'sleep', '.10'], check=True, timeout=3)
    sparks = capture(profile, 'search-sparkle-active')
    if spark_pixels(sparks) < spark_pixels(baseline) + 60:
        raise RuntimeError('no bounded golden sparks observed in the native compositor')
    expect('SPARKLE executions', lambda text: text == '1')
    time.sleep(.75)
    settled = capture(profile, 'search-sparkle-finished')
    if spark_pixels(settled) >= spark_pixels(baseline) + 60:
        raise RuntimeError('search sparks did not clear after their lifetime')
    action('service')
    expect('Service checks', lambda text: text == 'blocked or peer not running')
    expect('Page lifecycle', lambda text: all(event in text.split(', ') for event in
           ('open', 'close', 'resize', 'focus', 'canvas-resize', 'activate-pointer', 'activate-keyboard')))
    expect('Observed processes', lambda text: text.isdecimal() and int(text) > 0)
    click(window, *SETTINGS)
    wheel(window, 1)
    capture(profile, 'before-second-page-choice')
    click(window, 370, 529)  # Add second test page.
    wait(lambda: command('page', probe, 'second')['page']['id'] == 'second', 'second page opted in')
    expect('Second page', lambda text: text == 'requested')
    click(window, SECOND_TEST_TAB_X, 27)
    wait(lambda: saved().get('plugin_view') == 'plugin:test/second', 'real second tab opened')
    expect('Second page', lambda text: text == 'opened')
    capture(profile, 'dynamically-opened-page')
    click(window, *SETTINGS)
    wheel(window, 1)
    capture(profile, 'before-second-page-revoke')
    click(window, 370, 529)
    wait(lambda: page_is_withdrawn('second'), 'second page revoked')
    expect('Second page', lambda text: text == 'not present')
    click(window, TEST_TAB_X, 27)
    wait(lambda: saved().get('plugin_view') == 'plugin:test/main', 'returned to visible Test tab')
    click(window, 78, 203)  # Card add
    expect('Device card', lambda text: text == 'requested')
    action('navigate')
    wait(lambda: saved().get('last_workspace') == 'resources', 'Performance for card selection')
    click(window, 25, 27)
    subprocess.run(['xdotool', 'key', 'ctrl+f', 'sleep', '.15',
                    'type', '--clearmodifiers', 'WASM test device'], check=True, timeout=3)
    time.sleep(.35)
    capture(profile, 'filtered-device-card')
    click(window, 62, 98)
    time.sleep(.35)
    capture(profile, 'selected-device-card')
    expect('Device card', lambda text: text == 'selected')
    subprocess.run(['xdotool', 'key', 'Escape'], check=True, timeout=3)
    click(window, TEST_TAB_X, 27)
    wait(lambda: saved().get('plugin_view') == 'plugin:test/main', 'returned from Performance')
    action('card-remove')
    expect('Device card', lambda text: text == 'not present')
    action('settings')
    expect('Setting value', lambda text: text == 'true')
    action('setting-kinds')
    expect('Setting kinds', lambda text: text == 'test value · 7 · second')
    action('invalid-setting')
    action('echo')
    expect('Setting kinds', lambda text: text == 'test value · 7 · second')
    attempt = action('confirm')['confirmation']
    command('answer', str(attempt), '--refuse')
    expect('Confirmed actions', lambda text: text == '0')
    attempt = action('confirm')['confirmation']
    command('answer', str(attempt), '--accept')
    expect('Confirmed actions', lambda text: text == '1')
    command('answer', str(attempt), '--accept', ok=False)
    action('panel')
    wait(lambda: saved().get('last_workspace') == 'resources', 'side panel opens in Performance')
    capture(profile, 'plugin-performance-panel')
    expect('Last panel event', lambda text: text == 'panel: 1 active placements')
    action('panel')
    review(binary, profile / 'packages' / peer, config=scope)
    activate(peer)
    wait(lambda: set(command('status')['running']) == {probe, peer}, 'private service fixture started')
    action('service')
    expect('Service checks', lambda text: text == 'reply, rejected route, publication, unsubscribe, cancellation')
    expect('Test secret', lambda text: text == 'not set')
    command('set', probe, 'probe_secret', '"isolated-value"', ok=False)
    action('select')
    wait(lambda: saved().get('last_workspace') == 'processes', 'navigate to Apps')
    expect('Selection event', lambda text: text == 'process')
    action('navigate')
    wait(lambda: saved().get('last_workspace') == 'resources', 'navigate to Performance')
    click(window, TEST_TAB_X, 27)
    wait(lambda: saved().get('plugin_view') == 'plugin:test/main', 'returned from Performance')
    action('open-settings')
    subprocess.run(['xdotool', 'key', 'Escape'], check=True, timeout=3)
    action('refresh')
    retained = {'workspace', 'service-bridge'}
    command('grant', probe, *(part for cap in sorted(retained) for part in ('--allow', cap)))
    wait(lambda: len(wasm_workers(process.pid, 'heresia-wasm-host')) == 2
         and not wasm_workers(process.pid, 'heresia-wasm-canvas-host'),
         'revoking canvas retires its worker and starts the non-canvas host')
    wait(lambda: 'main' == page()['id'], 'workspace after revocation')
    search('SPARKLE')
    expect('SPARKLE executions', lambda text: text == '0')
    # The search icon: the window's 8 px padding, the 156 px of window buttons and a 3 px gap, and
    # half of its own 34 px, in from the right edge of the 1180 px window.
    click(window, 1180 - 8 - 156 - 3 - 17, 27, button=3)
    time.sleep(.3)
    capture(profile, 'search-menu')
    click(window, 860, 76)
    wait(lambda: saved().get('typing_opens_search') is True, 'typing preference saved from Search menu')
    command('page', probe, 'surface', ok=False)
    action('service')
    expect('Service checks', lambda text: text == 'blocked or peer not running')
    expect('Observed processes', lambda text: text == '0')
    command('grant', probe, '--allow', 'workspace', '--allow', 'service-bridge', '--allow', 'process-data')
    expect('Observed processes', lambda text: text.isdecimal() and int(text) > 0)
    command('grant', peer)
    action('service')
    expect('Service checks', lambda text: text == 'blocked or peer not running')
    command('grant', probe)
    assert probe in command('status')['running']
    command('page', probe, 'main', ok=False)
    command('disable-plugin', probe)
    assert probe not in command('status')['running']
    command('enable-plugin', probe)
    assert_owner_shutdown(process)
    print(json.dumps({'native_api_probe_verified': True, 'desktop_owner_shutdown_verified': True}))
finally:
    if process.poll() is None:
        process.terminate()
    try:
        process.communicate(timeout=3)
    except subprocess.TimeoutExpired:
        process.kill()
        process.communicate(timeout=3)
