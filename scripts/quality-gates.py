#!/usr/bin/env python3
"""Cross-platform quality tasks shared by local runs and CI; never installs tools.

Each run reports PASS, WARN, FAIL or INCONCLUSIVE. FAIL and INCONCLUSIVE
exit non-zero. The separate bench task judges CPU-only Xen scene composition and
process projection against scripts/perf-baseline.json, not GPU presentation
or input latency.
"""
import argparse
import json
import os
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BASELINE = ROOT / "scripts" / "perf-baseline.json"
ORDER = {"FAIL": 0, "INCONCLUSIVE": 1, "WARN": 2, "PASS": 3}


def step(name, command, remedy):
    print(f"==> {name}: {' '.join(command)}", flush=True)
    try:
        result = subprocess.run(command, cwd=ROOT)
    except OSError as error:
        return ("INCONCLUSIVE", name, f"could not run: {error}", "install the tool the command names")
    if result.returncode == 0:
        return ("PASS", name, "succeeded", "")
    return ("FAIL", name, f"exited with {result.returncode}", remedy)


def fmt():
    yield step("fmt", ["cargo", "fmt", "--all", "--", "--check"], "run cargo fmt --all")


def metadata():
    for path in sorted((ROOT / "scripts").glob("test-*.py")):
        if path.is_file():
            script = path.relative_to(ROOT).as_posix()
            yield step(script, [sys.executable, "-B", script], "fix the failing tooling test")
    yield step("gen-docs", [sys.executable, "-B", "scripts/gen-docs.py", "--check"],
               "run python3 scripts/gen-docs.py")
    yield step("languages", ["cargo", "xtask", "check-languages"],
               "update the gettext template and fix mismatched translations")


def check():
    yield step("check", ["cargo", "check", "--workspace", "--all-targets", "--locked"],
               "fix the compilation error")


def clippy():
    yield step("clippy", ["cargo", "clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"],
               "fix the lint")


def cargo_tool(name):
    """Where Cargo would find the `cargo-<name>` subcommand, or None."""
    cargo_home = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo")
    # Cargo also looks in CARGO_HOME/bin for external subcommands.
    search_path = os.pathsep.join((str(ROOT / cargo_home / "bin"), os.environ.get("PATH", os.defpath)))
    return shutil.which(f"cargo-{name}", path=search_path)


def test():
    # nextest isolates each case and schedules across binaries. Cargo still runs the doctests.
    if cargo_tool("nextest"):
        yield step("test", ["cargo", "nextest", "run", "--locked", "--workspace"], "fix the failing test")
    else:
        yield ("INCONCLUSIVE", "test", "cargo-nextest is not installed", "cargo install cargo-nextest --locked")
    yield step("doctest", ["cargo", "test", "--locked", "--doc", "--workspace"], "fix the failing documentation test")


def docs():
    yield step("docs", ["cargo", "doc", "--workspace", "--no-deps", "--locked"], "fix the rustdoc error")


def audit():
    commands = (
        ("audit", ("--deny", "warnings"), "update the advisory-listed dependency"),
        ("deny", ("--locked", "check"), "see deny.toml"),
    )
    for name, flags, remedy in commands:
        if cargo_tool(name):
            yield step(name, ["cargo", name, *flags], remedy)
        else:
            yield ("INCONCLUSIVE", name, f"cargo-{name} is not installed", f"cargo install cargo-{name} --locked")


def gate():
    # No `check` here: clippy compiles the same crates and targets and stops on the same errors, and it shares
    # none of that work with `cargo check`, so the gate would do it twice. `check` stays a task of its own, the
    # quick one while writing; `docs` is one too.
    for task in (fmt, metadata, clippy, test, audit):
        for outcome in task():
            yield outcome
            if outcome[0] == "FAIL":
                return


def bench():
    command = ["cargo", "build", "--release", "--locked", "-p", "heresia-app", "-p", "heresia-ui", "--bins",
               "--message-format=json"]
    print(f"==> release-build: {' '.join(command)}", flush=True)
    try:
        result = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    except OSError as error:
        return [("INCONCLUSIVE", "release-build", f"could not run: {error}", "install cargo")]
    executable = None
    for line in result.stdout.splitlines():
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if message.get("reason") == "compiler-message":
            rendered = message.get("message", {}).get("rendered")
            if rendered:
                print(rendered, file=sys.stderr, end="")
        if (message.get("reason") == "compiler-artifact"
                and message.get("target", {}).get("name") == "heresia"
                and message.get("target", {}).get("kind") == ["bin"]
                and message.get("executable")):
            executable = Path(message["executable"])
    if result.returncode:
        return [("FAIL", "release-build", f"exited with {result.returncode}", "fix the build")]
    if executable is None or not executable.is_file():
        return [("INCONCLUSIVE", "release-build", "Cargo did not report a runnable binary", "check Cargo target settings")]
    build = ("PASS", "release-build", "succeeded", "")
    exe = executable
    baseline = json.loads(BASELINE.read_text(encoding="utf-8"))
    outcomes = [build]
    # Let the benchmark build's load decay before judging the environment.
    time.sleep(float(os.environ.get("HERESIA_PERF_SETTLE", "45")))
    load = os.getloadavg()[0] if hasattr(os, "getloadavg") else 0.0
    for scenario, spec in baseline["scenarios"].items():
        samples = {}
        for _ in range(3):
            out = subprocess.run([str(exe), "benchmark", "--processes", str(spec["processes"]), "--frames", str(spec["frames"])], cwd=ROOT, capture_output=True, text=True)
            if out.returncode != 0:
                outcomes.append(("INCONCLUSIVE", f"bench:{scenario}", f"benchmark exited with {out.returncode}", "run it by hand"))
                break
            for key, value in json.loads(out.stdout).items():
                if isinstance(value, (int, float)):
                    samples.setdefault(key, []).append(float(value))
        for metric, rule in spec["metrics"].items():
            values = samples.get(metric)
            if not values:
                outcomes.append(("INCONCLUSIVE", f"bench:{scenario}", f"{metric} missing", ""))
                continue
            value = statistics.median(values)
            cv = (statistics.pstdev(values) / statistics.mean(values)) if len(values) > 1 and statistics.mean(values) else 0.0
            if cv > baseline["environment"]["max_cv"] or load > baseline["environment"]["max_load_avg"]:
                outcomes.append(("INCONCLUSIVE", f"bench:{scenario}", f"{metric}={value:.3f} cv={cv:.2f} load={load:.1f}", "rerun on a quiet machine"))
                continue
            base, budget = rule.get("baseline"), rule.get("budget")
            verdict, why = "PASS", f"{metric}={value:.3f} baseline={base} budget={budget}"
            if budget is not None and value > budget:
                verdict, why = "FAIL", f"{metric}={value:.3f} > budget={budget} (baseline={base})"
            elif base:
                dev = (value - base) / base
                if dev > rule.get("fail_rel", 0.5):
                    verdict, why = "FAIL", f"{metric}={value:.3f} baseline={base} deviation={dev:+.0%} > fail_rel"
                elif dev > rule.get("warn_rel", 0.2):
                    verdict, why = "WARN", f"{metric}={value:.3f} baseline={base} deviation={dev:+.0%} > warn_rel"
            outcomes.append((verdict, f"bench:{scenario}", why, "profile the projection/UI stage before touching the threshold" if verdict != "PASS" else ""))
    return outcomes


def report(outcomes):
    print(f"\n{'verdict':<14} {'step':<18} cause")
    for verdict, name, cause, remedy in outcomes:
        print(f"{verdict:<14} {name:<18} {cause}{(' (' + remedy + ')') if remedy else ''}")
    worst = min((o[0] for o in outcomes), key=lambda v: ORDER[v])
    print(f"OVERALL {worst}")
    return 0 if worst in ("PASS", "WARN") else 1


def main(argv=None):
    tasks = {task.__name__: task for task in (fmt, metadata, check, clippy, test, docs, audit, gate, bench)}
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("task", choices=(*tasks, "help"))
    args = parser.parse_args(argv)
    if args.task == "help":
        parser.print_help()
        return 0
    return report(list(tasks[args.task]()))


if __name__ == "__main__":
    raise SystemExit(main())
