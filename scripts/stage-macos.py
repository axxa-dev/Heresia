#!/usr/bin/env python3
"""Stage a locally signed Heresia.app from the native desktop build; never install it."""
import argparse
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
PROGRAMS = ('heresia-ui', 'heresia', 'heresia-wasm-host', 'heresia-wasm-canvas-host',
            'heresia-native-host', 'heresia-store-fetch')
ICON = ROOT / 'assets/icon/heresia-cu-fundal-dark-preview.png'
ICON_SIZES = ((16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1),
              (256, 2), (512, 1))


def stage(programs, out):
    if sys.platform != 'darwin':
        raise ValueError('staging a macOS bundle requires macOS')
    for name in ('sips', 'iconutil', 'codesign'):
        if shutil.which(name) is None:
            raise ValueError(f'{name} is required')
    for name in PROGRAMS:
        binary = programs / name
        if binary.is_symlink() or not binary.is_file() or not os.access(binary, os.X_OK):
            raise ValueError(f'missing desktop executable: {name}')
    out.mkdir(parents=True, exist_ok=True)
    bundle = out / 'Heresia.app'
    if os.path.lexists(bundle):
        raise ValueError('Heresia.app already exists; choose a different output directory')
    with (ROOT / 'Cargo.toml').open('rb') as source:
        version = tomllib.load(source)['workspace']['package']['version']
    with tempfile.TemporaryDirectory(prefix='.heresia-bundle-', dir=out) as work:
        work = Path(work)
        candidate = work / bundle.name
        contents = candidate / 'Contents'
        binary_dir = contents / 'MacOS'
        resources = contents / 'Resources'
        binary_dir.mkdir(parents=True)
        resources.mkdir()
        for name in PROGRAMS:
            shutil.copy2(programs / name, binary_dir / name)
        for name in ('LICENSE', 'NOTICE'):
            shutil.copyfile(ROOT / name, resources / name)
        iconset = work / 'Heresia.iconset'
        iconset.mkdir()
        for points, scale in ICON_SIZES:
            suffix = '@2x' if scale == 2 else ''
            pixels = str(points * scale)
            subprocess.run(['sips', '-z', pixels, pixels, ICON, '--out',
                            iconset / f'icon_{points}x{points}{suffix}.png'], check=True,
                           stdout=subprocess.DEVNULL)
        subprocess.run(['iconutil', '-c', 'icns', '-o', resources / 'Heresia.icns', iconset], check=True)
        with (contents / 'Info.plist').open('xb') as file:
            plistlib.dump({
                'CFBundleName': 'Heresia',
                'CFBundleDisplayName': 'Heresia',
                'CFBundleIdentifier': 'io.github.DarkPhilosophy.Heresia',
                'CFBundleExecutable': 'heresia-ui',
                'CFBundleIconFile': 'Heresia.icns',
                'CFBundlePackageType': 'APPL',
                'CFBundleShortVersionString': version,
                'CFBundleVersion': os.environ.get('HERESIA_BUILD_NUMBER', '1'),
                'LSApplicationCategoryType': 'public.app-category.utilities',
                'NSHighResolutionCapable': True,
            }, file)
        for name in PROGRAMS:
            if name != 'heresia-ui':
                subprocess.run(['codesign', '--force', '--sign', '-', binary_dir / name], check=True)
        subprocess.run(['codesign', '--force', '--sign', '-', candidate], check=True)
        subprocess.run(['codesign', '--verify', '--strict', '--deep', candidate], check=True)
        if os.path.lexists(bundle):
            raise ValueError('Heresia.app appeared while staging; nothing was replaced')
        candidate.rename(bundle)
    return bundle


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--programs', required=True, type=Path, help='directory emitted by the desktop build')
    parser.add_argument('--out', required=True, type=Path, help='parent of the new application bundle')
    args = parser.parse_args()
    try:
        print(stage(args.programs, args.out))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'stage-macos: {error}\n')


if __name__ == '__main__':
    main()
