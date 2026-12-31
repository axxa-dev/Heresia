#!/usr/bin/env python3
"""Build Heresia's desktop programs, stage them in a new directory, or put them on your own computers."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import devices
from devices import Failure
from release_paths import encoded_flags

ROOT = Path(__file__).resolve().parents[1]
PROGRAMS = ('heresia', 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host',
            'heresia-native-host', 'heresia-diag', 'heresia-store-fetch')
ICON = 'heresia.svg'
ICON_SOURCE = ROOT / 'assets/icon/heresia.svg'


def build(profile):
    target = ROOT / 'target' / 'desktop-build'
    args = ['build', '--locked', '-p', 'heresia-app', '-p', 'heresia-ui', '-p', 'heresia-diag',
            '-p', 'heresia-store-fetch', '--bins', '--target-dir', str(target)]
    if profile == 'release':
        args.append('--release')
    command = ['zsh', '-lic', 'export TMPDIR=$HOME/.tmp TMP=$HOME/.tmp TEMP=$HOME/.tmp; '
               'export HERESIA_UPDATE_CHANNEL=dev; exec cargo "$@"', 'cargo', *args]
    if profile == 'release':
        subprocess.run(command, cwd=ROOT, check=True, env=dict(os.environ, CARGO_ENCODED_RUSTFLAGS=encoded_flags()))
    else:
        subprocess.run(command, cwd=ROOT, check=True)
    return target / profile


def build_desktop(out):
    """An optimized build and its icon in the new directory `out`, which is there only once it is whole."""
    if os.path.lexists(out):
        raise Failure('choose a new desktop stage directory')
    release = build('release')
    for name in PROGRAMS:
        program = release / name
        runs = program.is_file() and not program.is_symlink() and os.access(program, os.X_OK)
        if not runs or (devices.asks_for(program) or ('',))[0] != 'x86_64':
            raise Failure(f'{name} is not there after the build, or is not a Linux x86-64 program')
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f'.{out.name}-', dir=out.parent) as scratch:
        incoming = Path(scratch) / out.name
        incoming.mkdir()
        for name in PROGRAMS:
            shutil.copy2(release / name, incoming)
        shutil.copyfile(ICON_SOURCE, incoming / ICON)
        incoming.rename(out)
    print('release: desktop and plugin workers staged; nothing installed')


def main(arguments=None):
    parser = argparse.ArgumentParser(prog='./dev.sh', description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    desktop = commands.add_parser('desktop', help='build desktop programs without installing')
    desktop.add_argument('--out', type=Path, help='stage an optimized desktop build in this new directory')
    commands.add_parser('deploy', help='build, install and verify on your own computers; ./dev.sh deploy --help says more')
    arguments = sys.argv[1:] if arguments is None else arguments
    if arguments[:1] == ['deploy']:
        return devices.main(arguments)  # the way of every project of theirs: dev.toml says what this one is
    args = parser.parse_args(arguments)
    if args.out is None:
        build('debug')
    else:
        build_desktop(args.out)
    return 0


if __name__ == '__main__':
    devices.ended(main)
