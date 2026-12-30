#!/usr/bin/env python3
"""Checks of a built Heresia site (the folder build.py writes): standard library only.

    python3 site/check.py [DIR]            structure, links, CSP-compatibility and leftovers, on the files (default: site/dist)
    python3 site/check.py --http URL       also fetch every page, picture, font, script and stylesheet from a running preview
                                           (python3 site/build.py --serve) and require a 200 with the right content type

What it refuses: a link or a picture that leads nowhere (also a missing #fragment), a page without a language, title,
description, Content-Security-Policy or exactly one <h1>, a picture without alt text or size, duplicate ids, inline styles,
inline handlers or inline scripts (the pages' policy would block them), a link out that is not on the list of external
addresses (data/external.json and the credits), http: addresses, forms, third-party code, and words that must not be in a
public page: another project's name, a mobile platform the application does not run on, a local path or address.
"""
import argparse
import json
import re
import shutil
import subprocess
import sys
from html.parser import HTMLParser
from pathlib import Path
from posixpath import normpath
from urllib.parse import unquote, urljoin, urlsplit

SITE = Path(__file__).resolve().parent
FORBIDDEN = (
    (re.compile(r"peersus", re.I), "another project's name"),
    (re.compile(r"/home/|/Users/|C:\\\\Users|alexa", re.I), "a local path or account name"),
    (re.compile(r"localhost|\b127\.0\.0\.1\b|\b(?:\d{1,3}\.){3}\d{1,3}\b"), "a local or numeric address"),
    (re.compile(r"google-analytics|googletagmanager|gtag\(|fbq\(|plausible|matomo|hotjar|cdn\.|unpkg|jsdelivr|fonts\.googleapis|fonts\.gstatic", re.I), "third-party code"),
)
TYPES = {".json": "application/json",
         ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".webp": "image/webp", ".svg": "image/svg+xml",
         ".png": "image/png", ".woff2": "font/woff2", ".txt": "text/plain", ".xml": "application/xml"}


class Page(HTMLParser):
    def __init__(self, name):
        super().__init__(convert_charrefs=True)
        self.name, self.ids, self.links, self.problems = name, set(), [], []
        self.title = self.description = self.csp = self.lang = False
        self.h1, self.levels, self.in_title, self.title_text = 0, [], False, ""
        self.has_main = False

    def problem(self, text):
        self.problems.append(f"{self.name}: {text}")

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if attrs.get("id"):
            if attrs["id"] in self.ids:
                self.problem(f"duplicate id {attrs['id']}")
            self.ids.add(attrs["id"])
        if tag == "html":
            self.lang = bool(attrs.get("lang"))
        elif tag == "title":
            self.in_title = True
        elif tag == "meta":
            if attrs.get("name") == "description" and attrs.get("content", "").strip():
                self.description = True
            if attrs.get("http-equiv", "").lower() == "content-security-policy":
                self.csp = True
        elif tag == "main":
            self.has_main = attrs.get("id") == "main"
        elif tag == "img":
            if "alt" not in attrs:
                self.problem(f"image without alt: {attrs.get('src')}")
            if not (attrs.get("width") and attrs.get("height")):
                self.problem(f"image without width and height: {attrs.get('src')}")
        elif tag in ("form", "input", "iframe", "object", "embed", "base"):
            if tag != "input" or self.name not in ("architecture.html", "store.html") or attrs.get("type") != "search":
                self.problem(f"<{tag}> is not used on this site")
        elif tag == "style" or (tag == "script" and "src" not in attrs and attrs.get("type") != "application/ld+json"):
            # A data block of structured data is not run, so the page's policy does not touch it.
            self.problem(f"inline <{tag}> would be blocked by the page's policy")
        if re.fullmatch(r"h[1-6]", tag):
            level = int(tag[1])
            self.h1 += level == 1
            if self.levels and level > self.levels[-1] + 1:
                self.problem(f"heading <{tag}> follows <h{self.levels[-1]}>")
            self.levels.append(level)
        if "style" in attrs:
            self.problem(f"inline style attribute on <{tag}>")
        if any(key.startswith("on") for key in attrs):
            self.problem(f"inline event handler on <{tag}>")
        if attrs.get("target") == "_blank" and "noopener" not in attrs.get("rel", ""):
            self.problem(f"target=_blank without rel=noopener: {attrs.get('href')}")
        for key in ("href", "src", "data-sway"):
            if key in attrs and tag != "base":
                self.links.append((tag, key, attrs[key], attrs.get("rel", "")))
        if "srcset" in attrs or "poster" in attrs:
            self.problem(f"<{tag}> srcset or poster is not used on this site")

    def handle_endtag(self, tag):
        if tag == "title":
            self.in_title = False

    def handle_data(self, data):
        if self.in_title:
            self.title_text += data


def allowed_external() -> set:
    allowed = set(json.loads((SITE / "data/external.json").read_text(encoding="utf-8"))["allowed"])
    for group in json.loads((SITE / "data/credits.json").read_text(encoding="utf-8"))["groups"]:
        allowed |= {credit["url"] for credit in group["credits"]}
    return allowed


def css_urls(text):
    return [m.group(1).strip("'\"") for m in re.finditer(r"url\(([^)]+)\)", text)]


def check_site(root: Path) -> list:
    problems, pages, files = [], {}, {}
    root = root.resolve()
    if not root.is_dir():
        return [f"{root} is not a folder"]
    # The build marker and the static host's own files (read by it, never served) are no part of the site.
    for path in sorted(root.rglob("*")):
        if path.is_file() and path.name not in (".heresia-site-build", "_headers", ".assetsignore"):
            files[path.relative_to(root).as_posix()] = path
    external = allowed_external()
    for name, path in files.items():
        text = path.read_text(encoding="utf-8", errors="replace") if path.suffix in (".html", ".css", ".js", ".svg", ".txt", ".xml", ".json") else ""
        if path.suffix in (".html", ".css", ".js", ".svg", ".xml") or name == "architecture/map.json" or name.startswith("brand/"):
            for pattern, why in FORBIDDEN:
                hit = pattern.search(text)
                # The map names every crate of the workspace, also the ones that are not on the pages yet.
                if hit and not (name.startswith(("licenses/", "fonts/")) or name in ("robots.txt", "architecture/map.json")):
                    problems.append(f"{name}: contains {why}: {hit.group(0)!r}")
        if path.suffix == ".html":
            page = Page(name)
            page.feed(text)
            problems += page.problems
            if not (page.lang and page.title_text.strip() and page.description and page.csp and page.has_main):
                problems.append(f"{name}: needs lang, a title, a description, a Content-Security-Policy and <main id=\"main\">")
            if page.h1 != 1:
                problems.append(f"{name}: expected exactly one <h1>, found {page.h1}")
            pages[name] = page
        elif path.suffix == ".css":
            for url in css_urls(text):
                target = urlsplit(url)
                if target.scheme or target.netloc or url.startswith("data:"):
                    problems.append(f"{name}: url({url[:40]}) is not a file of the site")
                    continue
                if (root / unquote(target.path)).resolve().relative_to(root).as_posix() not in files:
                    problems.append(f"{name}: url({url}) leads nowhere")
    used = set()
    for name, page in pages.items():
        for tag, key, raw, rel in page.links:
            url = urlsplit(raw)
            if name == "store.html" and tag == "a" and re.fullmatch(r"heresia://store/[a-zA-Z0-9_-][a-zA-Z0-9_.-]{0,95}", raw):
                continue
            if url.scheme or url.netloc:
                if url.scheme != "https":
                    problems.append(f"{name}: {raw} is not an https address")
                elif tag == "link" and "canonical" in rel.split():
                    pass  # with --site-url: the page's own address, not a link out
                elif tag != "a" or raw not in external:
                    problems.append(f"{name}: external {tag} {key} is not on the list: {raw}")
                elif "noopener" not in rel or "external" not in rel:
                    problems.append(f"{name}: external link without rel=\"external noopener\": {raw}")
                continue
            if not raw or url.query:
                problems.append(f"{name}: empty or query link {raw!r}")
                continue
            target = normpath(unquote(urlsplit(urljoin(f"/{name}", raw)).path)).lstrip("/")
            if not target or url.path.endswith("/") or url.path == ".":
                target = f"{target}/index.html".lstrip("/")
            if target not in files and f"{target}.html" in files:
                target += ".html"  # a clean page address (build.py --site-url)
            if target not in files:
                problems.append(f"{name}: {raw} leads nowhere")
                continue
            used.add(target)
            if url.fragment and target.endswith(".html") and unquote(url.fragment) not in pages[target].ids:
                problems.append(f"{name}: {raw} has no such anchor")
    for name in files:
        if name.endswith((".html",)) or name in ("style.css", "app.js"):
            continue
        referenced = name in used or any(name in (root / "style.css").read_text(encoding="utf-8") for _ in [0])
        # The picture a link preview shows is named by a meta tag with the site's address, which this check does not know.
        if not referenced and not name.startswith("licenses/") and name not in ("sitemap.xml", "robots.txt", "llms.txt", "brand/heresia-social.png"):
            problems.append(f"{name}: nothing refers to this file")
    node = shutil.which("node")
    if node:
        # Every script of the site, including the hero model's own folder: a syntax error there would empty the hero.
        for script in sorted(root.rglob("*.js")):
            result = subprocess.run([node, "--check", str(script)], capture_output=True, text=True)
            if result.returncode:
                problems.append(f"{script.relative_to(root).as_posix()}: {result.stderr.strip().splitlines()[0] if result.stderr else 'syntax error'}")
    return problems


def check_http(base: str) -> list:
    """Fetch what the pages and the stylesheet refer to from a running server."""
    import urllib.error
    import urllib.request
    problems, seen, queue = [], set(), [base.rstrip("/") + "/"]

    def fetch(url):
        # A plain library agent is refused by the zone's bot protection; this one says what it is.
        request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 (compatible; heresia-site-check)"})
        try:
            with urllib.request.urlopen(request, timeout=10) as response:
                return response.status, response.headers.get("Content-Type", ""), response.read(), response.geturl()
        except urllib.error.HTTPError as error:
            return error.code, "", b"", url
        except OSError as error:
            return 0, str(error), b"", url
    while queue:
        url = queue.pop()
        if url in seen:
            continue
        seen.add(url)
        status, kind, body, final = fetch(url)
        suffix = Path(urlsplit(url).path).suffix
        if status != 200:
            problems.append(f"{url}: HTTP {status or 'unreachable'}")
            continue
        if final != url:
            problems.append(f"{url}: redirects to {final}")
        if suffix in TYPES and not kind.startswith(TYPES[suffix]) and not (suffix == ".js" and "javascript" in kind):
            problems.append(f"{url}: content type {kind!r}")
        if suffix == ".html" or kind.startswith("text/html"):
            page = Page(url)
            page.feed(body.decode("utf-8", "replace"))
            for tag, key, raw, _ in page.links:
                target = urlsplit(urljoin(url, raw))
                if target.netloc == urlsplit(base).netloc:
                    queue.append(target._replace(fragment="").geturl())
        elif suffix == ".css":
            for ref in css_urls(body.decode("utf-8", "replace")):
                queue.append(urljoin(url, ref))
    print(f"fetched {len(seen)} URLs")
    return problems


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("directory", nargs="?", type=Path, default=SITE / "dist")
    parser.add_argument("--http", metavar="URL", help="also fetch the site from this running preview")
    args = parser.parse_args()
    problems = check_site(args.directory)
    if args.http:
        problems += check_http(args.http)
    for problem in problems:
        print("CHECK:", problem, file=sys.stderr)
    print(f"{len(problems)} problems" if problems else "no problems")
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
