#!/usr/bin/env python3
"""Capture the header's window batch (Settings, Minimize, Maximize, Close) in dark and light.

Runs the application in runtime-smoke.py's private headless compositor with a disposable
profile, so no part of the owner's desktop or profile is captured:

    window-batch-capture.py --binary target/.../heresia-ui [--out target/agent-header-captures]

Frames: {dark,light}-{always,always-settings,approach-collapsed,approach-open,
approach-bottom-open,compact-always}.png. Every disc colour is checked where the frame should
show it, and the closed batch is checked not to paint it. On approach the batch opens outside
the bar, under the Window controls button of a header at the top and over it at the bottom.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from ui_test_support import capture, click, wait_window  # noqa: E402

W, H = 1180, 780
ACCENT = (116, 197, 238)
AMBER = {'dark': (0xE3, 0xA8, 0x3C), 'light': (0xC9, 0x8A, 0x1D)}
GREEN = {'dark': (0x4F, 0xA3, 0x7C), 'light': (0x3F, 0x93, 0x69)}
CORAL = {'dark': (0xE0, 0x6A, 0x6A), 'light': (0xD0, 0x4A, 0x47)}


def move(window, x, y):
    subprocess.run(['xdotool', 'mousemove', '--window', window, str(x), str(y)],
                   check=True, timeout=3)


def pixel(image, x, y):
    identify = ['identify'] if shutil.which('identify') else ['magick', 'identify']
    text = subprocess.check_output(
        [*identify, '-format', f'%[pixel:p{{{x},{y}}}]', str(image)], text=True, timeout=4)
    digits = [int(part) for part in ''.join(c if c.isdigit() else ' ' for c in text).split()]
    if len(digits) < 3:
        raise RuntimeError(f'cannot read the pixel at {x},{y}: {text}')
    return tuple(digits[:3])


def near(found, wanted, tolerance=6):
    return all(abs(a - b) <= tolerance for a, b in zip(found, wanted))


def expect(image, points, label):
    for (x, y), wanted, what in points:
        found = pixel(image, x, y)
        if not near(found, wanted):
            raise RuntimeError(f'{label}: {what} at {x},{y} is {found}, not {wanted}')


def write_config(path, theme, approach, bottom):
    lines = [
        'renderer = "vulkan"',
        f'dark = {"true" if theme == "dark" else "false"}',
        'reduce_motion = true',
        'show_details = false',
    ]
    if approach:
        lines.append('window_buttons = "on_approach"')
    if bottom:
        lines.append('header_position = "bottom"')
    path.write_text('\n'.join(lines) + '\n')


def run_state(binary, scope, theme, state):
    approach = state in ('approach-collapsed', 'approach-open', 'approach-bottom-open')
    bottom = state == 'approach-bottom-open'
    compact = state == 'compact-always'
    config = scope / f'{theme}-{state}.toml'
    write_config(config, theme, approach, bottom)
    process = subprocess.Popen(
        [str(binary), '--config', str(config), '--renderer', 'vulkan', '--smoke-seconds', '25'],
        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    try:
        window = wait_window(process)
        subprocess.run(['xdotool', 'windowsize', window,
                        '620' if compact else str(W), '560' if compact else str(H)],
                       check=True, timeout=4)
        time.sleep(0.9)
        move(window, 300, 300)
        time.sleep(0.2)
        if state == 'approach-open':
            move(window, 1155, 27)
        elif state == 'approach-bottom-open':
            # The default profile shows no built-in status bar, so the header is the bottom edge.
            move(window, 1155, 753)
        elif state == 'always-settings':
            click(window, 1034, 27)
            move(window, 300, 300)
        # Well inside the 450 ms tooltip delay, and past the (instant) slide.
        time.sleep(0.3)
        return capture(scope, f'{theme}-{state}')
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.communicate(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.communicate(timeout=3)


def check(frames, theme):
    def discs(frame, centers, y, label):
        # Sample beside each glyph and near its upper edge so a smaller disc fails.
        for x, colour, name in zip(
            centers, (ACCENT, AMBER[theme], GREEN[theme], CORAL[theme]),
            ('Settings', 'Minimize', 'Maximize', 'Close'), strict=True,
        ):
            expect(frame, [
                ((x - 12, y), colour, name),
                ((x, y - 14), colour, f'{name} disc diameter'),
            ], label)

    discs(frames['always'], (1034, 1074, 1114, 1154), 27, 'always shown')
    # On approach: the capsule hangs from the button at the far right (x 1008..1172), 16 px from
    # the button's edge; its four 36 px targets start 4 px inside it.
    if near(pixel(frames['approach-collapsed'], 1018, 82), ACCENT):
        raise RuntimeError('approach-collapsed still shows the Settings disc')
    discs(frames['approach-open'], (1030, 1070, 1110, 1150), 82, 'approach open')
    discs(frames['approach-bottom-open'], (1030, 1070, 1110, 1150), 698, 'approach open at the bottom')
    discs(frames['compact-always'], (476, 516, 556, 596), 27, 'compact always shown')
    if max(pixel(frames['always-settings'], 1034, 14)) >= 0.6 * max(ACCENT):
        raise RuntimeError('selected Settings disc is missing its dark ring')
    expect(frames['always'], [((1034, 14), ACCENT, 'resting disc edge')], 'settings closed')


def inside(binary, scope):
    frames = {}
    for theme in ('dark', 'light'):
        for state in ('always', 'always-settings', 'approach-collapsed',
                      'approach-open', 'approach-bottom-open', 'compact-always'):
            frames[state] = run_state(binary, scope, theme, state)
        check(frames, theme)
    print(json.dumps({'frame_count': sum(1 for _ in Path(scope).glob('*.png'))}))


def main():
    if sys.argv[1:2] == ['--inside']:
        inside(Path(sys.argv[2]), Path(sys.argv[3]))
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--out', type=Path,
                        default=Path('target/agent-header-captures'))
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    args.out.mkdir(parents=True, exist_ok=True)
    scope = Path(tempfile.mkdtemp(prefix='heresia-window-batch-'))
    for name in ('home', 'runtime'):
        (scope / name).mkdir(mode=0o700)
    command = [
        'bwrap', '--die-with-parent', '--new-session', '--unshare-net', '--unshare-pid',
        '--unshare-ipc', '--unshare-uts', '--ro-bind', '/', '/', '--dev-bind', '/dev', '/dev',
        '--proc', '/proc', '--tmpfs', '/tmp', '--bind', str(scope), str(scope), '--',
        'gamescope', '--backend', 'headless', '-W', str(W), '-H', str(H), '-w', str(W),
        '-h', str(H), '--', sys.executable, '-B', str(Path(__file__).resolve()),
        '--inside', str(binary), str(scope),
    ]
    environment = {
        'HOME': str(scope / 'home'), 'XDG_RUNTIME_DIR': str(scope / 'runtime'),
        'PATH': os.environ.get('PATH', '/usr/bin:/bin'), 'LANG': 'C.UTF-8',
    }
    result = subprocess.run(command, env=environment, capture_output=True, text=True, timeout=300)
    report = [line for line in result.stdout.splitlines() if line.startswith('{')]
    frames = json.loads(report[-1])['frame_count'] if report else 0
    if result.returncode or frames != 12:
        sys.stderr.write(result.stderr[-4000:])
        sys.stderr.write('\ncaptured frames: ' + str(frames) + '\n')
        raise SystemExit(result.returncode or 1)
    copied = []
    for image in sorted(scope.glob('*.png')):
        target = args.out / image.name
        shutil.copy2(image, target)
        copied.append(str(target))
    print(json.dumps({'captures': copied, 'scope': str(scope)}))
    raise SystemExit(0)


if __name__ == '__main__':
    main()
