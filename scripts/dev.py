#!/usr/bin/env python3
"""Build without installing, or preflight and deploy a Linux desktop build on MSI/HP."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
from release_paths import encoded_flags

ROOT = Path(__file__).resolve().parents[1]
DESKTOPS = {'msi': None, 'hp': 'hp'}
PROGRAM = 'heresia'
PROGRAMS = (PROGRAM, 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host',
            'heresia-native-host', 'heresia-diag', 'heresia-store-fetch')
ICON = f'{PROGRAM}.svg'
ICON_SOURCE = ROOT / 'assets/icon/heresia-cu-fundal-dark-preview.svg'
MAX_ICON_BYTES = 1024**2
MAX_ARTIFACT_BYTES = 512 * 1024**2


class Failure(Exception):
    pass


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
    if os.path.lexists(out):
        raise Failure('choose a new desktop stage directory')
    release = build('release')
    binaries = [release / name for name in PROGRAMS]
    out.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix='.incoming-', dir=out) as scratch:
        for binary in binaries:
            if not binary.is_file() or binary.is_symlink() or not os.access(binary, os.X_OK):
                raise Failure('built desktop or plugin worker missing or invalid')
            pending = Path(scratch) / binary.name
            shutil.copy2(binary, pending)
            describe(pending)
        pending_icon = Path(scratch) / ICON
        shutil.copyfile(ICON_SOURCE, pending_icon)
        describe(pending_icon)
        for name in (*PROGRAMS[1:], ICON, PROGRAM):
            (Path(scratch) / name).replace(out / name)
    print('release: desktop and plugin workers staged; nothing installed')
    return out


def describe(path):
    icon = path.name == ICON
    if path.is_symlink() or not path.is_file() or (not icon and not os.access(path, os.X_OK)):
        raise Failure('staged desktop icon missing or invalid' if icon else
                      'staged desktop or plugin worker missing or invalid')
    glibc = ()
    if not icon:
        header = subprocess.run(['readelf', '-W', '-h', '-V', path], env=dict(os.environ, LC_ALL='C'),
                                text=True, capture_output=True, check=True).stdout
        if not re.search(r'^\s*Machine:\s+Advanced Micro Devices X86-64\s*$', header, re.M):
            raise Failure('expected a Linux x86-64 desktop executable')
        glibc = max(((int(a), int(b)) for a, b in re.findall(r'\bGLIBC_(\d+)\.(\d+)\b', header)), default=())
    with path.open('rb') as payload:
        size = os.fstat(payload.fileno()).st_size
        if not 0 < size <= (MAX_ICON_BYTES if icon else MAX_ARTIFACT_BYTES):
            raise Failure('staged desktop icon has invalid size' if icon else
                          'staged desktop executable has invalid size')
        digest = hashlib.file_digest(payload, 'sha256').hexdigest()
    return glibc, digest, str(size)


def on_target(alias, installer, mode, info, payload=None):
    arguments = [mode, *info]
    host = DESKTOPS[alias]
    if host is None:
        command = [sys.executable, '-c', installer, *arguments]
    else:
        remote = shlex.join(['python3', '-c', installer, *arguments])
        command = ['ssh', '-o', 'BatchMode=yes', '-o', 'ConnectTimeout=5', host, remote]
    try:
        result = subprocess.run(command, stdin=payload if payload is not None else subprocess.DEVNULL,
                                capture_output=True, text=True, timeout=300 if mode == 'install' else 15)
    except subprocess.TimeoutExpired:
        raise Failure(f'{alias.upper()}: {mode} timed out; inspect actual state before retrying') from None
    expected = 'READY' if mode == 'check' else f'VERIFIED {info[2]}'
    if result.returncode != 0 or result.stdout.strip() != expected:
        why = {
            'desktop architecture or artifact identity does not match',
            'desktop glibc is too old for the staged build',
            'existing launcher is not managed; left unchanged',
            'existing desktop entry is not managed; left unchanged',
            'existing desktop icon is not managed; left unchanged',
            'existing installation is not managed; left unchanged',
            'unsupported operation or artifact size',
            'artifact does not match preflight; installation left unchanged',
            'artifact larger than expected; installation left unchanged',
            'installed launcher did not verify; inspect it before retrying',
            'installation I/O failed; inspect actual state before retrying',
        }
        reason = next((line for line in result.stderr.splitlines() if line in why), None)
        raise Failure(f'{alias.upper()}: {mode} failed — {reason or "target did not verify"}')


def deploy(stage, aliases, check):
    files = [stage / name for name in (*PROGRAMS, ICON)]
    artifacts = [describe(binary) for binary in files]
    glibc = max(item[0] for item in artifacts)
    revision = hashlib.sha256(''.join(item[1] for item in artifacts).encode('ascii')).hexdigest()
    info = ['x86_64', '.'.join(map(str, glibc)), revision,
            *(field for _, digest, size in artifacts for field in (digest, size))]
    installer = Path(__file__).with_name('install-linux-user.py').read_text()
    for alias in aliases:
        on_target(alias, installer, 'check', info)
    if check:
        print('All selected desktops passed preflight; nothing installed')
        return
    with tempfile.TemporaryFile() as payload:
        for binary in files:
            with binary.open('rb') as source:
                shutil.copyfileobj(source, payload, length=1024 * 1024)
        for alias in aliases:
            payload.seek(0)
            on_target(alias, installer, 'install', info, payload)
            print(f'{alias.upper()}: user installation verified byte-for-byte in ~/.local/lib/heresia; '
                  'running instances keep their files until restarted')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    desktop = commands.add_parser('desktop', help='build desktop programs without installing')
    desktop.add_argument('--out', type=Path, help='stage an optimized desktop build in this new directory')
    install = commands.add_parser('deploy', help='install and verify on the selected desktops')
    install.add_argument('targets', nargs='+', choices=DESKTOPS)
    install.add_argument('--stage', type=Path, help='reuse this staged build instead of building')
    install.add_argument('--check', action='store_true', help='check targets and do not install')
    args = parser.parse_args()
    try:
        if args.command == 'desktop':
            if args.out is None:
                build('debug')
            else:
                build_desktop(args.out)
        else:
            if len(args.targets) != len(set(args.targets)):
                raise Failure('select each desktop only once')
            if args.stage is not None:
                deploy(args.stage, args.targets, args.check)
            else:
                target = ROOT / 'target'
                target.mkdir(exist_ok=True)
                with tempfile.TemporaryDirectory(prefix='desktop-deploy-', dir=target) as scratch:
                    stage = build_desktop(Path(scratch) / 'linux')
                    deploy(stage, args.targets, args.check)
    except Failure as error:
        print(error, file=sys.stderr)
        return 1
    except (subprocess.SubprocessError, OSError):
        print('Development command failed; inspect the build or selected desktop before retrying', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
