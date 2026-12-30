#!/usr/bin/env python3
"""Draw Heresia's own interface glyphs: crates/heresia-ui/assets/icons/*.svg.

One hand for all of them, taken from the sign: a line of one width with cut corners, never round; verticals that lean like
the posts of the H; and in each glyph one living thing in colour: the heartbeat, a four-pointed spark or a leaf of her
hairpin. The colours are names, not paint: `currentColor` is the line, and the three below are the parts the window
colours by its theme (src/window/glyph.rs), in this order: the living thing, her gold, a warning.
"""
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / 'crates/heresia-ui/assets/icons'
LIVE, GOLD, WARN = '#7AD6C5', '#F2A65A', '#EE7B64'
WIDTH = 1.7


def line(d, colour='currentColor', width=WIDTH):
    return f'<path d="{d}" fill="none" stroke="{colour}" stroke-width="{width}" stroke-miterlimit="8"/>'


def fill(d, colour=LIVE):
    return f'<path d="{d}" fill="{colour}"/>'


def ring(x, y, r, colour='currentColor', width=WIDTH):
    return f'<circle cx="{x}" cy="{y}" r="{r}" fill="none" stroke="{colour}" stroke-width="{width}"/>'


def spark(x, y, a, b=None, colour=LIVE):
    """A four-pointed star, `a` tall and `b` wide from its middle."""
    b = b or a * .72
    k = .16
    n = lambda v: f'{v:.2f}'.rstrip('0').rstrip('.')
    at = lambda px, py: f'{n(x + px)} {n(y + py)}'
    return fill(f'M{at(0, -a)}Q{at(b * k, -a * k)} {at(b, 0)}Q{at(b * k, a * k)} {at(0, a)}Q{at(-b * k, a * k)} {at(-b, 0)}'
                f'Q{at(-b * k, -a * k)} {at(0, -a)}Z', colour)


# Two leaves on one stem, as on the right post of the sign; the stem stands at x, y.
def leaves(x, y, s=1., colour=LIVE):
    n = lambda v: f'{v:.2f}'.rstrip('0').rstrip('.')
    p = lambda px, py: f'{n(x + px * s)} {n(y + py * s)}'
    return fill(f'M{p(0, 0)}Q{p(-2.6, -4.6)} {p(1.4, -8.6)}Q{p(3.2, -4)} {p(0, 0)}Z'
                f'M{p(.9, -.2)}Q{p(2.8, -4.6)} {p(8, -5)}Q{p(5.6, -.4)} {p(.9, -.2)}Z', colour)


FRAME = 'M3 4.6L21 3.4V20.6L3 19.4Z'
BEAT = 'M2 12.5H6.6L9 8.4L12.4 17.4L15.2 9.8L16.6 12.5H22'

GLYPHS = {
    # The places
    'apps': fill('M3 3.4L10.6 4.8V10.6H3Z') + line('M13.6 4.7L20.2 3.6V10.6H13.6ZM3.8 13.6H10.4V19.4L3.8 20.4ZM13.6 13.6H20.2V20.4L13.6 19.4Z'),
    'performance': line('M5.2 7.2A8.6 8.6 0 1 1 5.2 16.8') + line(BEAT.replace('H22', 'H18.4'), LIVE, 2),
    'services': line('M3.8 4.6L20.2 3.4V8.4H3.8ZM3.8 10.4H20.2V14.4H3.8ZM3.8 16.4H20.2V20.6L3.8 19.6Z') + spark(7.2, 6.4, 1.7, 1.5) + spark(7.2, 12.4, 1.7, 1.5) + spark(7.2, 18.2, 1.5, 1.4, GOLD),
    'containers': fill('M12 2.8L20 7.2L12 11.6L4 7.2Z') + line('M12 2.8L20 7.2V16.8L12 21.2L4 16.8V7.2ZM4 7.2L12 11.6L20 7.2M12 11.6V21.2'),
    'extension': line('M13 8.6H3.8V19.4L16.6 20.6V12.6') + leaves(12.6, 11.6, 1.12),
    # The tools of the bar
    'settings': line('M3 7.4H8.2M14.2 7.4H21M3 16.6H11M17 16.6H21') + spark(11.2, 7.4, 4.4, 3.6) + spark(14, 16.6, 4.4, 3.6, GOLD),
    'more': spark(4.4, 12, 3.4, 3) + spark(12, 12, 3.4, 3, GOLD) + spark(19.6, 12, 3.4, 3, WARN),
    'search': ring(10.4, 10.4, 6.6) + line('M15.2 15.2L21 21', width=2.2) + spark(10.4, 10.4, 3.8, 2.8),
    'bell': line('M5 17.2L6.4 14.8V9.6L12 4L17.6 9.6V14.8L19 17.2ZM12 4V2.2') + spark(12, 20.4, 2.2, 2.6, GOLD),
    'target': ring(12, 12, 7.4) + line('M12 1.8V6.2M12 17.8V22.2M1.8 12H6.2M17.8 12H22.2') + spark(12, 12, 3.6, 3),
    'graph': line('M3.6 3V20.4H21.4') + line('M6.6 15.4L10.4 9.6L13.6 13.2L20.4 5', LIVE, 2),
    'close': line('M5.4 5.4L18.6 18.6M18.6 5.4L5.4 18.6', WARN, 2.1),
    # Panels and where they stand
    'sidebar': fill('M3.6 5.2L9 4.9V19.1L3.6 18.8Z') + line(FRAME) + line('M9.4 4.2V19.8'),
    'dock-left': fill('M3.6 5.2L12 4.7V19.3L3.6 18.8Z') + line(FRAME),
    'dock-right': fill('M12 4.7L20.4 4.1V19.9L12 19.3Z') + line(FRAME),
    'float': line('M14.6 5.6V3.9L3 4.6V16.6H7.4') + fill('M9.4 8.6L21 7.8V20.6L9.4 19.8Z') + line('M9.4 8.6L21 7.8V20.6L9.4 19.8Z'),
    # Programs
    'program': line(FRAME) + line('M3 8.8H21') + spark(12, 14.4, 3.6, 3),
    'system-process': line('M6.4 6.6L17.6 6V18L6.4 17.4ZM9.4 6V2.6M14.6 6V2.6M9.4 18V21.4M14.6 18V21.4M6 9.6H2.6M6 14.4H2.6M18 9.6H21.4M18 14.4H21.4') + spark(12, 12, 3.4, 3),
    'system-no-executable': line('M6.4 6.6L17.6 6V18L6.4 17.4ZM9.4 6V2.6M14.6 6V2.6M9.4 18V21.4M14.6 18V21.4M6 9.6H2.6M6 14.4H2.6M18 9.6H21.4M18 14.4H21.4') + line('M9.6 12H14.4', GOLD, 2),
    # The sections of Settings
    'contrast': fill('M12 3.4A8.6 8.6 0 0 1 12 20.6Z') + ring(12, 12, 8.6),
    'table': fill('M3.6 5.2L20.4 4.1V8.8H3.6Z') + line(FRAME) + line('M3 9.2H21M3 14.2H21M9.6 9.2V19.8'),
    'layout': fill('M3.6 5.2L20.4 4.1V8.8H3.6Z') + line(FRAME) + line('M3 9.2H21M14.4 9.2V20'),
    'keyboard': line('M2.4 7L21.6 6.2V17.8L2.4 17Z') + line('M5.8 10.4H7.8M10 10.4H12M14.2 10.4H18.2') + line('M7.6 14H16.4', LIVE, 2),
    'shield': line('M12 2.6L19.8 5.4V11.6Q19.4 18 12 21.4Q4.6 18 4.2 11.6V5.4Z') + leaves(10, 15.6, .92),
    'diagnostics': line('M4.6 3.8L14.8 3L19.4 7.6V21L4.6 20.2ZM14.6 3.2V7.8H19.2') + line('M6.6 14.2H8.8L10.4 11.2L12.8 17L14.4 14.2H17.4', LIVE, 1.8),
    'info': ring(12, 12, 8.8) + line('M12 11V17', width=2) + spark(12, 7.4, 2, 1.8),
    'moon': line('M19.8 14.6A8.6 8.6 0 1 1 10.4 3.6A7 7 0 0 0 19.8 14.6Z') + spark(17.4, 6.4, 3.4, 2.6, GOLD),
}


def main():
    for name, body in GLYPHS.items():
        (OUT / f'{name}.svg').write_text(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{body}</svg>\n')
    print(f'{len(GLYPHS)} glyphs')


if __name__ == '__main__':
    main()
