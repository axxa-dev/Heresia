#!/usr/bin/env python3
"""Package the offline V5 brand editor from the original artwork and Workbench demo."""
import argparse
import base64
import hashlib
import json
import re
import runpy
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CONCEPT = ROOT / 'assets/concept/heresia-brand-studio-v5.html'
TEMPLATE = ROOT / 'site/src/brand/studio.html.in'
SCHEMA = ROOT / 'assets/concept/heresia-brand-schema-v5.json'
ICON = ROOT / 'assets/icon'
FONT = ROOT / 'crates/heresia-ui/assets/fonts/Quicksand[wght].ttf'
DEMO = ROOT / 'site/src/demo'
DEMO_SCREENS = ('apps', 'performance', 'services', 'containers', 'actions')
FEATURE_GLYPHS = ('apps', 'performance', 'services', 'containers', 'extension', 'settings')


def data_uri(path, mime):
    return f'data:{mime};base64,' + base64.b64encode(path.read_bytes()).decode('ascii')


def inline_json(value):
    # Embedded data may contain SVG and HTML. Keep it inside its non-executable script element.
    return json.dumps(value, ensure_ascii=False, separators=(',', ':')).replace('<', r'\u003c')


def studio_html(glyph=None):
    if glyph is None:
        glyph = runpy.run_path(str(ROOT / 'site/build.py'))['glyph']
    studio = TEMPLATE.read_text(encoding='utf-8')
    project = json.loads(SCHEMA.read_text(encoding='utf-8'))
    if (project.get('product'), project.get('version'), project.get('transparent')) != ('heresia', 5, True):
        raise ValueError('Expected the transparent Heresia V5 starter schema')
    marks = {
        key: {'svg': (ICON / filename).read_text(encoding='utf-8')}
        for key, filename in {
            'mark-dark': 'heresia-transparent-dark-preview.svg',
            'mark-light': 'heresia-transparent-light-preview.svg',
            'plated-dark': 'heresia-cu-fundal-dark-preview.svg',
            'plated-light': 'heresia-cu-fundal-light-preview.svg',
        }.items()
    }
    demo_css = (DEMO / 'window.css').read_text(encoding='utf-8').removeprefix('@charset "UTF-8";\n')
    demo_css = demo_css.replace(':root:not([data-theme=dark])', '.official-workbench[data-window-theme=light]')
    demo_css = demo_css.replace(':root[data-theme=light]', '.official-workbench[data-window-theme=light]')
    markup = re.sub(r'\{\{glyph ([a-z0-9-]+)\}\}', lambda match: glyph(match[1]),
                    (DEMO / 'window.html').read_text(encoding='utf-8'))
    if '{{' in markup:
        raise ValueError('Unexpanded Workbench markup')
    demo_boot = (DEMO / 'window.js').read_text(encoding='utf-8')
    if '</script' in demo_boot.lower():
        raise ValueError('Workbench script contains a raw script end tag')
    slots = {
        '@FONT@': data_uri(FONT, 'font/ttf'),
        '@ASSETS@': inline_json({'marks': marks, 'glyphs': {key: glyph(key) for key in FEATURE_GLYPHS}}),
        '@DEMO_CSS@': demo_css,
        '@WORKBENCH@': inline_json({'markup': markup}),
        '@DEMO_BOOT@': demo_boot,
        '@DEMO_SCREENS@': inline_json(DEMO_SCREENS),
        '@PROJECT@': inline_json(project),
    }
    for slot, value in slots.items():
        if studio.count(slot) != 1:
            raise ValueError(f'Expected one studio template slot: {slot}')
        studio = studio.replace(slot, value)
    app, = re.findall(r'<script>(.*?)</script>', studio, re.S)
    capture, = re.findall(r'<script id="workbench-capture" type="text/plain">(.*?)</script>', studio, re.S)
    hashes = ' '.join(f"'sha256-{base64.b64encode(hashlib.sha256(script.encode()).digest()).decode('ascii')}'"
                      for script in (app, capture))
    policy = (f"default-src 'none'; script-src {hashes}; style-src 'unsafe-inline'; "
              "img-src data: blob:; font-src data:; frame-src data:; connect-src 'none'; "
              "base-uri 'none'; form-action 'none'")
    if studio.count('@CSP@') != 1:
        raise ValueError('Expected one studio template policy slot')
    return studio.replace('@CSP@', policy)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, default=ROOT / 'target/brand-studio/heresia-brand-studio.html')
    parser.add_argument('--check-concept', action='store_true', help='Check the directly openable editor beside the source schema')
    args = parser.parse_args()
    html = studio_html()
    if args.check_concept:
        if not CONCEPT.is_file() or CONCEPT.read_text(encoding='utf-8') != html:
            parser.exit(1, 'The concept editor is stale; regenerate with --out assets/concept/heresia-brand-studio-v5.html\n')
        return
    if args.out.resolve() == TEMPLATE:
        parser.error('--out must not overwrite the studio template')
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(html, encoding='utf-8')
    print(args.out)
    schema = args.out.with_name(SCHEMA.name)
    if schema.resolve() != SCHEMA:
        schema.write_bytes(SCHEMA.read_bytes())
    print(schema)


if __name__ == '__main__':
    main()
