#!/usr/bin/env python3
import datetime as dt
import importlib.util
from pathlib import Path
import unittest

SPEC = importlib.util.spec_from_file_location('ci_runner', Path(__file__).with_name('ci-runner.py'))
RUNNER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUNNER)

NOW = dt.datetime(2026, 12, 2, 12, 0, tzinfo=dt.timezone.utc)
FALLBACK = 'avrea-ubuntu-24.04-2-vcpu'


def ledger(**fields):
    return {'month': '2026-12', 'units': 0, 'updated': (NOW - dt.timedelta(minutes=10)).isoformat(), **fields}


class Choice(unittest.TestCase):
    def choose(self, value, mode='auto', budget=2400):
        return RUNNER.choose(value, mode, budget, FALLBACK, [4, 8], NOW)[0]

    def test_blacksmith_while_the_month_has_minutes_and_the_runners_answer(self):
        self.assertEqual(self.choose(ledger(units=2399)),
                         {4: 'blacksmith-4vcpu-ubuntu-2404', 8: 'blacksmith-8vcpu-ubuntu-2404'})

    def test_the_fallback_once_the_budget_is_spent_or_nothing_proves_it_is_not(self):
        cases = {
            'spent': ledger(units=2400),
            'missing': None,
            'stale': ledger(updated=(NOW - dt.timedelta(hours=4)).isoformat()),
            'last month': ledger(month='2026-11'),
            'not picked up': ledger(unhealthy_until=(NOW + dt.timedelta(minutes=5)).isoformat()),
        }
        for name, value in cases.items():
            with self.subTest(name):
                self.assertEqual(self.choose(value), {4: FALLBACK, 8: FALLBACK})
        recovered = ledger(unhealthy_until=(NOW - dt.timedelta(minutes=1)).isoformat())
        self.assertEqual(self.choose(recovered)[8], 'blacksmith-8vcpu-ubuntu-2404')

    def test_a_named_mode_overrides_the_ledger_and_an_unknown_one_is_refused(self):
        self.assertEqual(self.choose(None, 'blacksmith')[4], 'blacksmith-4vcpu-ubuntu-2404')
        self.assertEqual(self.choose(ledger(), 'avrea')[8], FALLBACK)
        self.assertEqual(self.choose(ledger(), 'github')[8], 'ubuntu-24.04')
        with self.assertRaises(ValueError):
            self.choose(ledger(), 'fastest')


class Ledger(unittest.TestCase):
    def test_minutes_are_counted_in_blacksmiths_unit_and_only_on_its_runners(self):
        self.assertEqual(RUNNER.units(['blacksmith-8vcpu-ubuntu-2404'], 10), 40)
        self.assertEqual(RUNNER.units(['blacksmith-4vcpu-ubuntu-2404-arm'], 10), 12.5)
        self.assertEqual(RUNNER.units(['blacksmith-2vcpu-ubuntu-2404;scheduling=flex'], 3), 3)
        self.assertEqual(RUNNER.units([FALLBACK], 60), 0)

    def github(self, runs, jobs):
        class Fake:
            def pages(self, path, key):
                if '/workflows/ci.yml/' in path:
                    return iter(runs)
                if '/workflows/' in path:
                    return iter([])
                return iter(jobs[path.split('?')[0]])
        return Fake()

    def test_each_attempt_is_counted_once_and_a_waiting_run_marks_blacksmith_unhealthy(self):
        def job(labels, minutes=None, status='completed', created=None):
            start = NOW - dt.timedelta(hours=1)
            return {'labels': labels, 'status': status, 'created_at': (created or start).isoformat(),
                    'started_at': start.isoformat() if minutes else None,
                    'completed_at': (start + dt.timedelta(seconds=minutes * 60 - 30)).isoformat() if minutes else None}
        running = {'labels': ['blacksmith-8vcpu-ubuntu-2404'], 'status': 'in_progress',
                   'created_at': (NOW - dt.timedelta(minutes=6)).isoformat(),
                   'started_at': (NOW - dt.timedelta(minutes=5, seconds=30)).isoformat(), 'completed_at': None}
        runs = [{'id': 1, 'run_attempt': 2, 'status': 'completed'},
                {'id': 2, 'run_attempt': 1, 'status': 'in_progress'},
                {'id': 3, 'run_attempt': 2, 'status': 'in_progress'}]
        jobs = {'actions/runs/1/attempts/1/jobs': [job(['blacksmith-8vcpu-ubuntu-2404'], 99)],
                'actions/runs/1/attempts/2/jobs': [job(['blacksmith-8vcpu-ubuntu-2404'], 10), job([FALLBACK], 30)],
                'actions/runs/2/attempts/1/jobs': [job(['blacksmith-4vcpu-ubuntu-2404'], status='queued',
                                                       created=NOW - dt.timedelta(minutes=20))],
                'actions/runs/3/attempts/1/jobs': [job(['blacksmith-4vcpu-ubuntu-2404'], 3)],
                'actions/runs/3/attempts/2/jobs': [running]}
        previous = ledger(units=5, counted=['1/1'], reran=[])
        result, retry = RUNNER.update(self.github(runs, jobs), previous, NOW)
        # 5 before, attempt 1/2 (10 min x 4), the ended first attempt of run 3 (3 min x 2); the running one is reserved.
        self.assertEqual(result['units'], 51)
        self.assertEqual(result['active'], 24)
        self.assertEqual(result['counted'], ['1/1', '1/2', '3/1'])
        self.assertEqual(retry, [2])
        self.assertEqual(RUNNER.choose(ledger(units=2380, active=24), 'auto', 2400, FALLBACK, [8], NOW)[0][8], FALLBACK)
        self.assertGreater(RUNNER.parse_time(result['unhealthy_until']), NOW)
        again, retry = RUNNER.update(self.github(runs, jobs), result, NOW)
        self.assertEqual(again['units'], 51)
        self.assertEqual(retry, [], 'a stuck run is re-run once')

    def test_a_new_month_starts_from_zero(self):
        result, _ = RUNNER.update(self.github([], {}), ledger(month='2026-11', units=2999, counted=['9/1']), NOW)
        self.assertEqual((result['month'], result['units'], result['counted']), ('2026-12', 0.0, []))


if __name__ == '__main__':
    unittest.main(verbosity=2)
