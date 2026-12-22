#!/usr/bin/env bash
set -euo pipefail

usage() {
    printf 'Usage: ./check.sh [gate|fmt|metadata|check|clippy|test|docs|audit|bench]\n\nDefault: full strict gate (fmt, metadata, clippy, test, audit). Check, docs and bench run separately.\n'
}
if [[ $# -gt 1 ]]; then usage >&2; exit 2; fi
task="${1-gate}"
case "$task" in
    -h|--help) usage; exit 0 ;;
    gate|fmt|metadata|check|clippy|test|docs|audit|bench) ;;
    *) usage >&2; exit 2 ;;
esac

root="$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd -- "$root"
exec cargo xtask "$task"
