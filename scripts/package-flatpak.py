#!/usr/bin/env python3
"""Build a local, unsigned Flatpak bundle of Heresia from source inside the Freedesktop SDK; publish nothing.

The source the bundle is built from is copied from this checkout (only what Cargo reads), every crate of Cargo.lock is
vendored next to it and the build runs offline in the SDK. The result is target/distribution/flatpak-*/Heresia.flatpak.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ID = 'io.github.DarkPhilosophy.Heresia'
ICON = 'assets/icon/heresia-cu-fundal-dark-preview.svg'
RUNTIME = '26.08'
# The programs the stage ships (scripts/stage-linux.py) are the programs the bundle installs.
sys.path.insert(0, str(ROOT / 'scripts'))
from importlib import import_module  # noqa: E402

PROGRAMS = import_module('stage-linux').PROGRAMS
PACKAGES = ('heresia-app', 'heresia-ui', 'heresia-store-fetch', 'heresia-diag')
INCLUDED = re.compile(r'include_(?:bytes|str)!\(\s*"([^"]+)"')


def run(*args, **kwargs):
    subprocess.run(args, check=True, cwd=ROOT, **kwargs)


def build_commands():
    packages = ' '.join(f'-p {package}' for package in PACKAGES)
    bins = ' '.join(f'--bin {program}' for program in PROGRAMS)
    return [
        'rustc --version',
        f'cargo build --release --locked --offline {packages} {bins}',
        *(f'install -Dm755 target/release/{program} /app/bin/{program}' for program in PROGRAMS),
        f'install -Dm644 packaging/linux/{ID}.desktop /app/share/applications/{ID}.desktop',
        f'install -Dm644 packaging/linux/{ID}.metainfo.xml /app/share/metainfo/{ID}.metainfo.xml',
        f'install -Dm644 {ICON} /app/share/icons/hicolor/scalable/apps/{ID}.svg',
        'install -Dm644 LICENSE /app/share/licenses/heresia/LICENSE',
        'install -Dm644 NOTICE /app/share/licenses/heresia/NOTICE',
    ]


def check():
    """The desktop metadata agrees with the workspace and passes the validators the store and Flathub use."""
    version = tomllib.loads((ROOT / 'Cargo.toml').read_text())['workspace']['package']['version']
    xml = ET.parse(ROOT / f'packaging/linux/{ID}.metainfo.xml').getroot()
    release = xml.find('releases/release')
    if xml.findtext('id') != ID or release is None or release.get('version') != version:
        raise SystemExit('the AppStream id or release version differs from the workspace')
    for command in ('appstreamcli', 'desktop-file-validate'):
        if not shutil.which(command):
            raise SystemExit(f'required metadata validator missing: {command}')
    run('appstreamcli', 'validate', '--no-net', str(ROOT / f'packaging/linux/{ID}.metainfo.xml'))
    run('desktop-file-validate', str(ROOT / f'packaging/linux/{ID}.desktop'))


def included_outside_crates():
    """Files outside `crates/` the code compiles in, read from its include_bytes!/include_str!."""
    found = set()
    for source in sorted((ROOT / 'crates').rglob('*.rs')):
        for relative in INCLUDED.findall(source.read_text(encoding='utf-8', errors='replace')):
            path = (source.parent / relative).resolve()
            if path.is_relative_to(ROOT) and not path.is_relative_to(ROOT / 'crates'):
                found.add(path.relative_to(ROOT).as_posix())
    return sorted(found)


def source_parts():
    return list(dict.fromkeys([
        'Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', 'LICENSE', 'NOTICE', 'build-support', 'crates', 'vendor',
        'xtask', '.cargo', 'languages', 'packaging/linux', ICON, *included_outside_crates()]))


def stage(destination):
    """Copy what Cargo reads into a fresh directory; refuse links and anything credential-like."""
    destination.mkdir(parents=True, exist_ok=False)

    def validate(path):
        # A link to a file of this checkout (the artwork the interface compiles in) is copied as that file; any
        # other link is refused, so nothing from outside the checkout enters the bundle's source.
        if path.is_symlink() and not (path.resolve().is_file() and path.resolve().is_relative_to(ROOT)):
            raise SystemExit(f'source snapshot refuses symbolic link: {path.relative_to(ROOT)}')
        if path.name.startswith('.env') or path.suffix in ('.pem', '.key'):
            raise SystemExit('source snapshot contains a credential-like file')

    def omitted(folder, entries):
        skip = []
        for entry in entries:
            path = Path(folder) / entry
            if entry == 'target' and path.is_dir():
                skip.append(entry)
            else:
                validate(path)
        return skip

    for name in source_parts():
        source = ROOT / name
        if not source.exists():
            continue
        validate(source)
        target = destination / name
        target.parent.mkdir(parents=True, exist_ok=True)
        if source.is_dir():
            shutil.copytree(source, target, ignore=omitted)
        else:
            shutil.copy2(source, target)
    for source in sorted(destination.glob('crates/**/*.rs')):
        for relative in INCLUDED.findall(source.read_text(encoding='utf-8', errors='replace')):
            if not (source.parent / relative).is_file():
                raise SystemExit(f'{source.relative_to(destination)} includes {relative}, which the copy lacks')


def vendor_crates(source):
    """Every crate of Cargo.lock copied into the staged source, and Cargo told to read them there."""
    replacement = subprocess.run(
        ['cargo', 'vendor', '--locked', '--versioned-dirs', str(source / '.cargo-vendor')],
        cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE).stdout
    config = source / '.cargo/config.toml'
    config.parent.mkdir(parents=True, exist_ok=True)
    replacement = replacement.replace(str(source / '.cargo-vendor'), '.cargo-vendor')
    with config.open('a') as written:
        written.write('\n' + replacement)


def flatpak():
    check()
    output = ROOT / 'target/distribution'
    output.mkdir(parents=True, exist_ok=True)
    workspace = Path(tempfile.mkdtemp(prefix='flatpak-', dir=output))
    source = workspace / 'source'
    stage(source)
    vendor_crates(source)
    # The build's identity crosses into the sandbox, which sees none of the host's environment.
    identity = {name: os.environ[name] for name in ('HERESIA_BUILD_NUMBER', 'HERESIA_UPDATE_CHANNEL')
                if os.environ.get(name)}
    manifest = {
        'app-id': ID, 'runtime': 'org.freedesktop.Platform', 'runtime-version': RUNTIME,
        'sdk': 'org.freedesktop.Sdk', 'sdk-extensions': ['org.freedesktop.Sdk.Extension.rust-stable'],
        'command': 'heresia',
        'build-options': {
            'append-path': '/usr/lib/sdk/rust-stable/bin',
            'env': {'CARGO_NET_OFFLINE': 'true', **identity},
        },
        # A process monitor reads the host's processes and services: it needs the host's process view and bus.
        'finish-args': ['--share=network', '--share=ipc', '--socket=wayland', '--socket=fallback-x11',
                        '--device=dri', '--talk-name=org.freedesktop.secrets', '--talk-name=org.freedesktop.Flatpak',
                        '--system-talk-name=org.freedesktop.systemd1', '--filesystem=host:ro'],
        'modules': [{'name': 'heresia', 'buildsystem': 'simple', 'build-commands': build_commands(),
                     'sources': [{'type': 'dir', 'path': str(source)}]}],
    }
    manifest_path = workspace / f'{ID}.json'
    manifest_path.write_text(json.dumps(manifest, indent=2) + '\n')
    run('flatpak-builder', '--user', '--disable-rofiles-fuse', '--repo=' + str(workspace / 'repo'),
        str(workspace / 'build'), str(manifest_path))
    run('flatpak', 'build-bundle', str(workspace / 'repo'), str(workspace / 'Heresia.flatpak'), ID)
    print(workspace / 'Heresia.flatpak')


if __name__ == '__main__':
    if sys.argv[1:] == ['check']:
        check()
    elif sys.argv[1:] in ([], ['flatpak']):
        flatpak()
    else:
        raise SystemExit('usage: package-flatpak.py [check|flatpak]')
