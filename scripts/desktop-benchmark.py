#!/usr/bin/env python3
"""Native Linux acceptance: settled CPU/RSS/PSS per role, first present and replay."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import tomllib

LIVE_SAMPLE_INTERVAL_MS = 1500


def proc(pid):
    directory = Path('/proc') / str(pid)
    fields = (directory / 'stat').read_text().rsplit(')', 1)[1].split()
    # Include reaped short-lived helpers such as installed-package metadata queries.
    return directory, int(fields[1]), sum(int(field) for field in fields[11:15]), int(fields[17])


def measure(pid):
    observed = {}
    processes = {}
    for item in Path('/proc').iterdir():
        if not item.name.isdigit():
            continue
        try:
            info = proc(int(item.name))
            processes[int(item.name)] = info
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            continue
    def children(parents, command):
        found = set()
        for entry, (directory, parent, _, _) in processes.items():
            if parent not in parents:
                continue
            try:
                if command in (directory / 'cmdline').read_bytes().split(b'\0'):
                    found.add(entry)
            except (FileNotFoundError, ProcessLookupError, PermissionError):
                continue
        return found

    owners = children({pid}, b'owner')
    for entry, (directory, parent, ticks, threads) in processes.items():
        try:
            if entry != pid and parent not in {pid, *owners}:
                continue
            main_ns = int((directory / 'task' / directory.name / 'schedstat').read_text().split()[0])
            main = entry == pid
            role = 'window'
            if not main:
                argv = (directory / 'cmdline').read_bytes().split(b'\0')
                program = Path(os.fsdecode(argv[0])).name
                if entry in owners:
                    role = 'desktop-owner'
                elif b'crash-monitor' in argv:
                    role = 'crash-monitor'
                elif (program in ('heresia-wasm-host', 'heresia-wasm-canvas-host')
                      or b'wasm' in argv):
                    role = 'wasm-worker'
                elif (program == 'heresia-native-host' or b'/heresia-worker' in argv
                      or b'native-library' in argv):
                    role = 'plugin-worker'
                else:
                    continue
            mem = {}
            for line in (directory / 'smaps_rollup').read_text().splitlines()[1:]:
                key, _, value = line.partition(':')
                if key in ('Rss', 'Pss', 'Anonymous', 'Private_Dirty'):
                    mem[key] = int(value.split()[0])
            if set(mem) != {'Rss', 'Pss', 'Anonymous', 'Private_Dirty'}:
                raise RuntimeError(f'memory counters missing for {role}')
            observed[entry] = (role, ticks, main_ns, threads, mem)
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            continue
    if pid not in observed:
        raise RuntimeError('window resource counters unavailable')
    return observed


def run_one(binary, scenario, renderer, duration, directory):
    args = [binary, '--renderer', renderer, '--smoke-seconds', str(duration + 4)]
    if scenario in ('idle', 'live', 'wasm'):
        config = 'wasm.toml' if scenario == 'wasm' else 'settings.toml'
        args += ['--config', str(directory / config)]
    else:
        args += ['--demo']
        if scenario == 'replay':
            args += ['--demo-replay', '30']
    child = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        time.sleep(3.)
        start = time.monotonic()
        before = measure(child.pid)
        samples = [before]
        while time.monotonic() - start < duration:
            time.sleep(min(.25, max(0., duration - (time.monotonic() - start))))
            samples.append(measure(child.pid))
        elapsed = time.monotonic() - start
        out, _ = child.communicate(timeout=8)
        if child.returncode != 0:
            raise RuntimeError(f'{scenario} exited with {child.returncode}')
        metrics = {}
        for line in out.splitlines():
            if line.startswith('{'):
                metrics.update(json.loads(line))
        if metrics.get('graphics_driver', '').lower() != renderer:
            raise RuntimeError('requested renderer not observed')
        if scenario in ('idle', 'live', 'wasm') and metrics.get('snapshot_sequence', 0) < duration / 2:
            raise RuntimeError('native sampler did not advance')
        if scenario == 'replay' and metrics.get('snapshot_sequence', 0) < duration * 12:
            raise RuntimeError('replay did not advance the synthetic fixture')
        roles = {}
        last = samples[-1]
        if set(last) != set(before) or any(set(sample) != set(before) for sample in samples):
            raise RuntimeError('process roles changed during the settled measurement')
        for pid, (role, ticks, main_ns, _, _) in last.items():
            value = roles.setdefault(role, {'cpu_percent_one_core': 0., 'main_thread_cpu_percent': 0.,
                                             'peak_threads': 0, 'peak_rss_kib': 0, 'peak_pss_kib': 0,
                                             'peak_anon_kib': 0, 'peak_private_dirty_kib': 0})
            value['cpu_percent_one_core'] += (ticks - before[pid][1]) * 100 / os.sysconf('SC_CLK_TCK') / elapsed
            value['main_thread_cpu_percent'] += (main_ns - before[pid][2]) / (10**7 * elapsed)
        if scenario == 'wasm' and ('wasm-worker' not in roles or
                not metrics.get('ui_state', {}).get('plugin_columns_filled')):
            raise RuntimeError('the WASM probe did not produce process cells in the native window')
        for role, value in roles.items():
            value['peak_threads'] = max(sum(threads for name, _, _, threads, _ in sample.values() if name == role)
                                        for sample in samples)
            for metric, field in [('peak_rss_kib', 'Rss'), ('peak_pss_kib', 'Pss'),
                                  ('peak_anon_kib', 'Anonymous'), ('peak_private_dirty_kib', 'Private_Dirty')]:
                value[metric] = max(sum(mem[field] for name, _, _, _, mem in sample.values() if name == role)
                                    for sample in samples)
        return {'roles': roles, 'first_presented_frame_ms': metrics.get('first_presented_frame_ms'),
                'presented_frames': metrics.get('presented_frames'), 'elapsed_ms': metrics.get('elapsed_ms'),
                'stages': metrics.get('stages'), 'snapshot_sequence': metrics.get('snapshot_sequence'),
                'gpu_resource_cache': metrics.get('gpu_resource_cache')}
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.communicate(timeout=3)
            except subprocess.TimeoutExpired:
                child.kill()
                child.communicate(timeout=3)


def stage_probe(directory, module):
    manifest = Path(module).with_name('heresia-plugin.toml')
    text = manifest.read_text(encoding='utf-8')
    metadata = tomllib.loads(text)
    plugin = metadata['id']
    package = directory / 'wasm.toml.profile/plugins' / plugin
    package.mkdir(parents=True)
    assets = {manifest.name: text.encode('utf-8'), metadata['service']['file']: Path(module).read_bytes()}
    digest = hashlib.sha256(b'heresia-package-v2\0')
    for filename, contents in sorted(assets.items()):
        name = filename.encode('utf-8')
        digest.update(len(name).to_bytes(8, 'little') + name + len(contents).to_bytes(8, 'little') + contents)
        (package / filename).write_bytes(contents)
    grants = metadata['capabilities']
    (directory / 'wasm.toml').write_text(
        f'interval_ms = {LIVE_SAMPLE_INTERVAL_MS}\n'
        f'[plugins.{plugin}]\nenabled = true\ndigest = "{digest.hexdigest()}"\n'
        f'granted_capabilities = {json.dumps(grants)}\n',
        encoding='utf-8',
    )


def inside(renderer, duration, runs, baseline, candidate, wasm, scenarios):
    directory = Path('/tmp/profile')
    directory.mkdir()
    os.environ.update(HOME=str(directory), XDG_CONFIG_HOME=str(directory / 'config'),
                      XDG_CACHE_HOME=str(directory / 'cache'))
    # Compare equivalent work even when the two releases have different defaults.
    (directory / 'settings.toml').write_text(f'interval_ms = {LIVE_SAMPLE_INTERVAL_MS}\n')
    if 'wasm' in scenarios:
        stage_probe(directory, wasm)
    result = {'base': {}, 'candidate': {}}
    for index in range(runs):
        for scenario in scenarios:
            children = []
            try:
                if scenario == 'live':
                    for _ in range(160):
                        children.append(subprocess.Popen(['sleep', '3600']))
                builds = [('base', baseline), ('candidate', candidate)]
                for label, binary in (builds if index % 2 == 0 else builds[::-1]):
                    if not binary or (label == 'base' and scenario in ('replay', 'wasm')):
                        continue
                    result[label].setdefault(scenario, []).append(run_one(binary, scenario, renderer, duration, directory))
            finally:
                for child in children:
                    if child.poll() is None:
                        child.terminate()
                for child in children:
                    child.wait(timeout=3)
    print(json.dumps(result))


def series(values):
    return {'median': statistics.median(values), 'min': min(values), 'max': max(values)}


def compare(base, head, floor):
    before, after = series(base), series(head)
    delta = after['median'] - before['median']
    spread = max(floor, before['max'] - before['min'], after['max'] - after['min'])
    return {'baseline': before, 'candidate': after, 'delta': delta, 'noise_floor': spread,
            'direction': 'within-spread' if abs(delta) <= spread else 'up' if delta > 0 else 'down'}


def resources(samples):
    cpu = [sum(role['cpu_percent_one_core'] for role in sample['roles'].values()) for sample in samples]
    rss = [sample['roles']['window']['peak_rss_kib'] / 1024 for sample in samples]
    return cpu, rss


def judge(data, rss_mib, cpu_percent, duration):
    verdicts = {}
    for scenario, samples in data['candidate'].items():
        cpu, rss = resources(samples)
        row = {'cpu_percent_one_core': series(cpu), 'window_rss_mib': series(rss),
               'window_pss_mib': series([sample['roles']['window']['peak_pss_kib'] / 1024 for sample in samples])}
        baseline = data['base'].get(scenario)
        if baseline:
            base_cpu, base_rss = resources(baseline)
            row['comparison'] = {'cpu_percent_one_core': compare(base_cpu, cpu, 100 / os.sysconf('SC_CLK_TCK') / duration),
                                 'window_rss_mib': compare(base_rss, rss, 1.)}
        missing = any(sample['first_presented_frame_ms'] is None or not sample['presented_frames'] or
                      not sample['stages'] or not sample['elapsed_ms'] for sample in samples)
        if missing:
            row['verdict'] = 'INCONCLUSIVE'
        else:
            row['first_presented_frame_ms'] = series([s['first_presented_frame_ms'] for s in samples])
            row['presented_fps'] = series([s['presented_frames'] * 1000 / s['elapsed_ms'] for s in samples])
            if scenario == 'replay' and row['presented_fps']['min'] < 12:
                row['verdict'] = 'FAIL'
            elif scenario != 'replay' and (row['cpu_percent_one_core']['median'] > cpu_percent or
                                           row['window_rss_mib']['max'] >= rss_mib):
                row['verdict'] = 'FAIL'
            else:
                row['verdict'] = 'PASS'
        verdicts[scenario] = row
    return verdicts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--baseline', type=Path)
    parser.add_argument('--renderer', choices=['vulkan', 'opengl', 'software'], default='software')
    parser.add_argument('--runs', type=int, choices=range(1, 10), default=3)
    parser.add_argument('--seconds', type=int, choices=range(3, 41), default=12)
    parser.add_argument('--scenario', choices=['idle', 'still', 'live', 'replay', 'wasm'], action='append')
    parser.add_argument('--wasm-probe', type=Path, help='built repository API probe module, measured in an isolated profile')
    parser.add_argument('--rss-mib', type=float, default=100.)
    parser.add_argument('--cpu-percent', type=float, default=1.)
    args = parser.parse_args()
    if not (0 < args.cpu_percent < float('inf') and 0 < args.rss_mib < float('inf')):
        parser.error('resource budgets must be positive and finite')
    for dependency in ('bwrap', 'gamescope'):
        if not shutil.which(dependency):
            parser.error(f'{dependency} is required')
    defaults = ['idle', 'still', 'live', 'replay']
    if args.wasm_probe:
        defaults.append('wasm')
    scenarios = list(dict.fromkeys(args.scenario or defaults))
    if 'wasm' in scenarios and args.wasm_probe is None:
        parser.error('the wasm scenario requires --wasm-probe')
    if args.wasm_probe and (not args.wasm_probe.is_file() or args.wasm_probe.stat().st_size > 8 * 1024 * 1024):
        parser.error('--wasm-probe must name a module file of up to 8 MiB')
    with tempfile.TemporaryDirectory(prefix='desktop-benchmark-') as scope:
        os.chmod(scope, 0o700)
        command = ['bwrap', '--die-with-parent', '--new-session', '--unshare-net', '--unshare-pid', '--unshare-ipc',
                   '--unshare-uts', '--ro-bind', '/', '/', '--dev-bind', '/dev', '/dev', '--proc', '/proc',
                   '--tmpfs', '/tmp', '--tmpfs', '/run', '--dir', '/run/private', '--bind', scope, '/run/private', '--',
                   'gamescope', '--backend', 'headless', '-W', '1180', '-H', '780', '-w', '1180', '-h', '780', '--',
                   sys.executable, str(Path(__file__).resolve()), '--inside', args.renderer, str(args.seconds), str(args.runs),
                   str(args.baseline.resolve(strict=True)) if args.baseline else '', str(args.binary.resolve(strict=True)),
                   str(args.wasm_probe.resolve()) if args.wasm_probe else '', *scenarios]
        env = {'PATH': os.environ['PATH'], 'HOME': '/run/private', 'XDG_RUNTIME_DIR': '/run/private', 'LANG': 'C.UTF-8'}
        completed = subprocess.run(command, env=env, capture_output=True, text=True,
                                   timeout=30 + len(scenarios) * args.runs * (2 if args.baseline else 1) * (args.seconds + 7))
    reports = [line for line in completed.stdout.splitlines() if line.startswith('{')]
    if len(reports) == 1:
        data = json.loads(reports[0])
        if data.get('verdict') == 'INCONCLUSIVE':
            print(json.dumps(data))
            return 2
    if completed.returncode or len(reports) != 1:
        print(json.dumps({'verdict': 'INCONCLUSIVE', 'reason': 'isolated measurement did not complete'}))
        return 2
    if set(data['candidate']) != set(scenarios) or any(len(v) != args.runs for v in data['candidate'].values()):
        print(json.dumps({'verdict': 'INCONCLUSIVE', 'reason': 'incomplete candidate runs'}))
        return 2
    expected_base = (set(scenarios) - {'replay', 'wasm'}) if args.baseline else set()
    if set(data['base']) != expected_base or any(len(v) != args.runs for v in data['base'].values()):
        print(json.dumps({'verdict': 'INCONCLUSIVE', 'reason': 'incomplete baseline runs'}))
        return 2
    verdicts = judge(data, args.rss_mib, args.cpu_percent, args.seconds)
    print(json.dumps({'renderer': args.renderer, 'runs': args.runs, 'seconds': args.seconds,
                      'live_sample_interval_ms': LIVE_SAMPLE_INTERVAL_MS,
                      'measurement': 'isolated native window, one-core CPU, sampled settled memory, no GPU memory',
                      'settled_budget': {'cpu_percent_one_core': args.cpu_percent, 'window_rss_mib': args.rss_mib},
                      'scenarios': verdicts, **data}, indent=2))
    verdict_values = {row['verdict'] for row in verdicts.values()}
    return 1 if 'FAIL' in verdict_values else 2 if 'INCONCLUSIVE' in verdict_values else 0


if __name__ == '__main__':
    if sys.argv[1:2] == ['--inside']:
        renderer, duration, runs, baseline, candidate, wasm, *scenarios = sys.argv[2:]
        try:
            inside(renderer, int(duration), int(runs), baseline, candidate, wasm, scenarios)
        except RuntimeError as error:
            print(json.dumps({'verdict': 'INCONCLUSIVE', 'reason': str(error)}))
            raise SystemExit(2)
    else:
        raise SystemExit(main())
