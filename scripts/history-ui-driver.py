#!/usr/bin/env python3
"""Exercise the recorded history: the plots over more than the live minute, the processes of a time
of the past, the recorder with no window, and the command that reads what was written.

In runtime-smoke's private desktop the real window runs with recording in the background switched
on. After a few samples the Performance page is told to show five minutes and a time is dragged
across its plot: the window ends on the Apps page listing what was recorded of that time. When it
has ended, a recorder with no window is found recording for the same profile; a second window makes
it let go and takes over; and `heresia history` reads back one record written by all three.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

from ui_test_support import capture, click, wait_window

SCREEN = (1180, 780)
binary, scope, renderer = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
config = scope / 'settings.toml'
config.write_text(f'renderer = {json.dumps(renderer)}\nshow_details = false\n[history]\nbackground = true\n')
folder = scope / 'history'


def xdo(*arguments):
    subprocess.run(['xdotool', *arguments], check=True, timeout=4)


def wait_for(what, condition, timeout):
    deadline = time.monotonic() + timeout
    while True:
        value = condition()
        if value:
            return value
        if time.monotonic() >= deadline:
            raise RuntimeError(f'{what} did not happen within {timeout} s')
        time.sleep(0.1)


def recorders():
    """The processes with no window that record for this profile."""
    found = []
    for entry in Path('/proc').iterdir():
        if not entry.name.isdigit():
            continue
        try:
            words = (entry / 'cmdline').read_bytes().split(b'\0')
        except OSError:
            continue
        if b'record' in words and os.fsencode(config) in words:
            found.append(int(entry.name))
    return found


def day_bytes():
    return sum(file.stat().st_size for file in folder.glob('*.hist'))


def read_history(seconds, *more):
    out = subprocess.check_output(
        [str(binary), '--config', str(config), 'history', '--last-seconds', str(seconds), *more],
        text=True, timeout=10)
    return json.loads(out)


def window_run(seconds, inside):
    process = subprocess.Popen([str(binary), '--config', str(config), '--smoke-seconds', str(seconds)],
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        window = wait_window(process)
        xdo('windowsize', '--sync', window, str(SCREEN[0]), str(SCREEN[1]))
        inside(window)
        output, errors = process.communicate(timeout=seconds + 15)
        if process.returncode:
            sys.stderr.buffer.write(errors)
            raise RuntimeError('the window exited with an application error')
        sys.stdout.buffer.write(output)
        records = [json.loads(line) for line in output.decode().splitlines() if line.startswith('{')]
        return next(record['ui_state'] for record in records if 'ui_state' in record)
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.communicate(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.communicate(timeout=3)


checks = {}
started = time.time()
try:
    def first(window):
        # Three frames of five seconds, so that the plot has a recorded time to show and to choose from.
        time.sleep(17)
        if recorders():
            raise RuntimeError('a recorder with no window runs while the window records')
        click(window, 430, 27)
        time.sleep(0.8)
        # The second choice of the row over the plots: five minutes.
        click(window, 389, 148)
        time.sleep(4)
        capture(scope, 'history-five-minutes')
        # A time dragged across the newest part of the plot, where the record is.
        xdo('mousemove', '--window', window, '745', '450')
        time.sleep(0.2)
        xdo('mousedown', '1')
        for x in range(750, 791, 8):
            xdo('mousemove', '--window', window, str(x), '450')
            time.sleep(0.05)
        xdo('mouseup', '1')
        time.sleep(2.5)
        capture(scope, 'history-interval')

    state = window_run(30, first)
    if (state.get('workspace') != 'processes' or not state.get('past_interval') or not state.get('past_rows')
            or state.get('history_span') != '5 min' or not state.get('history_traces')
            or not state.get('history_gaps')):
        raise RuntimeError(f'the window did not end on the processes of a recorded time: {state}')
    checks['window_showed_the_past'] = {key: state[key] for key in (
        'history_span', 'history_traces', 'history_gaps', 'past_rows')}

    # The window is gone: one process with no window goes on recording into the same day.
    recorder = wait_for('the recorder with no window', lambda: len(found := recorders()) == 1 and found[0], 8)
    before = day_bytes()
    wait_for('the recorder writing', lambda: day_bytes() > before, 14)
    checks['recorder_wrote_bytes'] = day_bytes() - before

    def second(window):
        # The window's owner claims the record; the recorder lets go and the window writes.
        time.sleep(7)
        capture(scope, 'history-second-window')

    window_run(12, second)
    # The same recorder waited while the window recorded, and is the only one after it.
    wait_for('one recorder after the second window', lambda: recorders() == [recorder], 8)
    held = day_bytes()
    wait_for('the recorder writing again', lambda: day_bytes() > held, 14)
    checks['one_recorder_throughout'] = True

    elapsed = int(time.time() - started) + 2
    told = read_history(elapsed, '--points', str(elapsed // 5), '--processes')
    answer = told['answer']
    points = next(trace['points'] for trace in answer['traces'] if trace['series']['id'] == 'memory/used')
    recorded = sum(point is not None for point in points)
    # Three writers took turns; what is missing between them is a few frames, never most of the time.
    if len(told['days']) != 1 or recorded < len(points) * 0.6 or answer['damaged']:
        raise RuntimeError(f'the record is not whole: {recorded} of {len(points)} points, {told["days"]}')
    rows = (answer.get('processes') or {}).get('rows', [])
    if not any(row['name'] == 'heresia-ui' for row in rows):
        raise RuntimeError('the processes of the recorded time do not name the window that ran in it')
    checks['record_read_back'] = {'points': len(points), 'recorded': recorded, 'processes': len(rows)}
    mode = oct(folder.stat().st_mode & 0o777)
    if mode != '0o700':
        raise RuntimeError(f'the history folder is open to others: {mode}')
    print(json.dumps({'history_verified': True, **checks}))
finally:
    for pid in recorders():
        os.kill(pid, 15)
