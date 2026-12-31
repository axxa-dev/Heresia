#!/usr/bin/env python3
"""Exercise the changelog CLI in a synthetic checkout."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name('gen-docs.py')
HEADER = '# Change history\n\nManual introduction.\n<!-- CHANGES-START -->\n'
FOOTER = '<!-- CHANGES-END -->\n\nManual notes.\n'


class Generation(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.generator = self.root / 'scripts/gen-docs.py'
        self.generator.parent.mkdir()
        shutil.copyfile(SCRIPT, self.generator)
        self.source = self.root / 'docs/changes.json'
        self.source.parent.mkdir()
        self.changelog = self.root / '.github/CHANGELOG.md'
        self.changelog.parent.mkdir()
        self.changelog.write_bytes((HEADER + 'old generated content\n' + FOOTER).encode())
        self.data = {
            'unreleased': {
                'Added': [], 'Fixed': ['Less <noise> & fewer | separators.'],
                'Development': [], 'Documentation': ['Clarify `bench`.'],
            },
            'releases': [{
                'version': '0.1.0', 'date': '2026-01-02',
                'sections': {'Added': ['A synthetic feature.'], 'Fixed': [],
                             'Development': [], 'Documentation': []},
            }],
        }
        self.write_source()

    def write_source(self):
        self.source.write_text(json.dumps(self.data), encoding='utf-8')

    def generate(self, *arguments):
        return subprocess.run([sys.executable, self.generator, *arguments], cwd=self.root.parent,
                              capture_output=True, text=True, timeout=10)

    def test_check_reports_stale_changelog_without_writing(self):
        original = self.changelog.read_bytes()
        result = self.generate('--check')
        self.assertEqual(result.returncode, 1)
        self.assertIn('.github/CHANGELOG.md is stale', result.stderr)
        self.assertEqual(self.changelog.read_bytes(), original)

    def test_render_matches_reference_style_and_keeps_outer_text(self):
        result = self.generate()
        self.assertEqual(result.returncode, 0, result.stderr)
        expected = (
            HEADER + '## Unreleased\n\n### Fixed\n\n- Less &lt;noise&gt; &amp; fewer &#124; separators.\n'
            '\n### Documentation\n\n- Clarify `bench`.\n\n'
            '## 0.1.0 — 2026-01-02\n\n### Added\n\n- A synthetic feature.\n' + FOOTER
        )
        self.assertEqual(self.changelog.read_bytes(), expected.encode('utf-8'))
        result = self.generate('--check')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.generate().stdout, '')

        self.data['unreleased']['Added'] = ['A change to the source.']
        self.write_source()
        self.assertEqual(self.generate('--check').returncode, 1)
        self.assertEqual(self.changelog.read_bytes(), expected.encode('utf-8'))

    def test_empty_changelog_uses_reference_placeholder(self):
        self.data['unreleased'] = dict.fromkeys(self.data['unreleased'], [])
        self.data['releases'] = []
        self.write_source()
        result = self.generate()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.changelog.read_bytes(), (HEADER + '## Unreleased\n\nNo changes recorded.\n' + FOOTER).encode())

    def test_crlf_checkout_keeps_manual_text_and_line_endings(self):
        self.changelog.write_bytes(self.changelog.read_bytes().replace(b'\n', b'\r\n'))
        result = self.generate()
        self.assertEqual(result.returncode, 0, result.stderr)
        rendered = self.changelog.read_bytes()
        self.assertTrue(rendered.startswith(HEADER.encode().replace(b'\n', b'\r\n')))
        self.assertTrue(rendered.endswith(FOOTER.encode().replace(b'\n', b'\r\n')))
        self.assertNotIn(b'\n', rendered.replace(b'\r\n', b''))
        self.assertEqual(self.generate('--check').returncode, 0)

    def test_invalid_markers_never_write(self):
        start, end = '<!-- CHANGES-START -->', '<!-- CHANGES-END -->'
        for text in (start, f'{end}\n{start}\n', f'{start}\n{start}\n{end}\n'):
            with self.subTest(text=text):
                original = text.encode()
                self.changelog.write_bytes(original)
                result = self.generate()
                self.assertEqual(result.returncode, 1)
                self.assertIn('markers', result.stderr)
                self.assertEqual(self.changelog.read_bytes(), original)

    def test_malformed_change_source_never_writes(self):
        original = self.changelog.read_bytes()
        self.data['unreleased']['Fixed'] = ['one line\nanother line']
        self.write_source()
        result = self.generate()
        self.assertEqual(result.returncode, 1)
        self.assertIn('single-line', result.stderr)
        self.assertEqual(self.changelog.read_bytes(), original)


if __name__ == '__main__':
    unittest.main()
