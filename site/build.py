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
BRAND_SOURCES = {
    "heresia.svg": "heresia-cu-fundal-dark-preview.svg",
    "heresia-light.svg": "heresia-cu-fundal-light-preview.svg",
    "heresia-mark.svg": "heresia-transparent-dark-preview.svg",
    "heresia-mark-light.svg": "heresia-transparent-light-preview.svg",
    "heresia-web.svg": "heresia-web.svg",
}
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
    "licenses/IconPark-LICENSE.txt": REPO / "crates/heresia-ui/assets/IconPark-LICENSE",
    "licenses/Floorplan-MIT.txt": ARCHITECTURE_SOURCE / "floorplan-MIT.txt",
    "brand/schema.json": REPO / "assets/concept/heresia-brand-schema-v5.json",
    # What a link preview and a phone's home screen show of the site (head(): og:image, twitter:image, apple-touch-icon).
    "brand/heresia-social.png": REPO / "assets/icon/heresia-social.png",
    "brand/heresia-touch.png": REPO / "assets/icon/heresia-touch.png",
}
SOCIAL_IMAGE = "brand/heresia-social.png"
TOUCH_ICON = "brand/heresia-touch.png"
# Site-only assets kept in site/ (the application does not use them).
FONT = "fonts/Inter-latin-wght.woff2"
FONT_SHA256 = "3100e775e8616cd2611beecfa23a4263d7037586789b43f035236a2e6fbd4c62"
FILES = ("fonts/Inter-latin-wght.woff2", "fonts/OFL-Inter.txt", "fonts/SOURCE.txt")
# The hero's interactive model: its markup is a fragment of src/ (expanded into the home page with the application's own
# glyphs), and its stylesheet and script are published beside the other files so that the page's policy allows them.
DEMO = SRC / "demo"
DEMO_CSS, DEMO_JS = "demo/window.css", "demo/window.js"
DEMO_FILES = (DEMO_CSS, DEMO_JS)
DEMO_SCREENS = ("apps", "performance", "services", "containers", "actions")  # what HeresiaWindow.show() understands

KOFI_URL = "https://ko-fi.com/DarkPhilosophy"  # the application's own link (settings_view/about/support.rs, docs/support.md)
APACHE_URL = "https://www.apache.org/licenses/LICENSE-2.0"
INTER_URL = "https://github.com/rsms/inter"
FONTSOURCE_URL = "https://fontsource.org/fonts/inter"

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
                 "The Heresia mark, its light and dark palettes, the adaptive SVG and the offline Brand Studio."),
    ARCHITECTURE_PAGE: ("Architecture", "Architecture — Heresia",
                        "Explore the desktop owner, Rust workspace, extension boundary and signed build delivery."),
    "licenses.html": ("Licenses", "Licenses and credits — Heresia",
                      "Heresia is Apache-2.0 free software. The license, the notice, the interface glyphs derived from IconPark, the components the application credits, and this website's typeface."),
}
NAVIGATION = tuple((name, meta[0]) for name, meta in PAGES.items() if name != "extensions.html")
CSP = ("default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'none'; "
       "object-src 'none'; base-uri 'none'; form-action 'none'")

# ---- The lifeline: geometry taken from the application's Ko-fi button (settings_view/about/support.rs, `lifeline`) ----
# A beat is (dx, dy) with dx in the button's pixels and dy in units of the amplitude (up is negative).
BEAT = ((-34, 0.0), (-27, -0.22), (-20, 0.0), (-12, 0.0), (-8, 0.25), (-3.5, -1.0), (1, 0.8), (5.5, 0.0), (14, 0.0), (21, -0.38), (29, 0.0), (36, 0.0))
# viewBox size, where the beats stand (fractions of the width), how wide a beat is drawn, and the sweep of the bright point
# (seconds of travel, then seconds of rest) as the application times it: 1550 ms, then 850 ms.
PULSES = {
    "hero": {"w": 1280, "h": 80, "centers": (0.11, 0.37, 0.63, 0.89), "scale": 1.5, "sweep": 3.4, "rest": 2.6},
    "button": {"w": 640, "h": 80, "centers": (0.17, 0.83), "scale": 1.0, "sweep": 1.55, "rest": 0.85},
    "footer": {"w": 1280, "h": 80, "centers": (0.5,), "scale": 1.5, "sweep": 1, "rest": 1},
}
MARGIN = 0.06  # the bright point starts and ends this far outside the line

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

    # The headline's underline: a flat line with one heartbeat, stretched over the word it sits under (used as a mask).
    d = "M0 14 L50 14 L53 12.4 L56 14 L58.5 14 L60.5 9.5 L63 19.5 L65.5 3 L68 17 L70 13.5 L72.5 14 L120 14"
    underline = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 24" preserveAspectRatio="none">'
                 f'<path d="{d}" fill="none" stroke="#000" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" vector-effect="non-scaling-stroke"/></svg>\n')

    assets = {
        f"brand/{name}": strip_comments((BRAND / source).read_text(encoding="utf-8"))
        for name, source in BRAND_SOURCES.items()
    }
    assets["brand/underline.svg"] = underline
    return assets


ROLE = {("fill", "#7AD6C5"): "fm", ("fill", "#F2A65A"): "fa", ("fill", "#EE7B64"): "fc",
        ("stroke", "#7AD6C5"): "sm", ("stroke", "#F2A65A"): "sa", ("stroke", "#EE7B64"): "sc"}


def glyph(name: str) -> str:
    """One of the application's IconPark-derived glyphs, inline. Its three role colours become classes, so that the page's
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

def pulse_points(variant: str):
    v = PULSES[variant]
    middle, amp = v["h"] / 2, v["h"] * 0.36
    points = [(0.0, middle)]
    for centre in v["centers"]:
        points += [(centre * v["w"] + dx * v["scale"], middle + dy * amp) for dx, dy in BEAT]
    points.append((float(v["w"]), middle))
    return points


def pulse(variant: str, host: bool = True, animated: bool = True, extra: str = "") -> str:
    """The lifeline as a component: the trace, a lit copy of it that the bright point drags behind it, and the point."""
    v = PULSES[variant]
    d = "M" + " L".join(f"{x:.1f} {y:.1f}" for x, y in pulse_points(variant))
    box = f'viewBox="0 0 {v["w"]} {v["h"]}" preserveAspectRatio="none" focusable="false"'
    mark = f' data-pulse="{variant}"' if host and animated else ""
    lit = f'<span class="pulse-lit"><svg {box}><path class="trace" d="{d}"/></svg></span><i class="pulse-dot"></i>' if animated else ""
    return f'<span class="pulse{extra}"{mark} aria-hidden="true"><svg {box}><path class="trace" d="{d}"/></svg>{lit}</span>'


def pulse_css() -> str:
    """The animation of every lifeline: --head (the bright point's place), the point's height and the lit trail's fade, all on
    one linear clock, so that the point is where the line is when it is there. Only with motion allowed."""
    rules, frames = [], []
    for variant, v in PULSES.items():
        if variant == "footer":
            continue
        cycle = v["sweep"] + v["rest"]
        fraction = v["sweep"] / cycle * 100

        def at(x_fraction):
            return fraction * (x_fraction + MARGIN) / (1 + 2 * MARGIN)
        points = pulse_points(variant)
        stops = {0.0: (points[0][1] / v["h"] * 100, 0.0)}
        for x, y in points:
            x_fraction = x / v["w"]
            edge = max(0.0, min(1.0, min(x_fraction, 1 - x_fraction) / 0.05))
            stops[round(at(x_fraction), 3)] = (y / v["h"] * 100, edge)
        for x_fraction in (0.05, 0.95):  # the point shows fully between these and fades outside them
            stops.setdefault(round(at(x_fraction), 3), (50.0, 1.0))
        stops[round(fraction, 3)] = (50.0, 0.0)
        stops[100.0] = (50.0, 0.0)
        dot = "".join(f"{p:g}%{{top:{top:.2f}%;opacity:{opacity:.2f}}}" for p, (top, opacity) in sorted(stops.items()))
        fade = fraction + (100 - fraction) * 0.18
        frames.append(f"@keyframes pulse-{variant}-head{{0%{{--head:{-MARGIN * 100:g}%}}{fraction:.3f}%{{--head:{(1 + MARGIN) * 100:g}%}}100%{{--head:{(1 + MARGIN) * 100:g}%}}}}")
        frames.append(f"@keyframes pulse-{variant}-dot{{{dot}}}")
        frames.append(f"@keyframes pulse-{variant}-lit{{0%{{opacity:0}}2%{{opacity:1}}{fraction:.3f}%{{opacity:1}}{fade:.3f}%{{opacity:0}}100%{{opacity:0}}}}")
        clock = f"{cycle:g}s linear infinite"
        rules.append(f'[data-pulse="{variant}"]{{animation:pulse-{variant}-head {clock}}}'
                     f'[data-pulse="{variant}"] .pulse-dot{{animation:pulse-{variant}-dot {clock}}}'
                     f'[data-pulse="{variant}"] .pulse-lit{{animation:pulse-{variant}-lit {clock};'
                     '-webkit-mask-image:linear-gradient(90deg,transparent calc(var(--head) - 26%),#000 var(--head),transparent calc(var(--head) + .6%));'
                     'mask-image:linear-gradient(90deg,transparent calc(var(--head) - 26%),#000 var(--head),transparent calc(var(--head) + .6%))}')
    return ("/* generated by build.py from the lifeline geometry */\n" + "\n".join(frames)
            + "\n@media(prefers-reduced-motion:no-preference){\n" + "\n".join(rules) + "\n}\n")


# ================================================================================================ the pictures of the application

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
        if item.get("hue") not in ("accent", "mint", "amber", "coral", "violet"):
            raise ValueError(f"shots/manifest.json: bad screen hue {item.get('hue')!r}")
        for key in ("kicker", "title", "text"):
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
        cards.append(f'<li><button class="rail-card hue-{item["hue"]}" type="button" data-screen="{e(item["screen"])}" aria-current="{"true" if index == 0 else "false"}">'
                     f'<span class="rail-kicker">{e(item["kicker"])}</span><span class="rail-title">{e(item["title"])}</span>'
                     f'<span class="rail-text">{e(item["text"])}</span><span class="rail-progress" aria-hidden="true"></span></button></li>')
    model = expand_placeholders((DEMO / "window.html").read_text(encoding="utf-8").strip(), ctx, "src/demo/window.html")
    return ('<div class="tour" id="tour"><figure class="window-frame">' + model +
            '<figcaption class="tour-note">An interactive model of Heresia on example data: press anything in it. Nothing '
            'here reads your computer, and the interface is still being redesigned.</figcaption></figure>'
            '<aside class="rail" aria-label="The screens of the application"><ul class="rail-list">' + "".join(cards) + "</ul></aside></div>")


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
    return (f'<figure class="term"><figcaption class="term-bar"><span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>'
            f'<span>{e(title)}</span></figcaption><pre><code>{e(text)}</code></pre></figure>')


# ================================================================================================ chrome and pages

def theme_icon() -> str:
    return ('<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false"><circle cx="12" cy="12" r="8.5" fill="none" stroke="currentColor" stroke-width="2"/>'
            '<path d="M12 3.5a8.5 8.5 0 0 1 0 17z" fill="currentColor"/></svg>')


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


def chrome(current: str, stars: int | None) -> tuple[str, str]:
    up = "../" if current == BRAND_PAGE else ""
    links = "".join(f'<a href="{up}{name}"' + (' aria-current="page"' if name == current else "") + f">{e(label)}</a>" for name, label in NAVIGATION)
    def marks(size: int) -> str:
        return f'<img class="mark" src="{up}brand/heresia-web.svg" width="{size}" height="{size}" alt="">'
    brand = (f'<a class="brand" href="{up}index.html" aria-label="Heresia, home"><span class="brand-line">{marks(44)}'
             '<span class="word">eresia</span></span><span class="edition">THE PROCESS WORKBENCH</span></a>')
    star = "" if stars is None else f'<span class="stars" title="{stars:,} stars on GitHub"><span aria-hidden="true">★</span> {compact(stars)}<span class="visually-hidden"> stars</span></span>'
    github = f'<a class="github" href="{REPOSITORY_URL}" rel="external noopener noreferrer">GitHub{star}</a>'
    header = (f'<header class="site-header">{brand}<nav aria-label="Main">{links}{github}'
              f'<button id="theme" class="theme" type="button" hidden aria-label="Switch theme">{theme_icon()}</button></nav></header>')
    small_brand = (f'<a class="brand" href="{up}index.html" aria-label="Heresia, home"><span class="brand-line">{marks(32)}'
                   '<span class="word">eresia</span></span></a>')
    footer = (f'<footer><span class="footer-line" aria-hidden="true">{pulse("footer", animated=False, extra=" footer-trace")}</span>{small_brand}'
              f'<p>Watch what runs. Question it.</p><div class="links">{links}<a href="{REPOSITORY_URL}" rel="external noopener noreferrer">Source on GitHub</a></div>'
              '<small>In development · No analytics · No advertising · Apache-2.0 · Typeface Inter, '
              f'<a href="{up}fonts/OFL-Inter.txt">SIL Open Font License</a> · Interface glyphs derived from IconPark, <a href="{up}licenses.html#glyphs">Licenses</a></small></footer>')
    return header, footer


def head(name: str, site_url: str | None) -> str:
    _, title, description = PAGES[name]
    up = "../" if name == BRAND_PAGE else ""
    policy = CSP.replace("connect-src 'none'", ARCHITECTURE_CSP) if name == ARCHITECTURE_PAGE else CSP
    tags = [
        '<meta charset="utf-8">', '<meta name="viewport" content="width=device-width,initial-scale=1">',
        f'<meta name="description" content="{e(description)}">', '<meta name="color-scheme" content="dark light">',
        '<meta name="theme-color" content="#000000" media="(prefers-color-scheme: dark)">',
        '<meta name="theme-color" content="#f2f8ff" media="(prefers-color-scheme: light)">', '<meta name="referrer" content="no-referrer">',
        f'<meta http-equiv="Content-Security-Policy" content="{e(policy)}">',
        f"<title>{e(title)}</title>",
        f'<link rel="icon" href="{up}brand/heresia-web.svg" type="image/svg+xml">',
        f'<link rel="preload" href="{up}{FONT}" as="font" type="font/woff2" crossorigin>',
        f'<link rel="stylesheet" href="{up}style.css">',
        *([f'<link rel="stylesheet" href="{DEMO_CSS}">'] if name == "index.html" else []),
        *(['<link rel="stylesheet" href="architecture/viewer.css">'] if name == ARCHITECTURE_PAGE else []),
        f'<script src="{up}theme.js"></script>',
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
                 '<meta property="og:image:alt" content="Heresia: Watch what runs. Question it. A native workbench for processes, '
                 'system resources and their evidence.">',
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
                    'alt="Heresia Brand Studio composition"><figcaption>Brand Studio composition · '
                    f'<a href="{path}" download>Download hero PNG</a></figcaption></figure>')
        if kind == "demo":
            return demo_markup(ctx)
        if kind == "glyph":
            return glyph(args[0])
        if kind == "pulse":
            return pulse(args[0])
        if kind == "kofi":
            return (f'<a class="kofi" data-pulse="button" href="{KOFI_URL}" rel="external noopener noreferrer">'
                    f'{pulse("button", host=False, extra="")}<span class="kofi-label">Support on Ko-fi'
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
    return ("<!doctype html>\n" f'<html lang="en"><head>{head(name, ctx["site_url"])}</head>\n'
            f'<body><a class="skip" href="#main">Skip to content</a>{header}\n{main}\n{footer}</body></html>\n')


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
    if hashlib.sha256((SITE / FONT).read_bytes()).hexdigest() != FONT_SHA256:
        raise ValueError(f"{FONT} is not the file this site was made with (fonts/SOURCE.txt)")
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
    css = (SRC / "style.css").read_text(encoding="utf-8")
    if "/*@pulse@*/" not in css:
        raise ValueError("src/style.css has lost the /*@pulse@*/ marker")
    css = css.replace("/*@pulse@*/", pulse_css())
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
    for script in ("theme.js", "app.js"):
        shutil.copyfile(SRC / script, output / script)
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
    used = {shot["file"] for shot in shots.values()}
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
