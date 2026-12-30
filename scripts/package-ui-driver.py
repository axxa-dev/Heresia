#!/usr/bin/env python3
"""Exercise a reviewed WASM package with process actions in runtime-smoke's private desktop."""
import json
from pathlib import Path
import subprocess
import shutil
import sys
import time
import tomllib
from ui_test_support import capture, wait_window

binary, scope, renderer, package, digest = sys.argv[1:]
scope, package = Path(scope), Path(package)
config = scope / 'settings.toml'
config.write_text(f'renderer = {json.dumps(renderer)}\n', encoding='utf-8')
manifest = tomllib.loads((package / 'heresia-plugin.toml').read_text(encoding='utf-8'))
if manifest['service']['kind'] != 'wasm':
    raise SystemExit('the process-action scenario requires a WASM package')
plugin = manifest['id']
commands = [binary, '--config', str(config)]


def cli(*args, reject=False):
    p = subprocess.run([*commands, *args], text=True, capture_output=True, timeout=9)
    if (p.returncode != 0) != reject:
        raise RuntimeError(f'unexpected status for {args[0]}: {p.returncode}')
    return None if reject else json.loads(p.stdout)


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


review = cli('plugin-install', str(package))
require(review['accept'] == digest and review['id'] == plugin and not review['verified_store'], 'review changed')
require(cli('plugins') == [], 'review had a side effect')
cli('plugin-install', str(package), '--accept', digest, reject=True)
installed = cli('plugin-install', str(package), '--accept', digest, '--accept-outside-store-risk')
require(installed['grants'] == [] and installed['status'] == 'needs-approval', 'install bypassed review')
row, = cli('plugins')
require(not row['enabled'] and not row['approved'], 'unexpected automatic enablement')
cli('enable-plugin', plugin, reject=True)
cli('approve-plugin', plugin, '--program', row['digest'])
for setting in row['settings']:
    if setting['secret']:
        cli('set', plugin, setting['key'], 'rejected-test-input', reject=True)
allowed = {'process-data', 'process-menu', 'process-column', 'inspector-tab', 'status', 'notifications',
           'network', 'executable-read', 'storage'}
permissions = set(review['permissions'])
require(permissions <= allowed, 'unexpected permissions in process action package')
cli('grant', plugin, *(arg for perm in sorted(permissions) for arg in ('--allow', perm)))
cli('enable-plugin', plugin)
process = subprocess.Popen([*commands, '--smoke-seconds', '24'], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
try:
    window = wait_window(process)
    subprocess.run(['xdotool', 'windowsize', window, '1180', '780'], check=True, timeout=4)
    until = time.monotonic() + 9
    while plugin not in cli('status')['responded']:
        require(time.monotonic() < until, 'WASM worker did not answer the real owner')
        time.sleep(0.1)
    time.sleep(0.6)
    actions = {a.get('executable'): a['id'] for a in review['actions']}
    for kind in ('hash', 'upload'):
        action = actions[kind]
        cli('run', plugin, action, reject=True)
        request = cli('run-file', plugin, action, binary)
        pending = cli('status')['confirmation']
        require(request['status'] == 'awaiting-confirmation' and pending['id'] == request['confirmation']
                and pending['action'] == action and pending['plugin'] == plugin, 'confirmation not bound to action')
        require(('one upload' in pending['prompt']) == (kind == 'upload'), 'wrong file authorization')
        time.sleep(0.4)
        capture(scope, f'package-{kind}')
        if kind == 'hash':
            cli('open-link', f'heresia://store/{plugin}')
            require(cli('status')['confirmation'] == pending, 'a Store link dismissed confirmation')
        cli('answer', str(pending['id']), '--refuse')
        require(cli('status')['confirmation'] is None, 'refusal left a pending action')
        cli('answer', str(pending['id']), '--refuse', reject=True)
        if kind == 'hash':
            # The close mark appears only once the confirmation has yielded to Settings.
            deadline = time.monotonic() + 5
            for attempt in range(25):
                time.sleep(0.2)
                frame = capture(scope, f'package-entry-{attempt}')
                command = ['magick'] if shutil.which('magick') else ['convert']
                pixels = subprocess.check_output([*command, str(frame), '-crop', '28x54+1042+66',
                                                  '+repage', '-depth', '8', 'rgb:-'], timeout=3)
                if sum(r > 140 and r > g + 35 and r > b + 35
                       for r, g, b in zip(pixels[::3], pixels[1::3], pixels[2::3])) >= 8:
                    frame.replace(scope / 'package-settings.png')
                    break
                require(time.monotonic() < deadline, 'deferred Store selection never opened Settings')
            else:
                raise RuntimeError('missing Settings after refusal')
            subprocess.run(['xdotool', 'key', 'Escape'], check=True, timeout=4)
            time.sleep(0.3)
    cli('disable-plugin', plugin)
    cli('plugin-remove', plugin, '--yes')
    require(cli('plugins') == [], 'removal did not clear the catalog')
    output, _ = process.communicate(timeout=28)
    require(process.returncode == 0, 'owned application did not exit normally')
    states = [json.loads(line)['ui_state'] for line in output.splitlines() if line.startswith(b'{') and b'"ui_state"' in line]
    require(states and not states[-1]['settings_open'] and not states[-1]['plugins_running'],
            'a dialog or worker remained active after removal')
    sys.stdout.buffer.write(output)
    print(json.dumps({'process_package_verified': True}))
finally:
    if process.poll() is None:
        process.terminate()
        try:
            process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate(timeout=3)
