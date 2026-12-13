#!/usr/bin/env python3
"""Generate the marked changelog region from docs/changes.json; --check never writes."""
import argparse
from datetime import date
import html
import json
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
CHANGELOG = Path('.github/CHANGELOG.md')
START = '<!-- CHANGES-START -->'
END = '<!-- CHANGES-END -->'


def replace_block(text, body):
    if text.count(START) != 1 or text.count(END) != 1:
        raise ValueError('Expected exactly one pair of CHANGES markers')
    before, rest = text.split(START, 1)
    _, end, after = rest.partition(END)
    if not end:
        raise ValueError('Reversed CHANGES markers')
    newline = '\r\n' if rest.startswith('\r\n') else '\n'
    return before + START + newline + body.rstrip().replace('\n', newline) + newline + END + after


def markdown(value):
    if not isinstance(value, str) or not value.strip() or any(ord(c) < 32 for c in value):
        raise ValueError('Expected nonempty single-line documentation text')
    return html.escape(value, quote=False).replace('|', '&#124;')


def changes(data):
    if not isinstance(data, dict) or set(data) != {'unreleased', 'releases'}:
        raise ValueError('Unexpected changelog source shape')
    if not isinstance(data['releases'], list):
        raise ValueError('Expected a release list')
    sections = [('Unreleased', data['unreleased'])]
    versions = set()
    for release in data['releases']:
        if not isinstance(release, dict) or set(release) != {'version', 'date', 'sections'}:
            raise ValueError('Unexpected release shape')
        version, released = release['version'], release['date']
        if (not isinstance(version, str) or not re.fullmatch(r'\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?', version)
                or version in versions):
            raise ValueError('Invalid or duplicate release version')
        if not isinstance(released, str) or date.fromisoformat(released).isoformat() != released:
            raise ValueError('Invalid release date')
        versions.add(version)
        sections.append((f'{version} — {released}', release['sections']))

    rendered = []
    for heading, groups in sections:
        if not isinstance(groups, dict):
            raise ValueError('Expected changelog categories')
        lines = [f'## {heading}']
        for category, bullets in groups.items():
            if not isinstance(bullets, list):
                raise ValueError('Expected a list of change entries')
            if bullets:
                lines += ['', f'### {markdown(category)}', '']
                lines += [f'- {markdown(bullet)}' for bullet in bullets]
        if len(lines) == 1:
            lines += ['', 'No changes recorded.']
        rendered.append('\n'.join(lines))
    return '\n\n'.join(rendered)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true', help='Refuse a stale generated region; write nothing')
    args = parser.parse_args()
    try:
        data = json.loads((ROOT / 'docs/changes.json').read_text(encoding='utf-8'))
        path = ROOT / CHANGELOG
        original = path.read_bytes().decode('utf-8')
        rendered = replace_block(original, changes(data))
        if rendered == original:
            return 0
        if args.check:
            print(f'{CHANGELOG.as_posix()} is stale; run python3 scripts/gen-docs.py', file=sys.stderr)
            return 1
        path.write_bytes(rendered.encode('utf-8'))
        print(f'Updated {CHANGELOG.as_posix()}')
    except (OSError, ValueError) as error:
        print(f'Documentation generation failed: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
