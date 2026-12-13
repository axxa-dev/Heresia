#!/usr/bin/env bash
set -euo pipefail

usage() {
    printf '%s\n' 'Usage: ./store-demo.sh' '' \
        'Builds and opens the Linux extension store with one locally signed test package.' \
        'Try Settings → Extensions → Review Store package, then uninstall it.' \
        'No public catalog, application updates or personal application profile is used.'
}
case $#:${1:-} in
    0:) ;;
    1:--help|1:-h) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac
if [[ $(uname -s) != Linux ]]; then
    printf 'The isolated store demo is available on Linux. The read-only --demo works separately.\n' >&2
    exit 1
fi

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
cargo build --locked --profile store-demo -p heresia-app -p heresia-ui --features heresia-ui/store-demo
exec python3 - <<'PY'
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile


def interrupted(_signal, _frame):
    raise KeyboardInterrupt


signal.signal(signal.SIGTERM, interrupted)
metadata = subprocess.check_output(['cargo', 'metadata', '--locked', '--format-version=1', '--no-deps'])
os.umask(0o077)
artifacts = Path(json.loads(metadata)['target_directory']) / 'store-demo'
with tempfile.TemporaryDirectory(prefix='session-', dir=artifacts.resolve()) as temp:
    root = Path(temp)
    config = root / 'config' / 'heresia'
    config.mkdir(mode=0o700, parents=True)
    for name in ('home', 'cache', 'data', 'state', 'tmp'):
        (root / name).mkdir(mode=0o700)
    # Inherit the display and locale, not the bus, proxy, store, or profile settings.
    keys = ('PATH', 'LANG', 'LC_ALL', 'LC_CTYPE', 'DISPLAY', 'XAUTHORITY', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR')
    env = {key: os.environ[key] for key in keys if key in os.environ}
    env.update(HOME=str(root / 'home'), TMPDIR=str(root / 'tmp'),
               XDG_CONFIG_HOME=str(root / 'config'), XDG_DATA_HOME=str(root / 'data'),
               XDG_STATE_HOME=str(root / 'state'), XDG_CACHE_HOME=str(root / 'cache'),
               HERESIA_STORE_DEMO_DIR=str(root))
    print('Opening Settings → Extensions with a signed, disposable test catalog.', flush=True)
    app = subprocess.Popen([str(artifacts / 'heresia-ui'), '--config', str(config / 'settings.toml'),
                            '--renderer', 'software'], env=env, start_new_session=True)
    try:
        raise SystemExit(app.wait())
    except KeyboardInterrupt:
        if app.poll() is None:
            os.killpg(app.pid, signal.SIGTERM)
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(app.pid, signal.SIGKILL)
                app.wait()
        raise SystemExit(130)
PY
