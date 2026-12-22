#!/usr/bin/env python3
"""Generate or check the one web image from the two approved transparent marks."""
import argparse
from pathlib import Path
import re
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
SVG = 'http://www.w3.org/2000/svg'
PAINT = {'fill', 'stroke', 'fill-opacity', 'stroke-opacity'}
ET.register_namespace('', SVG)


def merge(dark_path, light_path):
    dark, light = (ET.parse(path).getroot() for path in (dark_path, light_path))
    if dark.tag != f'{{{SVG}}}svg':
        raise ValueError('Expected SVG artwork')
    classes = {}

    def compare(a, b):
        if (a.tag != b.tag or a.attrib.keys() != b.attrib.keys() or len(a) != len(b)
                or (a.text or '').strip() != (b.text or '').strip()):
            raise ValueError('The approved images do not share their geometry')
        changes = tuple((key, b.get(key)) for key in sorted(a.attrib) if a.get(key) != b.get(key))
        for key, value in changes:
            if key not in PAINT or not re.fullmatch(r'#[0-9a-fA-F]{6}|none|(?:0|1)(?:\.[0-9]+)?', value):
                raise ValueError(f'A theme may change paint only: {key}')
        if changes:
            if 'class' in a.attrib:
                raise ValueError('Artwork already has a paint class')
            a.set('class', classes.setdefault(changes, f'p{len(classes)}'))
        a.tail = None
        if not (a.text or '').strip():
            a.text = None
        for aa, bb in zip(a, b, strict=True):
            compare(aa, bb)

    compare(dark, light)
    css = '@media(prefers-color-scheme:light){' + ''.join(
        f'.{name}{{' + ';'.join(f'{k}:{v}' for k, v in changes) + '}'
        for changes, name in classes.items()
    ) + '}'
    style = ET.Element(f'{{{SVG}}}style')
    style.text = css
    dark.insert(0, style)
    return (ET.tostring(dark, encoding='unicode') + '\n').encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('project', choices=('heresia', 'peersus'))
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    artwork = ROOT / 'assets/icon'
    stem = args.project
    data = merge(*(artwork / f'{stem}-transparent-{theme}-preview.svg' for theme in ('dark', 'light')))
    output = artwork / f'{stem}-web.svg'
    if args.check:
        if not output.is_file() or output.read_bytes() != data:
            parser.error('Adaptive SVG is stale; regenerate without --check')
    else:
        output.write_bytes(data)


if __name__ == '__main__':
    main()
