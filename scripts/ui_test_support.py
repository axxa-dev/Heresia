"""Shared checks for an owned application in the private test compositor."""
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import time


def wait_window(process, timeout=15, *, title='^Heresia$'):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError('owned application exited before its window appeared')
        found = subprocess.run(['xdotool', 'search', '--onlyvisible', '--name', title],
                               capture_output=True, text=True, timeout=2)
        owned = []
        for window in found.stdout.split():
            owner = subprocess.run(['xdotool', 'getwindowpid', window], capture_output=True,
                                   text=True, timeout=2)
            if owner.returncode == 0 and owner.stdout.strip() == str(process.pid):
                owned.append(window)
        if len(owned) == 1:
            return owned[0]
        if len(owned) > 1:
            raise RuntimeError('ambiguous owned application window')
        time.sleep(0.05)
    raise RuntimeError('owned application window did not become observable')


def click(window, x, y, button=1):
    subprocess.run(['xdotool', 'mousemove', '--window', window, str(x), str(y)], check=True, timeout=3)
    time.sleep(0.15)
    subprocess.run(['xdotool', 'click', str(button)], check=True, timeout=3)
    time.sleep(0.25)


class BlankFrame(RuntimeError):
    pass


def capture(scope, name):
    image = Path(scope) / f'{name}.png'
    if image.exists():
        raise RuntimeError('capture names must be unique; stale images are not evidence')
    subprocess.run(['gamescopectl', 'screenshot', str(image)], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=3)
    deadline = time.monotonic() + 4
    while time.monotonic() < deadline:
        if image.is_file() and image.stat().st_size >= 12:
            with image.open('rb') as stream:
                stream.seek(-12, 2)
                if stream.read() == b'\x00\x00\x00\x00IEND\xaeB\x60\x82':
                    break
        time.sleep(0.02)
    else:
        raise RuntimeError('compositor screenshot did not finish')
    identify = ['identify'] if shutil.which('identify') else ['magick', 'identify']
    if int(subprocess.check_output([*identify, '-format', '%k', str(image)], text=True, timeout=3)) < 10:
        raise BlankFrame('blank render is not UI verification')
    return image


def wait_drawn(scope, name, timeout=8):
    """Capture `name` once the window has presented a frame: a debug build may still be drawing its first one when
    its window becomes observable. Blank attempts are kept under their own names, never as `name`."""
    deadline = time.monotonic() + timeout
    attempt = 0
    while True:
        attempt += 1
        try:
            image = capture(scope, f'{name}-attempt-{attempt}')
        except BlankFrame:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.2)
        else:
            return image.rename(Path(scope) / f'{name}.png')


def capture_initial_frame(binary, scope, renderer):
    scope = Path(scope)
    process = subprocess.Popen(
        [binary, '--config', str(scope / 'settings.toml'), '--renderer', renderer, '--smoke-seconds', '5'],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        wait_window(process)
        deadline = time.monotonic() + 3
        attempt = 0
        while True:
            attempt += 1
            try:
                image = capture(scope, f'frame-{attempt}')
            except BlankFrame:
                if process.poll() is not None or time.monotonic() >= deadline:
                    raise
            else:
                image.rename(scope / 'frame.png')
                break
        output, errors = process.communicate(timeout=10)
        sys.stdout.buffer.write(output)
        sys.stderr.buffer.write(errors)
        return process.returncode
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.communicate(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.communicate(timeout=3)


def capture_demo(binary, scope, renderer):
    from container_engine_fixture import EngineFixture

    scope = Path(scope)
    engine = EngineFixture(Path(os.environ['XDG_RUNTIME_DIR']) / 'docker.sock')
    process = None
    try:
        process = subprocess.Popen(
            [binary, '--demo', '--renderer', renderer, '--smoke-seconds', '15'],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        window = wait_window(process, title='^Heresia .*Demo$')
        subprocess.run(['xdotool', 'windowsize', window, '1180', '780'], check=True, timeout=3)
        time.sleep(0.4)
        before = wait_drawn(scope, 'demo-apps')
        click(window, 79, 175)
        after = capture(scope, 'demo-expanded')
        magick = ['magick'] if shutil.which('magick') else ['convert']
        def pixels(frame, region):
            return subprocess.check_output([*magick, str(frame), '-crop', region, 'rgb:-'], timeout=3)
        if pixels(before, '180x130+27+218') == pixels(after, '180x130+27+218'):
            raise RuntimeError('expanding Example Studio did not render its process forest')
        # The parent row ends at y=205. Check a child below it, not the parent's hover fill.
        click(window, 79, 175)
        subprocess.run(['xdotool', 'type', '--clearmodifiers', '--delay', '40', 'studio-renderer'],
                       check=True, timeout=4)
        time.sleep(0.5)
        selected = capture(scope, 'demo-jump-selected')
        fill = pixels(selected, '1x1+157+267')
        if fill == pixels(after, '1x1+157+267') or fill != pixels(selected, '1x1+1027+267'):
            raise RuntimeError('closed search did not reveal and highlight the matching process row')
        click(window, 25, 27)
        capture(scope, 'demo-devices-quick')
        click(window, 117, 339)
        capture(scope, 'demo-device-selected')
        click(window, 760, 27)
        containers = capture(scope, 'demo-containers')
        # Typing alone opens search only when the user enables it; the default profile uses Ctrl+F.
        subprocess.run(['xdotool', 'key', 'ctrl+f', 'sleep', '.25', 'type', '--clearmodifiers', '--delay', '40', 'builder'],
                       check=True, timeout=3)
        time.sleep(0.25)
        opened = capture(scope, 'demo-search-open')
        time.sleep(2.45)
        docked = capture(scope, 'demo-search-docked')
        # The search is one control that grows leftwards from its slot in the header. The slot's right
        # edge is the window's padding, the window buttons (CONTROLS_WIDTH) and a gap in from the right
        # (`header()` in shell.rs); open, the field is SearchPill::FIELD_MAX wide from that edge. At
        # 1180 px: the retracted icon is x 979..1013 and the open field x 573..1013, on rows 10..44.
        icon_x = 1180 - 8 - 156 - 3 - 34
        field_x = icon_x + 34 - 440
        icon = f'34x34+{icon_x}+10'
        field_start = f'120x34+{field_x}+10'
        if (pixels(opened, field_start) == pixels(containers, field_start)
                or pixels(docked, field_start) != pixels(containers, field_start)):
            raise RuntimeError('the search field did not cover the tabs and then retract')
        # The second row of the table (example-database), right of the hardware selector: the filter leaves it out.
        if (pixels(docked, '300x30+300+214') == pixels(containers, '300x30+300+214')
                or pixels(docked, icon) == pixels(containers, icon)):
            raise RuntimeError('the retracted search did not retain and indicate the active filter')
        subprocess.run(['xdotool', 'key', 'Escape'], check=True, timeout=3)
        output, errors = process.communicate(timeout=15)
        sys.stdout.write(output)
        sys.stderr.write(errors)
        if process.returncode:
            return process.returncode
        records = (json.loads(line) for line in output.splitlines() if line.startswith('{'))
        state = next((record['ui_state'] for record in records if 'ui_state' in record), {})
        if not (state.get('demo') and state.get('workspace') == 'containers'
                and state.get('apps') == 1 and state.get('container_rows') == 2
                and not state.get('plugins_running')):
            raise RuntimeError('native demo did not navigate to the example container inventory')
        if engine.events or list((scope / 'home' / '.config').rglob('settings.toml')):
            raise RuntimeError('the read-only demo contacted an engine or wrote a live profile')
        return 0
    finally:
        if process is not None and process.poll() is None:
            process.terminate()
            try:
                process.communicate(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.communicate(timeout=3)
        engine.close()


if __name__ == '__main__':
    if sys.argv[1:2] == ['--demo']:
        raise SystemExit(capture_demo(*sys.argv[2:]))
    raise SystemExit(capture_initial_frame(*sys.argv[1:]))
