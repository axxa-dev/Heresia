#!/usr/bin/env python3
"""Owned GUI scenario against a test-only API. runtime-smoke masks host /run and /tmp."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import tomllib

sys.path.insert(0, str(Path(__file__).resolve().parent))
from container_engine_fixture import EngineFixture, RUNNING, STOPPED
from ui_test_support import wait_window, click as pointer_click, capture as screenshot

binary, scope, renderer = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
runtime = Path(os.environ['XDG_RUNTIME_DIR'])
docker = None
engine = None
process = None
# At 1180×780 the shared confirmation footer is centered on the longer caution.
FIRST_ROW = (70, 145)
CONFIRM = (718, 442)
CONTAINERS_TAB = (741, 27)
APPS_TAB = (537, 27)
MENU_ACTIONS = {'start': 168, 'stop': 201, 'restart': 234}


def capture(name):
    screenshot(scope, name)


try:
    config = scope / 'container-settings.toml'
    # Docked, the Properties stay beside the list, so the row and its menu remain under the pointer.
    config.write_text(f'renderer = {json.dumps(renderer)}\ninspector_placement = "docked"\n'
                      '[plugins.containers]\nenabled = false\n')
    docker = EngineFixture(runtime / 'docker.sock', empty=True)
    process = subprocess.Popen([str(binary), '--config', str(config), '--renderer', renderer, '--smoke-seconds', '35'],
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    window = wait_window(process)
    subprocess.run(['xdotool', 'windowsize', window, '1180', '780'], check=True, timeout=3)
    time.sleep(0.4)

    def click(x, y, button=1):
        pointer_click(window, x, y, button)

    def menu_action(action, evidence=False):
        click(*FIRST_ROW, 3)
        # The context menu opens on the next frame; clicking before it is drawn hits the table instead.
        time.sleep(0.35)
        if evidence:
            capture('container-menu')
        click(114, MENU_ACTIONS[action])

    def saved():
        return tomllib.loads(config.read_text())

    def wait_saved(check, message, seconds=5):
        deadline = time.monotonic() + seconds
        while not check(saved()):
            if time.monotonic() >= deadline:
                raise RuntimeError(message)
            time.sleep(0.05)

    # The first click can land while the freshly resized window is still settling; navigating twice is harmless.
    for attempt in range(3):
        click(*CONTAINERS_TAB)
        try:
            wait_saved(lambda s: s.get('last_workspace') == 'containers',
                       'Containers is not reachable without a plugin', seconds=4)
            break
        except RuntimeError:
            if attempt == 2:
                raise
    deadline = time.monotonic() + 8
    while not any(method == 'GET' and '/containers/json' in path for method, path in docker.events):
        if time.monotonic() >= deadline:
            raise RuntimeError('default discovery missed the healthy empty Docker fixture')
        time.sleep(0.02)
    capture('containers-empty-docker')
    click(148, 69)
    capture('containers-podman-unavailable')
    podman_endpoint = runtime / 'podman' / 'podman.sock'
    podman_endpoint.parent.mkdir()
    engine = EngineFixture(podman_endpoint)
    deadline = time.monotonic() + 8
    while not any(method == 'GET' and '/containers/json' in path for method, path in engine.events):
        if time.monotonic() >= deadline:
            raise RuntimeError('inventory never reached the owned fixture; no control clicks permitted')
        time.sleep(0.02)
    time.sleep(0.6)
    capture('containers')
    click(*FIRST_ROW)
    deadline = time.monotonic() + 6
    while not all(any(method == 'GET' and f'/containers/{RUNNING}/{resource}' in path
                      for method, path in engine.events) for resource in ['stats?', 'top?', 'json']):
        if time.monotonic() >= deadline:
            raise RuntimeError('selecting the recovered Podman row did not read its details')
        time.sleep(0.02)
    time.sleep(0.3)
    capture('container-selected')
    menu_action('restart', evidence=True)
    capture('container-confirmation')
    subprocess.run(['xdotool', 'key', 'Escape'], check=True, timeout=3)
    time.sleep(0.2)
    capture('container-cancelled')
    if any(method == 'POST' for method, _ in engine.events):
        raise RuntimeError('a container command ran without confirmation')
    expected_posts = []
    for action, state, name in [
        ('stop', 'exited', 'container-stopped'),
        ('start', 'running', 'container-started'),
        ('restart', 'running', 'container-restarted'),
    ]:
        menu_action(action)
        capture(f'confirm-{action}')
        if len([event for event in engine.events if event[0] == 'POST']) != len(expected_posts):
            raise RuntimeError('control ran before its confirmation button')
        click(*CONFIRM)
        expected_posts.append(f'/v1.43/containers/{RUNNING}/{action}' + ('' if action == 'start' else '?t=5'))
        deadline = time.monotonic() + 6
        while True:
            with engine.lock:
                posts = [path for method, path in engine.events if method == 'POST']
                last_post = max((index for index, event in enumerate(engine.events) if event[0] == 'POST'), default=-1)
                readback = any(method == 'GET' and '/containers/json' in path for method, path in engine.events[last_post + 1:])
                reached = engine.rows[RUNNING]['State'] == state
            if posts == expected_posts and readback and reached:
                break
            if time.monotonic() >= deadline:
                raise RuntimeError(f'confirmed {action} was not executed and read back exactly once: {posts}')
            time.sleep(0.02)
        time.sleep(0.5)
        capture(name)
        if action == 'stop':
            # The notification button floats in the page's corner under the bar's right end
            # while the result of the control is still listed.
            click(1153, 81)
            capture('container-notifications')
            click(100, 650)
    with engine.lock:
        if engine.rows[STOPPED]['State'] != 'exited':
            raise RuntimeError('a different container was affected')
    click(*APPS_TAB)
    wait_saved(lambda s: s.get('last_workspace') == 'processes', 'Apps did not reopen')
    with engine.lock:
        engine.pid_mode = 'host'
        engine.network_mode = 'host'
    click(*CONTAINERS_TAB)
    wait_saved(lambda s: s.get('last_workspace') == 'containers', 'Containers did not reopen')
    click(*FIRST_ROW)
    time.sleep(0.8)
    capture('container-shared-namespace')
    output, errors = process.communicate(timeout=40)
    if process.returncode:
        raise RuntimeError('container workspace exited with an error')
    print(output.decode(errors='replace'), end='')
    process = subprocess.Popen([str(binary), '--config', str(config), '--renderer', renderer, '--smoke-seconds', '4'],
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    wait_window(process)
    time.sleep(1.5)
    capture('container-restored')
    output, errors = process.communicate(timeout=10)
    if process.returncode:
        raise RuntimeError('restored container workspace failed')
    states = [json.loads(line).get('ui_state', {}) for line in output.decode().splitlines() if line.startswith('{')]
    if not any(state.get('container_rows') == 2 and state.get('container_engines') == ['Docker', 'Podman']
               for state in states):
        raise RuntimeError('reopened workspace did not collect both local engines and the recovered inventory')
    print(output.decode(errors='replace'), end='')
    if [path for method, path in engine.events if method == 'POST'] != expected_posts:
        raise RuntimeError('navigation or restart replayed a control command')
    if any(method == 'POST' for method, _ in docker.events):
        raise RuntimeError('a Podman action reached the other engine')
    print(json.dumps({'container_inventory_verified': True, 'cancel_verified': True,
                      'container_controls_verified': True, 'container_restart_verified': True,
                      'builtin_without_plugin_verified': True, 'default_discovery_recovered': True,
                      'engine_fixture': True}))
finally:
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate(timeout=3)
    if engine is not None:
        engine.close()
    if docker is not None:
        docker.close()
