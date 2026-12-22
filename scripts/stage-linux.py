#!/usr/bin/env python3
"""Stage the Linux release programs and their desktop metadata in a new directory; never replace an older stage."""
import argparse
from pathlib import Path
import shutil
import sys

ROOT = Path(__file__).resolve().parents[1]
APPLICATION_ID = 'io.github.DarkPhilosophy.Heresia'
# The Linux programs `build.sh desktop` emits; the application ships no extension.
PROGRAMS = ('heresia', 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host', 'heresia-native-host',
            'heresia-store-fetch', 'heresia-diag')
ICON = f'share/icons/hicolor/scalable/apps/{APPLICATION_ID}.svg'
METADATA = (
    (f'packaging/linux/{APPLICATION_ID}.desktop', f'share/applications/{APPLICATION_ID}.desktop'),
    (f'packaging/linux/{APPLICATION_ID}.metainfo.xml', f'share/metainfo/{APPLICATION_ID}.metainfo.xml'),
    ('assets/icon/heresia-cu-fundal-dark-preview.svg', ICON),
    ('LICENSE', 'share/licenses/heresia/LICENSE'),
    ('NOTICE', 'share/licenses/heresia/NOTICE'),
)


def stage(programs, out):
    for name in PROGRAMS:
        if not (programs / name).is_file():
            raise ValueError(f'missing release program: {programs / name}')
    out.mkdir(parents=True, exist_ok=False)
    for name in PROGRAMS:
        target = out / 'bin' / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(programs / name, target)
    for source, target in METADATA:
        destination = out / target
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / source, destination)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--programs', type=Path, default=ROOT / 'target/release', help='directory build.sh emitted')
    parser.add_argument('--out', type=Path, default=ROOT / 'target/distribution/linux', help='new staging directory')
    args = parser.parse_args()
    try:
        print(stage(args.programs, args.out))
    except (OSError, ValueError) as error:
        sys.exit(f'stage-linux: {error}')


if __name__ == '__main__':
    main()
