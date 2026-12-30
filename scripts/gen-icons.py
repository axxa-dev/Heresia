#!/usr/bin/env python3
"""Draw the pictures made from the sign, assets/icon/heresia.svg: Windows, macOS, home screen and Android.

Needs ImageMagick with librsvg. Run it after the sign changes and keep what it writes.
"""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
ICON = ROOT / 'assets/icon'
GROUND = '#07090a'
WINDOWS = (256, 128, 64, 48, 32, 24, 16)


def picture(out, size, sign=None, ground='none', *more):
    """The sign, `sign` pixels tall, in the middle of a square of `size`."""
    subprocess.run(['magick', '-background', 'none', '-density', '1200', str(ICON / 'heresia.svg'),
                    '-resize', f'{sign or size}x{sign or size}', '-background', ground, '-gravity', 'center',
                    '-extent', f'{size}x{size}', '-strip', *more, str(out)], check=True)


def main():
    picture(ICON / 'heresia.png', 512)
    # A home screen puts its own colour behind a transparent picture.
    picture(ICON / 'heresia-touch.png', 180, 128, GROUND)
    # Android cuts the picture to a shape of its own: all of the sign stands in the circle it always keeps.
    picture(ROOT / 'android/app/src/main/res/drawable-nodpi/sign.webp', 432, 214, 'none',
            '-define', 'webp:lossless=true')
    # The home screen shows it by itself.
    picture(ROOT / 'android/app/src/main/res/drawable-nodpi/mark.webp', 432, 416, 'none', '-define', 'webp:lossless=true')
    picture(ICON / 'heresia-icon.ico', 256, None, 'none', '-define',
            'icon:auto-resize=' + ','.join(map(str, WINDOWS)))


if __name__ == '__main__':
    main()
