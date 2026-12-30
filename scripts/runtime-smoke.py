#!/usr/bin/env python3
"""Linux native renderer smoke checks in a private headless compositor/PID namespace.

No user desktop capture or process data: the application sees only its test namespace.
Requires gamescope, bwrap and GPU device access. Does not install or change system settings.
Capture modes additionally require xdotool, gamescopectl and ImageMagick.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time
import sys

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--binary', type=Path, required=True)
parser.add_argument('--renderer', choices=['vulkan', 'opengl', 'software'], required=True)
parser.add_argument('--capture', action='store_true')
parser.add_argument('--views', action='store_true', help='exercise navigation and capture each owned page')
parser.add_argument('--containers', action='store_true', help='exercise the built-in workspace against a private container API fixture')
parser.add_argument('--demo', action='store_true', help='exercise the read-only native preview')
parser.add_argument('--reference', action='store_true', help='capture the native layout at the supplied visual reference size')
parser.add_argument('--extensions', action='store_true', help='exercise hosted pages, cards, global status and a native canvas')
parser.add_argument('--parity', action='store_true', help='exercise the App actions menu, the quick graph drag, the slime choice and the About page')
parser.add_argument('--notices', action='store_true', help='exercise the notification panel outside the window (also needs yad, xwininfo and xprop)')
parser.add_argument('--graphs', action='store_true', help='exercise the graph columns, a graph put in the page and one in a window of its own (also needs xwininfo, xvfb-run and ImageMagick import)')
parser.add_argument('--history', action='store_true', help='exercise the recorded history: the plots over five minutes, the processes of a past time, the recorder with no window and the command that reads the record')
parser.add_argument('--process-package', type=Path, help='test a reviewed process-action WASM package in a disposable, offline profile')
parser.add_argument('--accept-test-package', help='accept this exact package digest and its outside-Store risk for the isolated test only')
args = parser.parse_args()
if bool(args.process_package) != bool(args.accept_test_package):
    parser.error('the package and its explicit test-only acceptance are both required')
if sum((bool(args.process_package), args.capture, args.views, args.containers, args.reference, args.extensions, args.notices, args.graphs, args.history, args.parity, args.demo)) > 1:
    parser.error('choose one capture scenario')
interactive = bool(args.process_package) or args.views or args.containers or args.reference or args.extensions or args.notices or args.graphs or args.history or args.parity or args.demo
visible = interactive or args.capture
for tool in ['bwrap', 'gamescope'] + (['xdotool', 'gamescopectl'] if visible else []) + (['yad', 'xwininfo', 'xprop'] if args.notices else []) + (['xwininfo', 'xvfb-run', 'import'] if args.graphs else []):
    if not shutil.which(tool):
        parser.error(f'{tool} is required; nothing was installed')
if visible and not any(shutil.which(tool) for tool in ('identify', 'magick')):
    parser.error('ImageMagick identify (or magick) is required for pixel verification')
binary = args.binary.resolve(strict=True)
scope = Path(tempfile.mkdtemp(prefix='heresia-render-check-'))
for directory in ['home', 'runtime']:
    (scope / directory).mkdir(mode=0o700)
app_command = [str(binary), '--config', str(scope/'settings.toml'), '--renderer', args.renderer, '--smoke-seconds', '5']
if args.demo:
    app_command = [sys.executable, str(Path(__file__).with_name('ui_test_support.py').resolve()),
                   '--demo', str(binary), str(scope), args.renderer]
elif args.process_package:
    app_command = [sys.executable, str(Path(__file__).with_name('package-ui-driver.py').resolve()),
                   str(binary), str(scope), args.renderer, str(args.process_package.resolve(strict=True)),
                   args.accept_test_package]
elif interactive:
    driver = ('reference-ui-driver.py' if args.reference else 'container-ui-driver.py' if args.containers
              else 'extension-ui-driver.py' if args.extensions
              else 'notice-panel-ui-driver.py' if args.notices
              else 'graph-widget-ui-driver.py' if args.graphs
              else 'history-ui-driver.py' if args.history
              else 'parity-ui-driver.py' if args.parity else 'ui-driver.py')
    app_command = [sys.executable, str(Path(__file__).with_name(driver).resolve()), str(binary), str(scope), args.renderer]
elif args.capture:
    app_command = [sys.executable, str(Path(__file__).with_name('ui_test_support.py').resolve()), str(binary), str(scope), args.renderer]
width, height = ('1568', '880') if args.reference else ('1180', '780')
command = [
    'bwrap', '--die-with-parent', '--new-session', '--unshare-net', '--unshare-pid',
    '--unshare-ipc', '--unshare-uts', '--ro-bind', '/', '/', '--dev-bind', '/dev', '/dev',
    '--proc', '/proc', '--tmpfs', '/tmp', '--bind', str(scope), str(scope),
    *(['--tmpfs', '/run'] if args.process_package or args.containers or args.demo or args.extensions or args.notices else []),
    '--', 'gamescope', '--backend', 'headless', '-W', width, '-H', height,
    '-w', width, '-h', height, '--', *app_command,
]
environment = {
    'HOME': str(scope / 'home'), 'XDG_RUNTIME_DIR': str(scope / 'runtime'),
    'PATH': os.environ.get('PATH', '/usr/bin:/bin'), 'LANG': 'C.UTF-8',
}
started = time.monotonic()
process = subprocess.Popen(command, env=environment, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
try:
    out, err = process.communicate(timeout=150 if args.parity or args.history else 95 if args.views else 65 if interactive else 45)
except subprocess.TimeoutExpired:
    os.killpg(process.pid, signal.SIGTERM)
    try:
        out, err = process.communicate(timeout=3)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        out, err = process.communicate()
    print(json.dumps({'renderer':args.renderer,'verified':False,'reason':'owned runtime timed out'}))
    raise SystemExit(1)
measurements = []
for line in out.decode(errors='replace').splitlines():
    try:
        item = json.loads(line)
        if isinstance(item, dict):
            measurements.append(item)
    except ValueError:
        pass
capture = scope / 'frame.png'
verified = process.returncode == 0 and any(item.get('snapshot_sequence', 0) > 0 for item in measurements)
verified = verified and any(item.get('graphics_driver', '').lower() == args.renderer for item in measurements)
if args.capture:
    verified = verified and capture.is_file()
expected_views = ['processes', 'group-collapsed', 'group-expanded', 'processes-flat',
                  'selection-details-automatic', 'process-context-menu', 'context-dismissed',
                  'performance-cpu', 'performance-memory', 'performance-sidebar-hidden',
                  'device-customization', 'services', 'toolbar-context-menu', 'toolbar-graphs',
                  'preferences-dark', 'preferences-light', 'preferences-saved', 'settings-closed',
                  'inspector-modules', 'inspector-threads', 'inspector-handles', 'apps-tools-menu',
                  'plugins-catalog', 'inspector-after-plugin-settings',
                  'preferences-scale-before', 'preferences-scale-preview',
                  'search-compact-open', 'search-compact-docked', 'restored-apps']
if args.views:
    verified = verified and all((scope/f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(item.get('captured_views') == len(expected_views) and item.get('preferences_save_verified') is True for item in measurements)
    verified = verified and any(item.get('navigation_restart_verified') is True for item in measurements)
    verified = verified and any(item.get('empty_plugin_catalog_verified') is True for item in measurements)
if args.containers:
    expected_views = ['containers-empty-docker', 'containers-podman-unavailable',
                      'containers', 'container-selected', 'container-confirmation', 'container-cancelled',
                      'confirm-stop', 'container-stopped', 'confirm-start', 'container-started',
                      'confirm-restart', 'container-restarted', 'container-restored', 'container-shared-namespace',
                      'container-notifications']
    verified = verified and all((scope/f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(all(item.get(check) is True for check in (
        'container_inventory_verified', 'cancel_verified', 'container_controls_verified',
        'container_restart_verified', 'builtin_without_plugin_verified', 'default_discovery_recovered',
    )) for item in measurements)
if args.reference:
    expected_views = ['reference-before', 'reference-menu', 'reference-layout', 'reference-inspection',
                      'reference-settings', 'reference-diagnostics', 'reference-resized']
    verified = verified and all((scope / f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(item.get('reference_capture_verified') is True
                                and item.get('pure_black_pixels_verified') is True
                                and item.get('window_resize_verified') is True for item in measurements)
if args.process_package:
    expected_views = ['package-hash', 'package-settings', 'package-upload']
    verified = verified and all((scope / f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(item.get('process_package_verified') is True for item in measurements)
if args.extensions:
    expected_views = ['extension-status', 'extension-canvas', 'extension-updated',
                      'extension-status-updated', 'extension-reopened']
    verified = verified and all((scope / f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(item.get('hosted_extension_verified') is True
                                and item.get('plugin_cli_owner_verified') is True for item in measurements)
if args.parity:
    expected_views = next((item['parity_views'] for item in measurements if 'parity_views' in item), [])
    verified = verified and bool(expected_views) and all((scope / f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(item.get('parity_verified') is True for item in measurements)
if args.notices:
    expected_views = ['notice-inside', 'notice-window-forward', 'notice-panel-alone']
    verified = verified and all((scope / f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(item.get('notice_panel_verified') is True for item in measurements)
if args.graphs:
    expected_views = ['graphs-pinned', 'graphs-over-the-page', 'graphs-in-the-page', 'graphs-detached',
                      'graph-widget-alone', 'graph-widget-joining']
    verified = verified and all((scope / f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(item.get('graph_widget_verified') is True for item in measurements)
    verified = verified and any(item.get('graph_widget_alone_verified') is True for item in measurements)
if args.history:
    expected_views = ['history-five-minutes', 'history-interval', 'history-second-window']
    verified = verified and all((scope / f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(item.get('history_verified') is True for item in measurements)
if args.demo:
    expected_views = ['demo-apps', 'demo-expanded', 'demo-jump-selected', 'demo-devices-quick',
                      'demo-device-selected', 'demo-containers', 'demo-search-open', 'demo-search-docked']
    verified = verified and all((scope / f'{name}.png').is_file() for name in expected_views)
    verified = verified and any(item.get('ui_state', {}).get('demo') is True for item in measurements)
result = {'renderer':args.renderer,'verified':verified,'exit_code':process.returncode,'elapsed_seconds':round(time.monotonic()-started,3),'views_directory':str(scope) if interactive else None,'measurements':measurements}
if capture.is_file():
    result['capture'] = str(capture)
if interactive:
    result['views'] = [str(scope/f'{name}.png') for name in expected_views if (scope/f'{name}.png').is_file()]
if not verified:
    # Headless logs contain only owned test/compositor context, not host process snapshots.
    result['diagnostic'] = err.decode(errors='replace')[-4000:]
print(json.dumps(result))
raise SystemExit(0 if verified else 1)
