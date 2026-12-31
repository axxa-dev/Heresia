#!/usr/bin/env python3
"""Exercise the published Store and the local server with the real rendered navigation."""
import functools
from html.parser import HTMLParser
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import runpy
import tempfile
import threading
import unittest
from urllib.parse import urlsplit
from urllib.request import build_opener, ProxyHandler

ROOT = Path(__file__).resolve().parents[1]
site = runpy.run_path(str(ROOT / 'site/build.py'))


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.stars = []
        self.links = []
        self.canonical = None
        self.headings = 0
        self.composition = False
        self.demo = False

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == 'span' and attrs.get('class') == 'stars':
            self.stars.append(attrs['title'])
        if tag == 'a':
            self.links.append(attrs['href'])
        if tag == 'img' and urlsplit(attrs.get('src', '')).path.split('/')[-1] == 'hero.png':
            self.composition = True
        if attrs.get('id') == 'window-model':
            self.demo = True
        if tag == 'link' and attrs.get('rel') == 'canonical':
            self.canonical = attrs['href']
        if tag == 'h1':
            self.headings += 1


class Website(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.catalog = self.tmp / 'catalog.json'
        self.entry = dict(plugin='fixture', name='Tool <b>One</b>', description='A & B',
                          version='1.0.0', sha256='a' * 64, size=8192)

    def test_only_a_complete_export_can_supply_links_and_markup_is_escaped(self):
        render = site['catalog_markup']
        valid = dict(status='verified', problems=[], listings=[self.entry])
        for bad in [dict(valid, status='not-configured'), dict(valid, problems=['incomplete']),
                    dict(valid, listings=[self.entry] * 2),
                    *(dict(valid, listings=[dict(self.entry, **change)]) for change in (
                        dict(plugin='../other'), dict(plugin='heresia'), dict(size=True),
                        dict(size=0), dict(sha256='x' * 64), dict(version='01.0.0')))]:
            with self.subTest(bad=bad):
                self.catalog.write_text(json.dumps(bad))
                with self.assertRaises(ValueError):
                    render(self.catalog)
        self.catalog.write_text(json.dumps(valid))
        html = render(self.catalog)
        page = Links()
        page.feed(html)
        self.assertIn('heresia://store/fixture', page.links)
        self.assertNotIn('<b>One</b>', html)
        self.assertIn('Tool &lt;b&gt;One&lt;/b&gt;', html)
        self.assertNotIn('heresia://', render(None))

    def test_only_a_public_count_reaches_the_navigation(self):
        output = self.tmp / 'site'
        metadata = self.tmp / '_repository.json'
        for count, titles in [(None, []), (0, ['0 stars on GitHub']), (1234, ['1,234 stars on GitHub'])]:
            if count is not None:
                metadata.write_text(json.dumps({'stars': count}))
            site['build'](output, None, approvals=self.tmp)
            self.assertFalse((output / metadata.name).exists())
            for name in site['PAGES']:
                page = Links()
                page.feed((output / name).read_text(encoding='utf-8'))
                self.assertIn(site['REPOSITORY_URL'], page.links)
                self.assertEqual(page.stars, titles)
        for invalid in [{'stars': True}, {'stars': -1}, {'stars': 1, 'private': True}]:
            metadata.write_text(json.dumps(invalid))
            with self.assertRaises(ValueError):
                site['build'](output, None, approvals=self.tmp)

    def test_brand_composition_never_replaces_or_precedes_the_interactive_home(self):
        output = self.tmp / 'site'
        site['build'](output, None)
        for name in site['PAGES']:
            with self.subTest(page=name):
                document = Links()
                document.feed((output / name).read_text(encoding='utf-8'))
                self.assertEqual(document.demo, name == 'index.html')
                self.assertEqual(document.composition, name == 'brand/index.html' and site['HERO'].exists())

    def test_verified_listing_replaces_the_preview_without_promoting_other_entries(self):
        listing = dict(self.entry, plugin='virustotal', name='Reviewed package')
        self.catalog.write_text(json.dumps(dict(status='verified', problems=[], listings=[listing])))
        page = Links()
        page.feed(site['catalog_markup'](self.catalog))
        self.assertEqual(page.links, ['heresia://store/virustotal'])
        self.catalog.write_text(json.dumps(dict(status='verified', problems=[], listings=[])))
        empty = Links()
        empty.feed(site['catalog_markup'](self.catalog))
        self.assertEqual(empty.links, ['extensions.html#example-title'])

    def test_public_page_addresses_work_without_redirects_even_beside_asset_directories(self):
        stage = self.tmp / 'public'
        origin = 'https://example.invalid'
        site['build'](stage, origin)
        handler = functools.partial(site['Preview'], directory=str(stage))
        server = self.enterContext(ThreadingHTTPServer(('127.0.0.1', 0), handler))
        worker = threading.Thread(target=server.serve_forever, kwargs={'poll_interval': .02})
        worker.start()
        self.addCleanup(worker.join, 3)
        self.addCleanup(server.shutdown)
        opener = build_opener(ProxyHandler({}))
        for name in site['PAGES']:
            with self.subTest(page=name):
                route = site['page_path'](name)
                address = f'http://127.0.0.1:{server.server_port}{route}'
                with opener.open(address, timeout=4) as response:
                    self.assertEqual(response.geturl(), address)
                    page = Links()
                    page.feed(response.read().decode())
                self.assertEqual(page.headings, 1)
                self.assertEqual(page.canonical, origin + route)
                self.assertFalse(any(urlsplit(href).path.endswith('.html') for href in page.links
                                     if not urlsplit(href).scheme))


if __name__ == '__main__':
    unittest.main()
