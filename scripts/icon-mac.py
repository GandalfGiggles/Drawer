#!/usr/bin/env python3
"""Draws the icon of Drawer for the Mac, the letters "Dih", and writes crates/app/icon.icns.

The letters are drawn from circles and lines, as scripts/icon.ps1 draws them for Windows, so no
font and no licence is needed. Only the sheet of paper is as the Mac wants it: a rounded square
with soft corners that fills 824 of 1024 pixels, with a shadow below. macOS 26 puts icons of
another shape onto a gray plate.

    python3 scripts/icon-mac.py               writes crates/app/icon.icns
    python3 scripts/icon-mac.py --look DIR    also writes each picture as a PNG into DIR

Only the standard library of Python is needed, and iconutil, which every Mac has.
"""

import math
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

PAPER = (250, 248, 243)
INK = (24, 24, 28)
LINE = (120, 118, 114)

# The sheet of paper in a picture of 1024 pixels, and the radius of its corners, as Apple has it.
SHEET = 824
CORNER = 185.4
# The shadow below the sheet, also in pixels of 1024.
SHADOW_OPACITY = 0.22
SHADOW_BLUR = 18.0
SHADOW_DOWN = 9.0
# The letters in a sheet of 256 pixels, as scripts/icon.ps1 has them: how thick lines are, how wide
# D and h are, the space between letters, how high capitals and small letters are.
LETTERS = (28, 88, 76, 14, 132, 92)

# The names that iconutil expects, and how many pixels each picture has on a side. The pictures of
# 16 and 32 points for screens of one pixel per point are left out on purpose: iconutil stores them
# in an old form, and macOS 26 then puts the icon onto a gray plate in these sizes (seen on 26.6).
# It makes them from the bigger ones instead, which works.
PICTURES = [
    ("icon_16x16@2x", 32),
    ("icon_32x32@2x", 64),
    ("icon_128x128", 128),
    ("icon_128x128@2x", 256),
    ("icon_256x256", 256),
    ("icon_256x256@2x", 512),
    ("icon_512x512", 512),
    ("icon_512x512@2x", 1024),
]


# Outlines. Each is a list of points around a closed shape.


def arc(center_x, center_y, radius_x, radius_y, start, sweep):
    """Points along a part of an ellipse, clockwise from `start`, in degrees from the right."""
    radius = max(radius_x, radius_y)
    # So close that the straight pieces are never more than a thousandth of a pixel off. macOS 26
    # lights the edges like glass, and with coarser pieces it shows specks on them.
    step = 2 * math.acos(max(-1.0, 1 - 0.001 / max(radius, 0.001)))
    count = max(1, math.ceil(math.radians(abs(sweep)) / step))
    angles = (math.radians(start + sweep * i / count) for i in range(count + 1))
    return [(center_x + radius_x * math.cos(a), center_y + radius_y * math.sin(a)) for a in angles]


def curve(a, b, c, d, count=480):
    """Points along a Bezier curve."""
    points = []
    for i in range(count + 1):
        t = i / count
        s = 1 - t
        # Added one by one: sum() gives other last digits in newer Pythons, and other pixels.
        points.append(
            tuple(
                s * s * s * a[k] + 3 * s * s * t * b[k] + 3 * s * t * t * c[k] + t * t * t * d[k]
                for k in (0, 1)
            )
        )
    return points


def smooth_square(left, top, side, radius):
    """The square with rounded corners of the Mac, which turn in more gently than circles do."""
    # The right upper corner: distances from the right edge and from the top, in radiuses. These
    # are the numbers that SwiftUI itself draws with its "continuous" corners.
    corner = [
        ((1.52866495, 0), (1.08849001, 0), (0.86840701, 0), (0.63149399, 0.07491140)),
        ((0.63149399, 0.07491140), (0.37282401, 0.16906001), (0.16906001, 0.37282401),
         (0.07491140, 0.63149399)),
        ((0.07491140, 0.63149399), (0, 0.86840701), (0, 1.08849001), (0, 1.52866495)),
    ]
    points = []
    # The other corners are the same one, turned by a quarter each time.
    for quarter in range(4):
        for piece in corner:
            placed = []
            for from_right, from_top in piece:
                x, y = side - from_right * radius, from_top * radius
                for _ in range(quarter):
                    x, y = side - y, x
                placed.append((left + x, top + y))
            points += curve(*placed)
    return points


def inside_of(outline, corner, side, edge):
    """The same outline made smaller, so that a line of `edge` pixels stays around it. `corner` is
    where its square begins, both across and down."""
    scale = (side - 2 * edge) / side
    return [tuple(corner + edge + (p - corner) * scale for p in point) for point in outline]


def box(left, top, wide, high):
    return [(left, top), (left + wide, top), (left + wide, top + high), (left, top + high)]


def bowl(x, y, wide, high, thick):
    """The D: a bowl that is open to the left, with its hole."""
    round_ = min(high, 2 * (wide - thick))
    outer = arc(x + wide - round_ / 2, y + high / 2, round_ / 2, high / 2, -90, 180)
    outer += [(x, y + high), (x, y)]
    hole = round_ - 2 * thick
    half = (high - 2 * thick) / 2
    inner = arc(x + wide - thick - hole / 2, y + high / 2, hole / 2, half, -90, 180)
    inner += [(x + thick, y + high - thick), (x + thick, y + thick)]
    return [outer, inner]


def arch(x, y, wide, high, thick):
    """The arch of the h, open below."""
    outer = arc(x + wide / 2, y + wide / 2, wide / 2, wide / 2, 180, 180)
    outer += [(x + wide, y + high), (x, y + high)]
    hole = wide - 2 * thick
    inner = arc(x + thick + hole / 2, y + thick + hole / 2, hole / 2, hole / 2, 180, 180)
    inner += [(x + wide - thick, y + high), (x + thick, y + high)]
    return [outer, inner]


# Filling. The part of each pixel that lies inside is calculated exactly, so edges are smooth.


def coverage(outlines, size):
    """For every pixel of a `size` x `size` picture, the part of it inside, from 0 to 1. A shape
    inside of another one is a hole. Returns (pixel number, part) for those that are not empty."""
    width = size + 2
    area = {}
    for outline in outlines:
        for (x0, y0), (x1, y1) in zip(outline, outline[1:] + outline[:1]):
            if y0 == y1:
                continue
            direction = 1.0 if y0 < y1 else -1.0
            if y0 > y1:
                x0, y0, x1, y1 = x1, y1, x0, y0
            slope = (x1 - x0) / (y1 - y0)
            x = x0 + slope * max(0.0, -y0)
            for row in range(max(0, int(y0)), min(size, math.ceil(y1))):
                part = min(row + 1, y1) - max(row, y0)
                next_x = x + slope * part
                height = part * direction
                add_piece(area, row * width, min(x, next_x), max(x, next_x), height)
                x = next_x
    across = [x for outline in outlines for x, _ in outline]
    down = [y for outline in outlines for _, y in outline]
    filled = []
    for row in range(max(0, int(min(down))), min(size, math.ceil(max(down)))):
        total = 0.0
        for column in range(max(0, int(min(across))), min(size, math.ceil(max(across)))):
            total += area.get(row * width + column, 0.0)
            inside = math.fabs(total) % 2.0
            inside = 2.0 - inside if inside > 1.0 else inside
            if inside > 1e-6:
                filled.append((row * size + column, inside))
    return filled


def add_piece(area, start, left, right, height):
    """A piece of an edge within one row, from `left` to `right`: what it adds to each pixel and,
    by the running total, to all pixels after it."""

    def add(column, value):
        area[start + column] = area.get(start + column, 0.0) + value

    first = math.floor(left)
    last = math.ceil(right)
    if last <= first + 1:
        middle = (left + right) / 2 - first
        add(first, height * (1 - middle))
        add(first + 1, height * middle)
        return
    per_pixel = 1 / (right - left)
    from_first = left - first
    a0 = 0.5 * per_pixel * (1 - from_first) * (1 - from_first)
    into_last = right - last + 1
    am = 0.5 * per_pixel * into_last * into_last
    add(first, height * a0)
    if last == first + 2:
        add(first + 1, height * (1 - a0 - am))
    else:
        a1 = per_pixel * (1.5 - from_first)
        add(first + 1, height * (a1 - a0))
        for column in range(first + 2, last - 1):
            add(column, height * per_pixel)
        a2 = a1 + (last - first - 3) * per_pixel
        add(last - 1, height * (1 - a2 - am))
    add(last, height * am)


class Picture:
    """Colors are kept multiplied by how opaque they are, which mixes them rightly."""

    def __init__(self, size):
        self.size = size
        self.pixels = [[0.0] * (size * size) for _ in range(4)]

    def paint(self, filled, color, opacity=1.0):
        r, g, b, a = self.pixels
        for place, part in filled:
            alpha = part * opacity
            keep = 1 - alpha
            r[place] = color[0] * alpha + r[place] * keep
            g[place] = color[1] * alpha + g[place] * keep
            b[place] = color[2] * alpha + b[place] * keep
            a[place] = alpha + a[place] * keep

    def bytes(self):
        r, g, b, a = self.pixels
        out = bytearray(4 * self.size * self.size)
        for place, alpha in enumerate(a):
            if alpha * 255 >= 0.5:
                four = place * 4
                out[four] = min(255, round(r[place] / alpha))
                out[four + 1] = min(255, round(g[place] / alpha))
                out[four + 2] = min(255, round(b[place] / alpha))
                out[four + 3] = min(255, round(alpha * 255))
        return bytes(out)


def shadow(outline, size):
    """The outline, moved down and blurred."""
    scale = size / 1024
    blur = SHADOW_BLUR * scale
    # A blur is smooth, so it can be calculated in a smaller picture and then made bigger.
    shrink = max(1, int(blur / 4))
    small = size // shrink
    moved = [(x / shrink, (y + SHADOW_DOWN * scale) / shrink) for x, y in outline]
    sharp = [0.0] * (small * small)
    for place, part in coverage([moved], small):
        sharp[place] = part
    weights = gauss(blur / shrink)
    soft = blurred(blurred(sharp, small, weights, 1), small, weights, small)
    if shrink > 1:
        soft = enlarged(soft, small, shrink, size)
    return [(place, part) for place, part in enumerate(soft) if part > 1e-4]


def gauss(sigma):
    reach = max(1, math.ceil(3 * sigma))
    weights = [math.exp(-(i * i) / (2 * sigma * sigma)) for i in range(-reach, reach + 1)]
    total = math.fsum(weights)
    return [w / total for w in weights]


def blurred(values, size, weights, step):
    """Blurs along rows with a `step` of 1, along columns with a `step` of `size`."""
    reach = len(weights) // 2
    out = [0.0] * len(values)
    for line in range(size):
        start = line * (size if step == 1 else 1)
        strip = [values[start + i * step] for i in range(size)]
        if not any(strip):
            continue
        wide = [0.0] * reach + strip + [0.0] * reach
        for i in range(size):
            around = wide[i:i + 2 * reach + 1]
            out[start + i * step] = math.fsum(map(float.__mul__, weights, around))
    return out


def enlarged(values, small, times, size):
    """Makes a picture `times` bigger, mixing between the pixels."""
    places = []
    for i in range(size):
        at = min(max((i + 0.5) / times - 0.5, 0.0), small - 1.0)
        low = min(int(at), small - 2)
        places.append((low, at - low))
    out = []
    for y, down in places:
        above = values[y * small:(y + 1) * small]
        below = values[(y + 1) * small:(y + 2) * small]
        row = [a + (b - a) * down for a, b in zip(above, below)]
        out += [row[x] + (row[x + 1] - row[x]) * right for x, right in places]
    return out


# The icon itself.


def mac_picture(size):
    """A picture of the icon with `size` pixels on a side."""
    sheet = round(size * SHEET / 1024)
    # With the same margin on both sides, on whole pixels.
    sheet -= (size - sheet) % 2
    margin = (size - sheet) // 2
    outer = smooth_square(margin, margin, sheet, CORNER * sheet / SHEET)
    picture = Picture(size)
    picture.paint(shadow(outer, size), (0, 0, 0), SHADOW_OPACITY)
    # A sheet of paper with a thin line around it, as on Windows.
    picture.paint(coverage([outer], size), LINE)
    inner = inside_of(outer, margin, sheet, max(0.5, sheet / 64))
    picture.paint(coverage([inner], size), PAPER)
    letters(picture, size, sheet)
    return picture


def letters(picture, size, sheet_side):
    """D, i and h, placed as scripts/icon.ps1 places them."""
    # All in whole pixels, or small letters get blurred.
    thick, wide_d, wide_h, gap, capital, small = (
        max(1, round(value * sheet_side / 256)) for value in LETTERS
    )
    left = math.floor((size - (wide_d + wide_h + thick + 2 * gap)) / 2)
    top = math.floor((size - capital) / 2)
    bottom = top + capital

    def fill(outlines):
        picture.paint(coverage(outlines, size), INK)

    fill(bowl(left, top, wide_d, capital, thick))
    left += wide_d + gap
    fill([box(left, bottom - small, thick, small)])
    if sheet_side < 48:
        fill([box(left, top, thick, thick)])
    else:
        r = thick * 1.16 / 2
        fill([arc(left - thick * 0.08 + r, top + r, r, r, 0, 360)])
    left += thick + gap
    fill(arch(left, bottom - small, wide_h, small, thick))
    fill([box(left, top, thick, capital)])


def png(picture):
    size = picture.size
    data = picture.bytes()
    rows = [data[y * size * 4:(y + 1) * size * 4] for y in range(size)]
    filtered = bytearray()
    above = bytes(size * 4)
    for row in rows:
        # Each line as the difference to the line above, which packs well for flat shapes.
        filtered.append(2)
        filtered += bytes((a - b) & 255 for a, b in zip(row, above))
        above = row

    def part(kind, body):
        check = zlib.crc32(kind + body)
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", check)

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"".join(
        [
            b"\x89PNG\r\n\x1a\n",
            part(b"IHDR", header),
            # The colors are the usual ones of screens.
            part(b"sRGB", b"\x00"),
            part(b"IDAT", zlib.compress(bytes(filtered), 9)),
            part(b"IEND", b""),
        ]
    )


def main(arguments):
    look = None
    if arguments:
        if len(arguments) != 2 or arguments[0] != "--look":
            raise SystemExit("Usage: icon-mac.py [--look FOLDER]")
        look = Path(arguments[1])
        look.mkdir(parents=True, exist_ok=True)
    goal = Path(__file__).resolve().parent.parent / "crates" / "app" / "icon.icns"
    pictures = {}
    with tempfile.TemporaryDirectory() as folder:
        set_ = Path(folder) / "icon.iconset"
        set_.mkdir()
        for name, size in PICTURES:
            if size not in pictures:
                pictures[size] = png(mac_picture(size))
                if look:
                    (look / f"mac-{size}.png").write_bytes(pictures[size])
            (set_ / f"{name}.png").write_bytes(pictures[size])
        subprocess.run(["iconutil", "-c", "icns", "-o", str(goal), str(set_)], check=True)
    print(f"Wrote {goal}")


if __name__ == "__main__":
    main(sys.argv[1:])
