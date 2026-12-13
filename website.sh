#!/usr/bin/env bash
set -euo pipefail

usage() {
    printf 'Usage: ./website.sh\n       ./website.sh --stage-live NEW_DIRECTORY [--catalog VERIFIED_JSON]\n\nWithout arguments it serves a fresh, disposable preview on loopback.\n--stage-live builds the production-shaped stage for Wrangler without deploying.\n'
}
root="$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
if [[ ( $# -eq 2 || ( $# -eq 4 && $3 == --catalog && -n $4 ) ) && $1 == --stage-live && -n $2 ]]; then
    if [[ -e $2 || -L $2 ]]; then
        printf 'Choose a nonexistent website stage directory.\n' >&2
        exit 2
    fi
    exec python3 -B "$root/site/build.py" --output "$2" --site-url https://heresia.axxa.dev "${@:3}"
fi
case $#:${1:-} in
    1:--help|1:-h) usage; exit 0 ;;
    0:) ;;
    *) usage >&2; exit 2 ;;
esac
exec python3 -B - "$root" <<'PY'
from pathlib import Path
import subprocess
import sys
import tempfile

root = Path(sys.argv[1])
with tempfile.TemporaryDirectory(prefix='heresia-site-preview-') as work:
    child = subprocess.Popen([sys.executable, '-B', str(root / 'site' / 'build.py'),
                              '--output', str(Path(work) / 'site'), '--serve', '--port', '0'])
    try:
        status = child.wait()
    except KeyboardInterrupt:
        # The terminal interrupts the child too; wait for it before removing the stage.
        status = child.wait()
    raise SystemExit(status)
PY
