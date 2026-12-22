#!/usr/bin/env python3
"""Choose the runner of heavy CI jobs: Blacksmith while its free monthly minutes and its health allow, else the fallback.

`pick` runs in a small job before the heavy ones and writes one runner label per requested size to `GITHUB_OUTPUT`.
`ledger` runs on a schedule: it counts this month's Blacksmith minutes of this repository, marks Blacksmith unhealthy
while a job of ours waits for one of its runners, reports any stuck run once for manual retry,
and writes the ledger `pick` reads.
A missing or stale ledger chooses the fallback, so a broken count can never spend past the free minutes.
"""
import argparse
import datetime as dt
import io
import json
import math
import os
import re
import sys
import urllib.error
import urllib.request
import zipfile

API = 'https://api.github.com'
ARTIFACT = 'runner-ledger'
# The workflows whose jobs may run on Blacksmith; only their runs are counted.
WORKFLOWS = ('ci.yml', 'artifacts.yml', 'pages.yml', 'extension-validate.yml', 'release.yml')
MODES = ('auto', 'blacksmith', 'avrea', 'github')
DEFAULT_BUDGET = 450  # Conservative share of the organization allowance; CI_BLACKSMITH_BUDGET overrides it.
DEFAULT_FALLBACK = 'ubuntu-24.04'
GITHUB_RUNNER = 'ubuntu-24.04'
STALE = dt.timedelta(hours=3)
STUCK = dt.timedelta(minutes=15)
UNHEALTHY_FOR = dt.timedelta(hours=1)
LABEL = re.compile(r'blacksmith-(\d+)vcpu-(ubuntu|windows|macos)-[0-9a-z]+(-arm)?')


def now():
    return dt.datetime.now(dt.timezone.utc)


def parse_time(value):
    return dt.datetime.fromisoformat(value.replace('Z', '+00:00')) if value else None


def units(labels, minutes):
    """Blacksmith's own billing unit, the x64 2-vCPU minute, of one job; 0 for a job that ran elsewhere."""
    for label in labels:
        found = LABEL.fullmatch(label.split(';')[0])
        if found:
            vcpu, system, arm = int(found[1]), found[2], bool(found[3])
            rate = 0.625 if arm else 2.0 if system == 'windows' else 6.67 if system == 'macos' else 1.0
            return minutes * vcpu / 2 * rate
    return 0.0


class GitHub:
    def __init__(self, token, repository):
        if not re.fullmatch(r'[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+', repository):
            raise ValueError('invalid repository')
        self.token, self.repository = token, repository

    def call(self, method, path, raw=False):
        url = path if path.startswith('https://') else f'{API}/repos/{self.repository}/{path}'
        request = urllib.request.Request(url, method=method, headers={
            'Accept': 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28'})
        # Only GitHub's API gets the token; an artifact download redirects to storage that must not.
        request.add_unredirected_header('Authorization', f'Bearer {self.token}')
        with urllib.request.urlopen(request, timeout=30) as response:
            body = response.read(8 << 20)
        return body if raw else (json.loads(body) if body else {})

    def pages(self, path, key):
        page = 1
        while True:
            separator = '&' if '?' in path else '?'
            items = self.call('GET', f'{path}{separator}per_page=100&page={page}').get(key, [])
            yield from items
            if len(items) < 100:
                return
            page += 1


def read_ledger(github):
    artifacts = github.call('GET', f'actions/artifacts?name={ARTIFACT}&per_page=5').get('artifacts', [])
    for artifact in sorted(artifacts, key=lambda item: item.get('created_at', ''), reverse=True):
        if artifact.get('expired'):
            continue
        archive = zipfile.ZipFile(io.BytesIO(github.call('GET', artifact['archive_download_url'], raw=True)))
        return json.loads(archive.read('ledger.json'))
    return None


def choose(ledger, mode, budget, fallback, sizes, moment):
    """`({size: label}, reason)` for the configured mode and what the ledger says."""
    if mode not in MODES:
        raise ValueError(f'CI_RUNNER_MODE must be one of {", ".join(MODES)}')
    blacksmith = {size: f'blacksmith-{size}vcpu-ubuntu-2404' for size in sizes}
    if mode == 'blacksmith':
        return blacksmith, 'Blacksmith, chosen by CI_RUNNER_MODE'
    if mode in ('avrea', 'github'):
        label = fallback if mode == 'avrea' else GITHUB_RUNNER
        return {size: label for size in sizes}, f'{label}, chosen by CI_RUNNER_MODE'
    back = {size: fallback for size in sizes}
    if not ledger:
        return back, f'{fallback}: no Blacksmith ledger yet'
    updated = parse_time(ledger.get('updated'))
    if not updated or moment - updated > STALE:
        return back, f'{fallback}: the Blacksmith ledger is stale ({ledger.get("updated")})'
    if ledger.get('month') != moment.strftime('%Y-%m'):
        return back, f'{fallback}: the Blacksmith ledger is of another month'
    unhealthy = parse_time(ledger.get('unhealthy_until'))
    if unhealthy and moment < unhealthy:
        return back, f'{fallback}: a Blacksmith runner was not picked up; retried after {ledger["unhealthy_until"]}'
    used = float(ledger.get('units', 0)) + float(ledger.get('active', 0))
    if used >= budget:
        return back, f'{fallback}: Blacksmith used {used:.0f} of {budget} minutes this month'
    return blacksmith, f'Blacksmith: {used:.0f} of {budget} minutes used this month'


def pick(args):
    sizes = sorted(set(args.size))
    mode = (os.environ.get('CI_RUNNER_MODE') or 'auto').strip()
    budget = int(os.environ.get('CI_BLACKSMITH_BUDGET') or DEFAULT_BUDGET)
    fallback = (os.environ.get('CI_FALLBACK_RUNNER') or DEFAULT_FALLBACK).strip()
    ledger = None
    if mode == 'auto':
        try:
            ledger = read_ledger(GitHub(os.environ['GH_TOKEN'], os.environ['GITHUB_REPOSITORY']))
        except (urllib.error.URLError, OSError, ValueError, KeyError, zipfile.BadZipFile) as error:
            print(f'::warning::The Blacksmith ledger could not be read ({type(error).__name__}); using {fallback}')
    labels, reason = choose(ledger, mode, budget, fallback, sizes, now())
    lines = [f'vcpu{size}={label}' for size, label in labels.items()]
    with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as output:
        output.write('\n'.join(lines) + '\n')
    summary = os.environ.get('GITHUB_STEP_SUMMARY')
    if summary:
        with open(summary, 'a', encoding='utf-8') as out:
            out.write(f'Runner: {reason}\n')
    print(reason)


def job_minutes(job, moment):
    """Billed minutes of a job: whole minutes from start to end, or to now while it runs."""
    started = parse_time(job.get('started_at'))
    ended = parse_time(job.get('completed_at')) or (moment if job.get('status') == 'in_progress' else None)
    if not started or not ended or ended < started:
        return 0
    return math.ceil((ended - started).total_seconds() / 60)


def update(github, previous, moment):
    month = moment.strftime('%Y-%m')
    ledger = previous if previous and previous.get('month') == month else {'month': month, 'units': 0.0, 'counted': [],
                                                                             'reran': []}
    counted, reran = set(ledger.get('counted', [])), set(ledger.get('reran', []))
    start = moment.strftime('%Y-%m-01')
    total = float(ledger.get('units', 0))
    # Minutes of attempts still running: spent already, counted for good once they end.
    active = 0.0
    stuck = []
    for workflow in WORKFLOWS:
        for run in github.pages(f'actions/workflows/{workflow}/runs?created=%3E%3D{start}', 'workflow_runs'):
            last = run.get('run_attempt', 1)
            done = run['status'] == 'completed'
            # Each attempt once, earlier ones included: a re-run is a new attempt with jobs of its own.
            for attempt in range(1, last + 1):
                key = f'{run["id"]}/{attempt}'
                ended = done or attempt < last
                if ended and key in counted:
                    continue
                spent = 0.0
                for job in github.pages(f'actions/runs/{run["id"]}/attempts/{attempt}/jobs', 'jobs'):
                    spent += units(job.get('labels', []), job_minutes(job, moment))
                    created = parse_time(job.get('created_at'))
                    if (not ended and job.get('status') == 'queued' and created and moment - created > STUCK
                            and units(job.get('labels', []), 1) and run['id'] not in stuck):
                        stuck.append(run['id'])
                if ended:
                    total += spent
                    counted.add(key)
                else:
                    active += spent
    unhealthy = parse_time(ledger.get('unhealthy_until'))
    if stuck:
        unhealthy = moment + UNHEALTHY_FOR
        print(f'Blacksmith did not pick up runs {stuck}; heavy jobs use the fallback until {unhealthy.isoformat()}')
    retry = [run for run in stuck if run not in reran]
    ledger.update({'units': round(total, 2), 'active': round(active, 2), 'counted': sorted(counted),
                   'reran': sorted(reran | set(retry)), 'updated': moment.isoformat(),
                   'unhealthy_until': unhealthy.isoformat() if unhealthy else None})
    return ledger, retry


def ledger_command(args):
    github = GitHub(os.environ['GH_TOKEN'], os.environ['GITHUB_REPOSITORY'])
    try:
        previous = read_ledger(github)
    except (urllib.error.URLError, OSError, ValueError, KeyError, zipfile.BadZipFile):
        previous = None
    ledger, retry = update(github, previous, now())
    os.makedirs(args.out, exist_ok=True)
    with open(os.path.join(args.out, 'ledger.json'), 'w', encoding='utf-8') as out:
        json.dump(ledger, out)
    with open(os.path.join(args.out, 'retry.txt'), 'w', encoding='utf-8') as out:
        out.write(''.join(f'{run}\n' for run in retry))
    print(f'{ledger["month"]}: {ledger["units"]} Blacksmith minutes; {len(retry)} stuck run(s) eligible for manual retry')


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    commands = parser.add_subparsers(dest='command', required=True)
    chosen = commands.add_parser('pick')
    chosen.add_argument('--size', type=int, action='append', required=True, choices=(2, 4, 8, 16, 32))
    chosen.set_defaults(handler=pick)
    counted = commands.add_parser('ledger')
    counted.add_argument('--out', required=True)
    counted.set_defaults(handler=ledger_command)
    args = parser.parse_args()
    try:
        args.handler(args)
    except (ValueError, KeyError, urllib.error.URLError) as error:
        parser.exit(1, f'ci-runner: {error}\n')


if __name__ == '__main__':
    sys.exit(main())
