#!/usr/bin/env python3
"""Static generator for the Heresia website: Python standard library only.

    python3 site/build.py                    build into site/dist (replaces a previous build of its own, nothing else)
    python3 site/build.py --serve [--port N] build, then serve the result on 127.0.0.1 for a local preview
    python3 site/build.py --claims           check every factual claim of the pages against the repository's own files
    python3 site/build.py --site-url URL     also write canonical addresses, a sitemap, robots.txt and the host's _headers for that address
    python3 site/build.py --catalog FILE     render the public Store export prepared by a configured application
    python3 site/build.py --approvals DIR    show the public GitHub count from DIR/_repository.json when available

It never deploys, never uploads and never writes outside its output folder. The pages are the `<main>` fragments in src/;
everything else (head, header, footer, pictures of the application, glyphs, permission lists, licence texts) is put in around
them from the repository's own files, so that the site cannot drift from them unnoticed.
"""
import argparse
import base64
import hashlib
import html as markup
import http.server
import json
import math
import re
import runpy
import shutil
import socketserver
import struct
import sys
from html.parser import HTMLParser
from pathlib import Path

SITE = Path(__file__).resolve().parent
REPO = SITE.parent
SRC = SITE / "src"
DEFAULT_OUTPUT = SITE / "dist"
MARKER = ".heresia-site-build"

# ---- What the site takes from the repository at build time (one copy of each, never a second one kept here) ----
BRAND = REPO / "assets/icon"
BRAND_SOURCES = {name: name for name in ("heresia.svg", "heresia-light.svg", "heresia-web.svg")}
SIGN = "brand/heresia.svg"
FAMILY_STYLE = SITE / "kit/base.css"  # the style every site of the family shares: a copy, changed only in site-kit
ART = ("woman", "sway", "ring", "beat", "light", "motes")  # the first picture, cut by tools/make-art.py
HERO = REPO / "assets/hero/hero.png"
BRAND_PAGE = "brand/index.html"
REPOSITORY_URL = "https://github.com/axxa-dev/Heresia"
ARCHITECTURE_PAGE = "architecture.html"
ARCHITECTURE_SOURCE = SITE / "architecture"
ARCHITECTURE_CSP = "connect-src 'self' https://raw.githubusercontent.com"
GLYPH_DIR = REPO / "crates/heresia-ui/assets/icons"
BORROWED = {
    "licenses/LICENSE.txt": REPO / "LICENSE",
    "licenses/NOTICE.txt": REPO / "NOTICE",
    "licenses/Floorplan-MIT.txt": ARCHITECTURE_SOURCE / "floorplan-MIT.txt",
    "brand/schema.json": REPO / "assets/concept/heresia-brand-schema-v5.json",
    # What a link preview and a phone's home screen show of the site (head(): og:image, twitter:image, apple-touch-icon).
    "brand/heresia-social.png": REPO / "assets/icon/heresia-social.png",
    "brand/heresia-touch.png": REPO / "assets/icon/heresia-touch.png",
}
SOCIAL_IMAGE = "brand/heresia-social.png"
TOUCH_ICON = "brand/heresia-touch.png"
# Site-only assets kept in site/ (the application does not use them).
FONT = "fonts/Marcellus.woff2"
FILES = (FONT, "fonts/OFL-Marcellus.txt", "fonts/SOURCE.txt", *(f"art/{name}.webp" for name in ART))
# The hero's interactive model: its markup is a fragment of src/ (expanded into the home page with the application's own
# glyphs), and its stylesheet and script are published beside the other files so that the page's policy allows them.
DEMO = SRC / "demo"
DEMO_CSS, DEMO_JS = "demo/window.css", "demo/window.js"
DEMO_FILES = (DEMO_CSS, DEMO_JS)
DEMO_SCREENS = ("apps", "performance", "services", "containers", "actions")  # what HeresiaWindow.show() understands

KOFI_URL = "https://ko-fi.com/DarkPhilosophy"  # the application's own link (settings_view/about/support.rs, docs/support.md)
APACHE_URL = "https://www.apache.org/licenses/LICENSE-2.0"

# Each page: file in src/, address, label in the navigation (None: not listed), title and description.
PAGES = {
    "index.html": ("Home", "Heresia — Watch what runs. Question it.",
                   "Heresia is a native resource monitor and process workbench for Linux, Windows and macOS: processes grouped by application, performance graphs, services, local containers, and extensions that ask first. Free software."),
    "store.html": ("Store", "Extension store — Heresia",
                   "Browse optional desktop extensions, compare package details and learn how Heresia verifies each installation. Development previews are marked separately."),
    "extensions.html": ("Extension API", "Extension API — Heresia",
                        "How Heresia extensions work: what they can add, the permissions they ask for in the host's words, the host services they use, the isolation around them, and how a package is installed, reviewed and enabled."),
    "install.html": ("Install", "Install — Heresia",
                     "Heresia has no download yet. How the in-development project builds and runs today: requirements, build commands, the read-only demo, the command line, and what is not ready."),
    "privacy.html": ("Privacy", "Privacy and security notes — Heresia",
                     "What Heresia reads, what it keeps on your computer, what can leave it and when, what this website does, and the limits of all of that."),
    "support.html": ("Support", "Support — Heresia",
                     "Voluntary support for Heresia through Ko-fi: what a tip is and is not, how the link behaves, and what stays free."),
    BRAND_PAGE: ("Brand", "Brand — Heresia",
                 "The sign of Heresia, for dark and light grounds, and the offline Brand Studio."),
    ARCHITECTURE_PAGE: ("Architecture", "Architecture — Heresia",
                        "Explore the desktop owner, Rust workspace, extension boundary and signed build delivery."),
    "licenses.html": ("Licenses", "Licenses and credits — Heresia",
                      "Heresia is Apache-2.0 free software. The license, the notice, the components the application credits, and this website's letters."),
}
# The name leads home, so the menu does not say it again; the footer lists every page.
MENU = ("store.html", "extensions.html", "install.html", "privacy.html", ARCHITECTURE_PAGE, "support.html")
CSP = ("default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'none'; "
       "object-src 'none'; base-uri 'none'; form-action 'none'")

e = markup.escape


# ================================================================================================ small readers

def webp_size(path: Path):
    """(width, height) of a WebP file from its header: lossy, lossless or extended."""
    data = path.read_bytes()[:64]
    if data[:4] != b"RIFF" or data[8:12] != b"WEBP":
        raise ValueError(f"Not a WebP file: {path.name}")
    kind = data[12:16]
    if kind == b"VP8 " and data[23:26] == b"\x9d\x01\x2a":
        return int.from_bytes(data[26:28], "little") & 0x3FFF, int.from_bytes(data[28:30], "little") & 0x3FFF
    if kind == b"VP8L" and data[20] == 0x2F:
        bits = int.from_bytes(data[21:25], "little")
        return (bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1
    if kind == b"VP8X":
        return int.from_bytes(data[24:27], "little") + 1, int.from_bytes(data[27:30], "little") + 1
    raise ValueError(f"Unreadable WebP header: {path.name}")


def strip_comments(text: str) -> str:
    return re.sub(r"<!--.*?-->\s*", "", text, flags=re.S)


def read_json(path: Path):
    return json.loads(path.read_text(encoding="utf-8"))


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


# ================================================================================================ brand and glyphs

def brand_assets() -> dict:
    """Stage only the named public marks, from their canonical files (not checkout-dependent symlinks)."""

    assets = {
        f"brand/{name}": strip_comments((BRAND / source).read_text(encoding="utf-8"))
        for name, source in BRAND_SOURCES.items()
    }
    return assets


ROLE = {("fill", "#7AD6C5"): "fm", ("fill", "#F2A65A"): "fa", ("fill", "#EE7B64"): "fc",
        ("stroke", "#7AD6C5"): "sm", ("stroke", "#F2A65A"): "sa", ("stroke", "#EE7B64"): "sc"}


def glyph(name: str) -> str:
    """One of the application's glyphs, inline. Its three role colours become classes, so that the page's
    theme colours them as the application's theme does; the line stays `currentColor`."""
    path = GLYPH_DIR / f"{name}.svg"
    if not path.is_file():
        raise ValueError(f"Missing glyph in the application's assets: {name}")
    text = strip_comments(path.read_text(encoding="utf-8"))
    view = re.search(r'viewBox="([^"]+)"', text).group(1)

    def element(match):
        tag = match.group(0)
        found = []

        def attribute(attr):
            role = ROLE.get((attr.group(1), attr.group(2).upper()))
            if role:
                found.append(role)
                return ""
            return attr.group(0)
        tag = re.sub(r'\s(fill|stroke)="(#[0-9A-Fa-f]{6})"', attribute, tag)
        return tag if not found else re.sub(r"\s*/?>$", lambda end: f' class="{" ".join(found)}"{end.group(0).lstrip()}', tag)
    body = re.sub(r"<(?:path|circle)\b[^>]*>", element, re.search(r"<svg[^>]*>(.*)</svg>", text, re.S).group(1))
    return f'<svg class="glyph" viewBox="{view}" fill="none" aria-hidden="true" focusable="false">{" ".join(body.split())}</svg>'


# ================================================================================================ lifeline

def heretic() -> str:
    """The scene of the Ko-fi button at rest: a row of blades that raise their heads toward the one that refused. The page
    plays it where motion is welcome (src/app.js), as the application does (settings_view/about/support.rs)."""
    count, refuses, floor, tallest, wide, pitch = 26, 9, 80, 64, 6, 13
    shapes = []
    for index in range(count):
        chance = (math.sin(index * 12.99 + 3 * 7.23) * 437.58) % 1
        high = tallest * (1 if index == refuses else 0.44 + 0.38 * chance)
        x, top = index * pitch, floor - high
        point = x + (wide if index < refuses else wide / 2 if index == refuses else 0)
        kind = "refuses" if index == refuses else "follows"
        shapes.append(f'<path class="{kind}" d="M{x} {floor}V{top + 11:.1f}L{point:g} {top:.1f}L{x + wide} {top + 11:.1f}V{floor}Z"/>')
    return (f'<svg class="kofi-row" viewBox="0 0 {count * pitch - pitch + wide} 98" preserveAspectRatio="xMaxYMid slice" aria-hidden="true" '
            f'focusable="false">{"".join(shapes)}</svg>')


def load_shots():
    manifest = read_json(SITE / "shots/manifest.json")
    if manifest.get("schema") != 1:
        raise ValueError("shots/manifest.json: unexpected schema")
    sources = read_json(SITE / "shots/sources.json") if (SITE / "shots/sources.json").is_file() else {}
    shots = {}
    for shot in manifest["shots"]:
        for key in ("id", "file", "capture", "from", "alt", "caption"):
            if not isinstance(shot.get(key), str) or not shot[key].strip():
                raise ValueError(f"shots/manifest.json: {shot.get('id', '?')} needs {key}")
        if shot["id"] in shots or not re.fullmatch(r"[a-z][a-z0-9-]*", shot["id"]) or shot["from"] not in manifest["data"]:
            raise ValueError(f"shots/manifest.json: bad or duplicate id or data class: {shot['id']}")
        path = SITE / "shots" / shot["file"]
        if not path.is_file() or path.suffix != ".webp":
            raise ValueError(f"shots/manifest.json: {shot['id']} has no picture {shot['file']} (run tools/make-shots.py)")
        shot["w"], shot["h"] = webp_size(path)
        recorded = sources.get(shot["id"])
        if recorded and recorded["file_sha256"] != sha256(path):
            print(f"warning: shots/{shot['file']} is not the picture tools/make-shots.py recorded for {shot['id']}", file=sys.stderr)
        shots[shot["id"]] = shot
    screens = manifest.get("screens")
    if not isinstance(screens, list) or len(screens) < 2:
        raise ValueError("shots/manifest.json: the hero needs two or more screens for its model")
    names = set()
    for item in screens:
        if not isinstance(item, dict) or item.get("screen") not in DEMO_SCREENS or item["screen"] in names:
            raise ValueError(f"shots/manifest.json: unknown or duplicate screen {item.get('screen')!r} (the model knows {', '.join(DEMO_SCREENS)})")
        for key in ("title", "text"):
            if not isinstance(item.get(key), str) or not item[key].strip():
                raise ValueError(f"shots/manifest.json: screen {item['screen']} needs {key}")
        names.add(item["screen"])
    return manifest, shots


def shot_figure(shot: dict, eager: bool = False, caption: bool = True) -> str:
    loading = 'fetchpriority="high"' if eager else 'loading="lazy"'
    figure = (f'<figure class="shot"><div class="shot-frame"><img src="shots/{e(shot["file"])}" width="{shot["w"]}" height="{shot["h"]}" '
              f'alt="{e(shot["alt"])}" {loading} decoding="async"></div>')
    return figure + (f'<figcaption>{e(shot["caption"])}</figcaption></figure>' if caption else "</figure>")


def demo_markup(ctx: dict) -> str:
    """The hero's interactive model: the window markup of src/demo/window.html (a fragment, expanded here so that it uses
    the application's own glyphs) and, beside it, the rail of screens from shots/manifest.json. The model is part of the
    page, not a frame of its own: it inherits the page's theme, shares one Content-Security-Policy and needs no messages."""
    cards = []
    for index, item in enumerate(ctx["manifest"]["screens"]):
        cards.append(f'<li><button class="rail-card" type="button" data-screen="{e(item["screen"])}" aria-current="{"true" if index == 0 else "false"}">'
                     f'<strong>{e(item["title"])}</strong><span>{e(item["text"])}</span><i class="rail-progress"></i></button></li>')
    model = expand_placeholders((DEMO / "window.html").read_text(encoding="utf-8").strip(), ctx, "src/demo/window.html")
    return ('<div class="tour" id="tour"><ul class="rail-list" aria-label="The screens of the application">' + "".join(cards) + '</ul>'
            '<figure class="window-frame">' + model + '<figcaption class="tour-note">An interactive model of Heresia on made-up data. '
            'It may lag behind the application.</figcaption></figure></div>')


# ================================================================================================ data-driven pieces

def capabilities_markup(api: dict) -> str:
    return '<ul class="perms">' + "".join(
        f'<li class="perm"><h3>{e(c["label"])}</h3><code>{e(c["id"])}</code><p>{e(c["prompt"])}</p></li>' for c in api["capabilities"]) + "</ul>"


def capability_chips(api: dict) -> str:
    return '<ul class="chips" aria-label="The permissions an extension can ask for">' + "".join(f"<li>{e(c['label'])}</li>" for c in api["capabilities"]) + "</ul>"


def host_methods_markup(api: dict) -> str:
    rows = []
    for method in api["host_methods"]:
        grants = " ".join(f"<code>{e(g)}</code>" for g in method["grants"]) or "none"
        rows.append(f'<tr><th scope="row"><code>{e(method["route"])}</code></th><td>{grants}</td><td>{e(method["summary"])}</td></tr>')
    return ('<div class="table-wrap" role="region" aria-labelledby="host-methods-title" tabindex="0"><table>'
            '<caption id="host-methods-title">Host methods: provider heresia, version 1</caption>'
            '<thead><tr><th scope="col">Route</th><th scope="col">Grants needed</th><th scope="col">What it does</th></tr></thead><tbody>'
            + "".join(rows) + "</tbody></table></div>")


def credits_markup(credits: dict) -> str:
    out = []
    for group in credits["groups"]:
        out.append(f'<h3>{e(group["title"])}</h3><ul class="cards">')
        for c in group["credits"]:
            detail = c["license"] if not c["package"] else f'{c["license"]} · <code>{e(c["package"])}</code>'
            host = re.sub(r"^https://", "", c["url"])
            out.append(f'<li class="card"><h3>{e(c["name"])}</h3><p>{detail}</p><p>{e(c["purpose"])}</p>'
                       f'<p><a href="{e(c["url"])}" rel="external noopener noreferrer">{e(host)}</a></p></li>')
        out.append("</ul>")
    return "".join(out)


def terminal(title: str, text: str) -> str:
    return (f'<figure class="term"><figcaption class="term-bar"><span>{e(title)}</span></figcaption><pre><code>{e(text)}</code></pre></figure>')


# ================================================================================================ chrome and pages

def compact(count):
    """A count as a header says it: 999, 1.2k, 12k, 1.2M."""
    for unit, size in (("M", 1_000_000), ("k", 1_000)):
        if count >= size:
            value = count / size
            return f"{value:.1f}".rstrip("0").rstrip(".") + unit if value < 10 else f"{int(value)}{unit}"
    return str(count)


REPOSITORY = "_repository.json"


def validate_repository(directory: Path):
    """The star count gathered beside the approvals, or None when there is none."""
    path = directory / REPOSITORY
    if not path.exists() and not path.is_symlink():
        return None
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 1024:
        raise ValueError("The repository file is a small regular file")
    document = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(document, dict) or set(document) != {"stars"} or type(document["stars"]) is not int or not 0 <= document["stars"] <= 10**9:
        raise ValueError("The repository file holds its star count only")
    return document["stars"]


def page_id(name: str) -> str:
    """What the body says of itself (`data-at`), as the shared style asks."""
    return "home" if name == "index.html" else re.sub(r"[^a-z]", "", name.removesuffix("/index.html").removesuffix(".html"))


def chrome(current: str, stars: int | None) -> tuple[str, str]:
    up = "../" if current == BRAND_PAGE else ""

    def links(names):
        return "".join(f'<a href="{up}{name}"' + (' aria-current="page"' if name == current else "") + f">{e(PAGES[name][0])}</a>" for name in names)
    # The sign is the first letter of the name.
    brand = (f'<a class="brand" href="{up}index.html" aria-label="Heresia, home"><img class="mark" src="{up}{SIGN}" width="40" height="40" alt="">'
             '<span class="word">eresia</span></a>')
    star = "" if stars is None else f' <span class="stars" title="{stars:,} stars on GitHub"><span aria-hidden="true">★</span> {compact(stars)}<span class="visually-hidden"> stars</span></span>'
    header = (f'<header class="site-header wrap" id="top">{brand}<nav id="nav" aria-label="Main">{links(MENU)}</nav>'
              f'<a class="badge" href="{REPOSITORY_URL}" rel="external noopener noreferrer">GitHub{star}</a>'
              '<button class="menu" type="button" aria-label="Toggle navigation" aria-controls="nav" aria-expanded="false">Menu</button></header>')
    footer = (f'<footer class="wrap">{brand}<div class="foot-links">{links(PAGES)}'
              f'<a href="{REPOSITORY_URL}" rel="external noopener noreferrer">Source on GitHub</a><a href="#top">Back to top ↑</a></div>'
              f'<small>In development · No analytics · No advertising · Apache-2.0 · Letters by <a href="{up}fonts/OFL-Marcellus.txt">Marcellus</a>, '
              f'SIL Open Font License · <a href="{up}licenses.html">Licenses</a></small></footer>')
    return header, footer


def lost_page(page: str) -> str:
    """What stands at an address that is not one: the frame of `page` around one sentence. It is served at any depth, so
    every address in it begins at the root, and it is nobody's canonical page."""
    page = re.sub(r"<main\b.*?</main>", '<main id="main" class="document"><h1>Nothing here.</h1><p class="intro">There is nothing at this address. '
                  'It may have moved, or it never was.</p><p><a class="button" href="/">Go to the first page</a></p></main>', page, count=1, flags=re.S)
    page = re.sub(r'<link rel="canonical"[^>]*>|<meta (?:property="og:|name="twitter:|name="description")[^>]*>', "", page)
    page = re.sub(r"<title>.*?</title>", '<title>Nothing here — Heresia</title><meta name="description" content="There is nothing at this address."><meta name="robots" content="noindex">', page, count=1)
    page = page.replace(' aria-current="page"', "")
    return re.sub(r'\b(href|src)="(?![a-z]+:|[/#])(?:\./)?', r'\1="/', page)


def stylesheet() -> str:
    """The site's one stylesheet: the family's shared style, then this site's own."""
    own = (SRC / "style.css").read_text(encoding="utf-8")
    return f'@charset "UTF-8";\n{FAMILY_STYLE.read_text(encoding="utf-8").rstrip()}\n{own}'


def head(name: str, site_url: str | None) -> str:
    _, title, description = PAGES[name]
    up = "../" if name == BRAND_PAGE else ""
    policy = CSP.replace("connect-src 'none'", ARCHITECTURE_CSP) if name == ARCHITECTURE_PAGE else CSP
    tags = [
        '<meta charset="utf-8">', '<meta name="viewport" content="width=device-width,initial-scale=1">',
        f'<meta name="description" content="{e(description)}">', '<meta name="color-scheme" content="dark">', '<meta name="theme-color" content="#000000">', '<meta name="referrer" content="no-referrer">',
        f'<meta http-equiv="Content-Security-Policy" content="{e(policy)}">',
        f"<title>{e(title)}</title>",
        f'<link rel="icon" href="{up}brand/heresia-web.svg" type="image/svg+xml">',
        f'<link rel="preload" href="{up}{FONT}" as="font" type="font/woff2" crossorigin>',
        f'<link rel="stylesheet" href="{up}style.css">',
        *([f'<link rel="stylesheet" href="{DEMO_CSS}">'] if name == "index.html" else []),
        *(['<link rel="stylesheet" href="architecture/viewer.css">'] if name == ARCHITECTURE_PAGE else []),
        *([f'<script src="{DEMO_JS}" defer></script>'] if name == "index.html" else []),
        f'<script src="{up}app.js" defer></script>',
        *(['<script src="architecture/viewer.js" defer></script>',
           '<script src="architecture/site-client.js" defer></script>'] if name == ARCHITECTURE_PAGE else []),
        f'<link rel="apple-touch-icon" href="{up}{TOUCH_ICON}">',
        '<meta property="og:site_name" content="Heresia">', '<meta property="og:type" content="website">',
        '<meta property="og:locale" content="en_US">',
        f'<meta property="og:title" content="{e(title)}">', f'<meta property="og:description" content="{e(description)}">',
    ]
    if site_url:
        base = site_url.rstrip("/")
        address = base + page_path(name)
        image = f"{base}/{SOCIAL_IMAGE}"
        tags += [f'<link rel="canonical" href="{e(address)}">', f'<meta property="og:url" content="{e(address)}">',
                 f'<meta property="og:image" content="{e(image)}">', '<meta property="og:image:type" content="image/png">',
                 '<meta property="og:image:width" content="1200">', '<meta property="og:image:height" content="630">',
                 '<meta property="og:image:alt" content="Heresia. A process manager for your devices. A woman with '
                 'blonde hair and a silver clasp in profile, before a green ring with a heartbeat.">',
                 '<meta name="twitter:card" content="summary_large_image">', f'<meta name="twitter:title" content="{e(title)}">',
                 f'<meta name="twitter:description" content="{e(description)}">', f'<meta name="twitter:image" content="{e(image)}">']
        if name == "index.html":
            tags.append('<script type="application/ld+json">' + json.dumps({
                "@context": "https://schema.org", "@type": "SoftwareApplication", "name": "Heresia",
                "applicationCategory": "UtilitiesApplication", "operatingSystem": ["Linux", "Windows", "macOS"], "softwareVersion": "0.1.0", "description": description,
                "url": f"{base}/", "license": APACHE_URL, "offers": {"@type": "Offer", "price": "0", "priceCurrency": "EUR"},
            }, ensure_ascii=False).replace("<", "\\u003c").replace(">", "\\u003e").replace("&", "\\u0026") + "</script>")
    else:
        tags.append('<meta name="twitter:card" content="summary">')
    return "".join(tags)


def llms(site_url: str) -> str:
    """The site in the llms.txt form (https://llmstxt.org): what Heresia is and where each page of it is."""
    base = site_url.rstrip("/")
    lines = ["# Heresia", "",
             "> Heresia is a native resource monitor and process workbench for Linux, Windows and macOS: processes grouped by application, "
             "performance graphs, services, local containers, and extensions that ask first. Free software (Apache-2.0), in "
             "development; there is no download yet.", "", "## Pages", ""]
    lines += [f"- [{label}]({base}{page_path(name)}): {PAGES[name][2]}" for name, (label, _, _) in PAGES.items()]
    lines += ["", "## Source", "", "The source repository is private during development. There is no public desktop release yet."]
    lines += [
        "", "## Security and responsible reporting", "",
        "- [Report a security concern privately](mailto:a@axxa.dev). If you have repository access, you can also use "
        "GitHub's private vulnerability reporting feature when available.",
        "- Please do not hack, probe, disrupt or bypass access controls on Heresia, axxa.dev or its subdomains. "
        "Public pages and source code do not grant permission to test live systems. Obtain explicit authorization first.",
        "- If you encounter unexpected access, stop immediately. Do not copy, retain or publish private data. "
        "Send only the affected version, potential impact and minimal redacted evidence.",
        "- Do not publish vulnerabilities in issues or discussions. Agents must obtain consent before sending a report.",
        "", "## Legal notice", "",
        "Unauthorized attacks against Heresia, axxa.dev or its subdomains will be pursued through legal action, "
        "including court proceedings. This does not discourage good-faith private disclosure or authorized work "
        "in an isolated environment you control.",
    ]
    return "\n".join(lines) + "\n"


def page_path(name: str) -> str:
    """A page's address as the static host serves it (Workers assets, auto-trailing-slash): / for the index, the name
    without .html for the rest. A request for name.html is answered with a redirect to it."""
    if name == "index.html" or name.endswith("/index.html"):
        return "/" + name.removesuffix("index.html")
    return "/" + name.removesuffix(".html")


PAGE_LINK = re.compile(r'href="((?:\.\./)*)(' + "|".join(re.escape(name) for name in PAGES) + r')(#[^"]*)?"')


def clean_links(text: str) -> str:
    """With --site-url: links between pages use the addresses of `page_path`, so following one is not a redirect."""
    return PAGE_LINK.sub(lambda m: f'href="{m[1] + page_path(m[2])[1:] or "./"}{m[3] or ""}"', text)


def catalog_markup(path: Path | None) -> str:
    """Display an explicit public export of 'heresia store'. Browser data conveys no install authority."""
    entries = {}
    if path is not None:
        if path.is_symlink() or not path.is_file() or path.stat().st_size > 4 * 1024 * 1024:
            raise ValueError("Invalid Store export")
        data = read_json(path)
        rows = data.get("listings") if isinstance(data, dict) else None
        if not isinstance(rows, list) or len(rows) > 512 or data.get("status") != "verified" or data.get("problems") != []:
            raise ValueError("Expected a complete verified Store export")
        for entry in rows:
            if not isinstance(entry, dict):
                raise ValueError("Invalid Store listing")
            plugin, title, version, desc, digest, size = (entry.get(field) for field in
                ("plugin", "name", "version", "description", "sha256", "size"))
            if (not all(isinstance(s, str) for s in (plugin, title, version, desc, digest))
                    or not re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9_.-]{0,95}", plugin)
                    or plugin.lower() == "heresia" or plugin in entries
                    or not re.fullmatch(r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}", version)
                    or not title.strip() or len(title.encode()) > 256 or len(desc.encode()) > 1024
                    or any(ord(c) < 32 for c in title + desc.replace("\n", ""))
                    or not re.fullmatch(r"[0-9a-f]{64}", digest)
                    or type(size) is not int or not 1 <= size <= 128 * 1024 * 1024):
                raise ValueError("Invalid or duplicate Store listing")
            entries[plugin] = (
                f'<article class="catalog-entry" data-extension="verified" data-size="{size}" id="extension-{plugin}">'
                f'<span class="tag">Verified listing · WebAssembly · {version}</span><h3>{e(title)}</h3><p>{e(desc)}</p>'
                f'<p class="fine">ID: {plugin} · {size:,} bytes</p>'
                f'<details><summary>Package integrity</summary><p>SHA-256: <code>{digest}</code></p>'
                '<p>The desktop checks the signed approval and package independently before installation.</p></details>'
                f'<a class="button primary" href="heresia://store/{plugin}">Open in Heresia</a></article>')
    if "virustotal" not in entries:
        entries["virustotal"] = (
            '<article class="catalog-entry" data-extension="preview" id="extension-virustotal">'
            '<span class="tag preview-label">Development preview · not a Store download</span>'
            '<h3>VirusTotal</h3><p>Add a Reputation column to Apps, a process menu action and an inspector tab. '
            'Read cached reports offline or look up a running executable by its SHA-256 digest.</p>'
            '<p class="fine">ID: virustotal · WebAssembly</p>'
            '<details><summary>Access and data sharing</summary><p>Automatic lookups are off by default. '
            'Online checks need Network access and your own API key. A lookup shares a hash, not the file. '
            'Uploading the executable needs a separate confirmation. A missing report is not a clean verdict.</p></details>'
            '<a class="text-link" href="extensions.html#example-title">Review access and setup →</a></article>')
    return "\n".join(entries[key] for key in sorted(entries))


PLACEHOLDER = re.compile(r"\{\{\s*([a-z][a-z0-9-]*)((?:\s+[^{}]+?)?)\s*\}\}")


def expand_placeholders(text: str, ctx: dict, where: str) -> str:
    """Fill the placeholders of a page or of a fragment with what the repository holds. `where` names the source in errors."""
    def expand(match):
        kind, args = match.group(1), match.group(2).split()
        if kind == "catalog":
            return ctx["catalog"]
        if kind == "shot":
            return shot_figure(ctx["shots"][args[0]], eager="eager" in args[1:], caption="nocaption" not in args[1:])
        if kind == "brand-hero":
            if where != f"src/{BRAND_PAGE}" or args:
                raise ValueError(f"{where}: the brand composition belongs only on the Brand page")
            if not ctx["hero"]:
                return ""
            width, height = ctx["hero"]
            path = "hero.png"
            return (f'<figure class="brand-hero"><img src="{path}" width="{width}" height="{height}" '
                    'alt="The woman of the first page before a ring of green light, and the name Heresia"><figcaption>'
                    f'<a href="{path}" download>Download this picture</a></figcaption></figure>')
        if kind == "demo":
            return demo_markup(ctx)
        if kind == "glyph":
            return glyph(args[0])
        if kind == "kofi":
            return (f'<a class="kofi" href="{KOFI_URL}" rel="external noopener noreferrer">{heretic()}'
                    '<span class="kofi-label"><b>HERESIA</b><span>Open Ko-fi</span>'
                    '<span class="visually-hidden"> (opens ko-fi.com)</span></span></a>')
        if kind == "capabilities":
            return capabilities_markup(ctx["api"])
        if kind == "capability-chips":
            return capability_chips(ctx["api"])
        if kind == "host-methods":
            return host_methods_markup(ctx["api"])
        if kind == "credits":
            return credits_markup(ctx["credits"])
        if kind == "notice":
            return terminal("NOTICE", (REPO / "NOTICE").read_text(encoding="utf-8").strip())
        if kind == "svg":
            return " ".join(strip_comments((SRC / "diagrams" / f"{args[0]}.svg").read_text(encoding="utf-8")).split())
        raise ValueError(f"{where}: unknown placeholder {{{{{kind}}}}}")
    text = PLACEHOLDER.sub(expand, text)
    leftover = PLACEHOLDER.search(text)
    if leftover:
        raise ValueError(f"{where}: placeholder left unexpanded: {leftover.group(0)}")
    return text


def render_page(name: str, ctx: dict) -> str:
    source = (SRC / name).read_text(encoding="utf-8")
    main = source.strip()
    if not (main.startswith("<main") and main.endswith("</main>")):
        raise ValueError(f"src/{name} must be a single <main> element")
    main = expand_placeholders(main, ctx, f"src/{name}")
    header, footer = chrome(name, ctx["stars"])
    return ("<!doctype html>\n" f'<html lang="en" data-theme="dark"><head>{head(name, ctx["site_url"])}</head>\n'
            f'<body data-at="{page_id(name)}"><a class="skip" href="#main">Skip to content</a>{header}\n{main}\n{footer}</body></html>\n')


# ================================================================================================ claims

def normal(text: str) -> str:
    return " ".join(text.replace("*", "").replace("`", "").replace("\u00a0", " ").split())


def verify_claims() -> int:
    """Every claim in claims.json names a file of the repository and a quotation that must still be in it. Also the permission
    list, the host methods and the credits, which are data (data/*.json) and quoted from the files they came from."""
    problems, texts = [], {}

    def text_of(relative):
        if relative not in texts:
            path = REPO / relative
            texts[relative] = normal(path.read_text(encoding="utf-8")) if path.is_file() else None
        return texts[relative]
    claims = read_json(SITE / "claims.json")["claims"]
    for claim in claims:
        for source in claim["sources"]:
            body = text_of(source["file"])
            if body is None:
                problems.append(f'{claim["id"]}: {source["file"]} does not exist')
            elif normal(source["quote"]) not in body:
                problems.append(f'{claim["id"]}: not found in {source["file"]}: {source["quote"][:90]}')
    api = read_json(SITE / "data/api.json")
    manifests = text_of("docs/api/manifests.md")
    for c in api["capabilities"]:
        if normal(f'| `{c["id"]}` | {c["label"]} | {c["prompt"]} |') not in manifests:
            problems.append(f'permission {c["id"]}: row not found in docs/api/manifests.md')
    services = text_of("docs/api/host-services.md")
    for m in api["host_methods"]:
        if normal(f'| `{m["route"]}` |') not in services:
            problems.append(f'host method {m["route"]}: row not found in docs/api/host-services.md')
    about = text_of("crates/heresia-ui/src/window/settings_view/about.rs")
    # A text that is translated stands in `title!( … )`; the quotation is of the text.
    about = re.sub(r'title!\( ?("(?:[^"\\]|\\.)*"),? ?\)', r"\1", about)
    for group in read_json(SITE / "data/credits.json")["groups"]:
        for c in group["credits"]:
            for field in ("name", "license", "purpose", "url"):
                if normal(f'{field}: "{c[field]}"') not in about:
                    problems.append(f'credit {c["name"]}: {field} not found in about.rs')
    for problem in problems:
        print("CLAIM:", problem, file=sys.stderr)
    checked = sum(len(c["sources"]) for c in claims)
    print(f"{checked} quotations of {len(claims)} claims, {len(api['capabilities'])} permissions, {len(api['host_methods'])} host methods, "
          f"{sum(len(g['credits']) for g in read_json(SITE / 'data/credits.json')['groups'])} credits checked: "
          + (f"{len(problems)} not found" if problems else "all found"))
    return len(problems)


# ================================================================================================ build

def build(output: Path, site_url: str | None, *, catalog: Path | None = None,
          approvals: Path | None = None, preview=False) -> dict:
    for relative in FILES:
        if not (SITE / relative).is_file():
            raise ValueError(f"Missing site file: {relative}")
    for relative, path in BORROWED.items():
        if not path.is_file() or path.is_symlink():
            raise ValueError(f"The repository file for {relative} is missing: {path.relative_to(REPO)}")
    manifest, shots = load_shots()
    hero = HERO.read_bytes() if HERO.exists() else None
    size = None
    if hero is not None:
        if HERO.is_symlink() or len(hero) < 33 or hero[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR":
            raise ValueError("The supplied hero is not a regular PNG file")
        size = struct.unpack(">II", hero[16:24])
        if min(size) < 1 or max(size) > 4096 or len(hero) > 12 * 1024**2:
            raise ValueError("The supplied hero exceeds the site image limits")
    studio = runpy.run_path(str(REPO / "scripts/brand-studio.py"))["studio_html"](glyph)
    map_snapshot = runpy.run_path(str(REPO / "scripts/gen-architecture-map.py"))["publication"]()
    ctx = {"manifest": manifest, "shots": shots, "api": read_json(SITE / "data/api.json"),
           "credits": read_json(SITE / "data/credits.json"), "site_url": site_url, "hero": size}
    ctx["catalog"] = catalog_markup(catalog)
    ctx["stars"] = validate_repository(approvals) if approvals else None
    pages = {name: render_page(name, ctx) for name in PAGES}
    if site_url or preview:
        pages = {name: clean_links(text) for name, text in pages.items()}
        pages["404.html"] = lost_page(pages["support.html"])
    css = stylesheet()
    # Output: replaced only if it is a previous build of this script.
    if output.exists():
        if not (output / MARKER).is_file():
            raise ValueError(f"{output} exists and is not a build of this script; give --output a new folder")
        shutil.rmtree(output)
    output.mkdir(parents=True)
    (output / MARKER).write_text("Built by site/build.py; safe to delete and rebuild.\n", encoding="utf-8")
    for name, text in pages.items():
        target = output / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")
    (output / "style.css").write_text(css, encoding="utf-8")
    shutil.copyfile(SRC / "app.js", output / "app.js")
    for relative in DEMO_FILES:
        (output / relative).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(SRC / relative, output / relative)
    for relative in FILES:
        (output / relative).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(SITE / relative, output / relative)
    architecture = output / "architecture"
    architecture.mkdir()
    (architecture / "map.json").write_bytes(map_snapshot)
    for name in ("viewer.js", "viewer.css", "site-client.js"):
        shutil.copyfile(ARCHITECTURE_SOURCE / name, architecture / name)
    brand = brand_assets()
    for relative, text in brand.items():
        (output / relative).parent.mkdir(parents=True, exist_ok=True)
        (output / relative).write_text(text, encoding="utf-8")
    # The editor is a local HTML download, not an executable page on the site's origin.
    (output / "brand/studio.txt").write_text(studio, encoding="utf-8")
    if hero is not None:
        (output / "brand/hero.png").write_bytes(hero)
    for relative, path in BORROWED.items():
        (output / relative).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, output / relative)
    (output / "shots").mkdir()
    # Only the pictures a page shows.
    used = {shot["file"] for shot in shots.values() if any(f'src="shots/{shot["file"]}"' in text for text in pages.values())}
    for file in sorted(used):
        shutil.copyfile(SITE / "shots" / file, output / "shots" / file)
    if site_url:
        base = site_url.rstrip("/")
        urls = [base + page_path(name) for name in PAGES]
        (output / "sitemap.xml").write_text('<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n'
                                            + "".join(f"  <url><loc>{e(u)}</loc></url>\n" for u in urls) + "</urlset>\n", encoding="utf-8")
        (output / "robots.txt").write_text(f"User-agent: *\nAllow: /\nSitemap: {base}/sitemap.xml\n", encoding="utf-8")
        (output / "llms.txt").write_text(llms(site_url), encoding="utf-8")
        # Read by the static host (Cloudflare Workers assets) and never served: the pages' own policy as a header, where
        # frame-ancestors also applies, and the build marker kept out of the upload.
        # Permit only the generated SVG's exact inline paint rules (also when opened on its own).
        paint, = re.findall(r"<style>([^<]+)</style>", brand["brand/heresia-web.svg"])
        paint_hash = base64.b64encode(hashlib.sha256(paint.encode()).digest()).decode("ascii")
        response_csp = CSP.replace("style-src 'self'", f"style-src 'self' 'sha256-{paint_hash}'")
        # The Architecture page alone further allows these connections in its own meta policy.
        response_csp = response_csp.replace("connect-src 'none'", ARCHITECTURE_CSP)
        (output / "_headers").write_text(f"/*\n  Content-Security-Policy: {response_csp}; frame-ancestors 'none'\n  X-Content-Type-Options: nosniff\n"
                                         "  Referrer-Policy: no-referrer\n", encoding="utf-8")
        (output / ".assetsignore").write_text(f"{MARKER}\n", encoding="utf-8")
    return {"pages": len(pages), "shots": len(used)}


# ================================================================================================ preview server

class Preview(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".webp": "image/webp", ".woff2": "font/woff2",
                      ".svg": "image/svg+xml", ".js": "text/javascript", ".txt": "text/plain; charset=utf-8", ".css": "text/css"}

    def translate_path(self, path):
        # Serve the same clean page paths as the static host without redirecting links to .html.
        local = Path(super().translate_path(path))
        if (not path.split("?", 1)[0].endswith("/") and not local.suffix
                and local.with_suffix(".html").is_file()):
            return str(local.with_suffix(".html"))
        return str(local)

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def log_message(self, format, *args):  # quiet: the preview is for looking, not for logs
        pass


def serve(directory: Path, port: int) -> None:
    class Handler(Preview):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, directory=str(directory), **kwargs)
    socketserver.ThreadingTCPServer.allow_reuse_address = True
    with socketserver.ThreadingTCPServer(("127.0.0.1", port), Handler) as server:
        print(f"Serving {directory.name}/ at http://127.0.0.1:{port}/ (Ctrl+C to stop)", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT, help="where to build (default: site/dist)")
    parser.add_argument("--site-url", help="the address the site will be served from, for canonical links and the sitemap")
    parser.add_argument("--catalog", type=Path, help="public JSON exported by heresia store (display only)")
    parser.add_argument("--approvals", type=Path, help="directory containing public repository metadata")
    parser.add_argument("--serve", action="store_true", help="after the build, serve it on 127.0.0.1")
    parser.add_argument("--port", type=int, default=4173)
    parser.add_argument("--claims", action="store_true", help="only check the claims against the repository, then stop")
    parser.add_argument("--no-check", action="store_true", help="skip the checks of the built folder")
    args = parser.parse_args()
    if args.claims:
        sys.exit(1 if verify_claims() else 0)
    if args.site_url and not re.fullmatch(r"https://[A-Za-z0-9.-]+(:[0-9]+)?(/[A-Za-z0-9._~/-]*)?", args.site_url):
        parser.error("--site-url is an https address without query or fragment")
    output = args.output.absolute()
    try:
        made = build(output, args.site_url, catalog=args.catalog, approvals=args.approvals, preview=args.serve)
    except ValueError as error:
        sys.exit(f"build failed: {error}")
    print(f"Built {made['pages']} pages and {made['shots']} pictures into {output}. No deployment performed.")
    if not args.no_check:
        sys.path.insert(0, str(SITE))
        from check import check_site
        problems = check_site(output)
        for problem in problems:
            print("CHECK:", problem, file=sys.stderr)
        print("Checks of the built folder: " + (f"{len(problems)} problems" if problems else "no problems"))
        if problems:
            sys.exit(1)
    if args.serve:
        serve(output, args.port)


if __name__ == "__main__":
    main()
