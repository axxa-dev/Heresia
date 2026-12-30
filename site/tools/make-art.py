#!/usr/bin/env -S uv run --script
# /// script
# dependencies = ["numpy", "pillow"]
# ///
"""Cut the pictures of the first page out of the two paintings in assets/hero: site/art/*.webp.

Everything is measured on the paintings' own board, 2032 by 1152, and src/style.css places the pictures by the same
numbers (printed at the end). The woman is one picture, with a small map beside it of how far the wind moves her hair; the
ring, its heartbeat and the light that runs along it are three.
"""
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

REPO = Path(__file__).resolve().parents[2]
SOURCE, OUT = REPO / 'assets/hero', REPO / 'site/art'
BOARD = (2032, 1152)
CENTRE, RADIUS = (1030, 584), 420  # of the ring, and half the square it is cut in


def read(name):
    # Premultiplied while it is resized, or what stood behind her would show along her hair.
    picture = Image.open(SOURCE / name).convert('RGBA').convert('RGBa').resize(BOARD, Image.LANCZOS)
    return np.asarray(picture.convert('RGBA')).astype(np.float32) / 255


def region(*polygons, soft=5):
    """1 inside the polygons, 0 outside, with a soft edge."""
    mask = Image.new('L', BOARD)
    for points in polygons:
        ImageDraw.Draw(mask).polygon(points, fill=255)
    return np.asarray(mask.filter(ImageFilter.GaussianBlur(soft))).astype(np.float32) / 255


def ramp(start, end):
    """0 left of `start`, 1 right of `end`."""
    t = np.clip((np.arange(BOARD[0]) - start) / (end - start), 0, 1)
    return (t * t * (3 - 2 * t))[None, :].astype(np.float32)


def write(name, picture, box=None, quality=92):
    image = Image.fromarray((np.clip(picture, 0, 1) * 255 + .5).astype(np.uint8), 'RGBA')
    box = box or image.getchannel('A').point(lambda a: 255 if a > 3 else 0).getbbox()
    image = image.crop(box)
    OUT.mkdir(exist_ok=True)
    image.save(OUT / f'{name}.webp', quality=quality, alpha_quality=90, method=6)
    print(f'{name}: --x:{box[0]};--y:{box[1]};--w:{image.width}  {image.width}x{image.height}  '
          f'{(OUT / f"{name}.webp").stat().st_size // 1024} KiB')


def woman():
    figure = read('figure.png')
    # What is all but invisible is dust the cutting left around her.
    figure[..., 3] = np.clip((figure[..., 3] - .03) / .97, 0, 1)
    write('woman', figure, (1100, 209, 2032, 1152), 94)
    # How far the wind moves each point (src/app.js): red, the hair behind her, from the crown out to its ends; green, the
    # locks that hang by her face and under her chin.
    behind = region([(1560, 200), (2032, 200), (2032, 965), (1985, 940), (1880, 830), (1800, 735), (1700, 712), (1600, 600)],
                    soft=14) * ramp(1600, 2010) ** 1.15
    down = np.clip((np.arange(BOARD[1]) - 300) / 230, 0, 1)[:, None]
    hanging = region([(1140, 200), (1330, 200), (1262, 380), (1250, 500), (1262, 580), (1140, 600)], soft=9) * down
    chin = region([(1240, 690), (1300, 672), (1372, 680), (1340, 760), (1240, 780)], soft=9)
    chin = chin * np.clip((1390 - np.arange(BOARD[0])) / 110, 0, 1)[None, :]
    sway = np.dstack([behind, np.maximum(hanging, chin * .8), np.zeros_like(behind), np.ones_like(behind)])
    small = Image.fromarray((np.clip(sway[209:1152, 1100:2032], 0, 1) * 255).astype(np.uint8), 'RGBA').convert('RGB')
    small.resize((233, 236), Image.LANCZOS).save(OUT / 'sway.webp', quality=92, method=6)


def ring():
    drawn = read('ring.png')
    x, y = CENTRE
    # The ring without its beat: the left edge is the right one, mirrored.
    whole = drawn.copy()
    left = np.arange(2 * x - BOARD[0] + 1, x)
    whole[:, left] = drawn[:, 2 * x - left]
    whole[:, :left[0]] = 0
    square = (x - RADIUS, y - RADIUS, x + RADIUS, y + RADIUS)
    write('ring', whole, square)
    beat = drawn.copy()
    beat[..., 3] = np.clip(drawn[..., 3] - whole[..., 3], 0, 1)
    beat[..., 3] *= region([(560, 480), (770, 480), (770, 700), (560, 700)], soft=4)
    write('beat', beat)
    # The light: soft, on a true circle, behind the point it has reached (the beat, at the left).
    rows, columns = np.mgrid[0:BOARD[1], 0:BOARD[0]]
    behind = (np.arctan2(rows - y, columns - x) + np.pi) % (2 * np.pi)  # clockwise from the left
    since = 2 * np.pi - behind
    head = np.clip(since / .16, 0, 1)
    tail = np.clip(1 - since / 1.6, 0, 1) ** 2 * head * head * (3 - 2 * head)
    off = np.hypot(rows - y, columns - x) - 398
    glow = .9 * np.exp(-(off / 3.4) ** 2) + .4 * np.exp(-(off / 10) ** 2)
    light = np.dstack([np.full(glow.shape, c, np.float32) for c in (.9, 1, .74)] + [np.clip(glow, 0, 1) * tail])
    write('light', light, square)


def motes():
    """Dust in the light around her."""
    chance = np.random.default_rng(64)
    layer = Image.new('RGBA', (1500, 1000))
    for _ in range(70):
        x, y = chance.uniform(20, 1480), chance.uniform(20, 980)
        size = float(chance.choice([1.2, 1.6, 2.2, 3.2], p=[.4, .3, .2, .1]))
        colour = [(200, 245, 150), (242, 206, 130), (240, 248, 232)][chance.integers(3)]
        dot = Image.new('RGBA', layer.size, (*colour, 0))
        ImageDraw.Draw(dot).ellipse((x - size, y - size, x + size, y + size), fill=(*colour, int(chance.uniform(70, 200))))
        layer.alpha_composite(dot.filter(ImageFilter.GaussianBlur(size * .55)))
    write('motes', np.asarray(layer).astype(np.float32) / 255, (0, 0, 1500, 1000), 80)


def card(out, size, scale, left, top, letter, words, under=()):
    """The first picture with its words, for where a link to the site is shown and for the Brand page."""
    board = Image.new('RGBA', BOARD, (0, 0, 0, 255))
    glow = Image.new('RGBA', BOARD)
    ImageDraw.Draw(glow).ellipse((1090, 130, 1870, 910), fill=(110, 170, 45, 60))
    board.alpha_composite(glow.filter(ImageFilter.GaussianBlur(120)))
    for name, x, y, width in (('motes', 700, 60, 1330), ('ring', 1004, 52, 950), ('beat', 972, 404, 148), ('woman', 1100, 209, 932)):
        layer = Image.open(OUT / f'{name}.webp').convert('RGBA')
        board.alpha_composite(layer.resize((width, round(layer.height * width / layer.width)), Image.LANCZOS), (x, y))
    board = board.resize((round(BOARD[0] * scale), round(BOARD[1] * scale)), Image.LANCZOS)
    picture = Image.new('RGBA', size, (0, 0, 0, 255))
    picture.paste(board, (left, top))
    pen = ImageDraw.Draw(picture)
    sign = Image.open(REPO / 'assets/icon/heresia.png').convert('RGBA')
    font = lambda points: ImageFont.truetype(str(REPO / 'site/fonts/Marcellus.woff2'), points)
    x, y = letter['at']
    side = round(letter['sign'])
    picture.alpha_composite(sign.resize((side, side), Image.LANCZOS), (x, y))
    pen.text((x + side + 6, y + side * .53), 'ERESIA', font=font(round(side * .82)), fill='#eff4e9', anchor='lm')
    for text, at, points, colour in words:
        pen.text(at, text, font=font(points), fill=colour)
    picture.convert('RGB').save(out, optimize=True)
    print(out.name, picture.size, out.stat().st_size // 1024, 'KiB')


def portrait():
    """Her beside the ring, for the About page of the application."""
    whole = Image.open(REPO / 'assets/hero/hero.png').convert('RGB')
    out = REPO / 'crates/heresia-ui/assets/portrait.png'
    whole.crop((0, 130, 1800, 670)).resize((720, 216), Image.LANCZOS).save(out, optimize=True)
    print(out.name, out.stat().st_size // 1024, 'KiB')


def her():
    """She alone, for the head of a page of the application: down to the clasp of her cloak, where she fades out."""
    figure = read('figure.png')
    figure[..., 3] = np.clip((figure[..., 3] - .03) / .97, 0, 1)
    cut = figure[209:884, 1100:2032]
    fade = np.clip((cut.shape[0] - np.arange(cut.shape[0])) / 190, 0, 1)
    cut[..., 3] *= (fade * fade * (3 - 2 * fade))[:, None]
    image = Image.fromarray((cut * 255 + .5).astype(np.uint8), 'RGBA').convert('RGBa').resize((640, 464), Image.LANCZOS)
    out = REPO / 'crates/heresia-ui/assets/her.png'
    image.convert('RGBA').save(out, optimize=True)
    print(out.name, out.stat().st_size // 1024, 'KiB')


def cards():
    white, green, quiet = '#eff4e9', '#a5dd62', '#b2baa9'
    card(REPO / 'assets/icon/heresia-social.png', (1200, 630), .625, -70, -46, {'at': (64, 54), 'sign': 50},
         [('Watch', (60, 160), 88, white), ('what runs.', (60, 246), 88, white), ('Question it.', (60, 332), 88, green),
          ('Processes, devices, services', (64, 476), 26, quiet), ('and containers. Open source.', (64, 510), 26, quiet)])
    card(REPO / 'assets/hero/hero.png', (1800, 900), .886, 0, -60, {'at': (110, 330), 'sign': 116},
         [('Watch what runs.', (112, 480), 62, quiet), ('Question it.', (112, 552), 62, green)])


if __name__ == '__main__':
    woman()
    ring()
    motes()
    cards()
    portrait()
    her()
