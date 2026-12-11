#!/usr/bin/env python3
"""Generates the Scroder application icon (ICO, PNGs and raw RGBA for egui).

The script only uses the Python standard library so it can be re-run on any
machine without extra tooling. Run it from the project root:

    python3 scripts/make_icons.py
"""

from __future__ import annotations

import math
import os
import struct
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RES = os.path.join(ROOT, "resources")
SIZES = [16, 24, 32, 48, 64, 128, 256]
SS = 1  # edges are anti-aliased analytically

# Brand aqua (theme::BRAND_PRIMARY = #00FFC7) with a lighter top-left and a
# deeper bottom-right for depth. The letter is the dark ink drawn on the
# accent in the app (theme::DARK.on_accent), since white does not read on
# the aqua.
PRIMARY = (0, 255, 199)        # #00FFC7
PRIMARY_LIGHT = (110, 255, 222)
PRIMARY_DEEP = (0, 204, 160)
INK = (4, 31, 25)              # #041F19
WHITE = (255, 255, 255)
RECORD_RED = (229, 72, 77)  # the record button red used in the app


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def mix(c1, c2, t: float):
    t = max(0.0, min(1.0, t))
    return tuple(lerp(a, b, t) for a, b in zip(c1, c2))


def coverage(distance: float) -> float:
    """Anti-aliased coverage of a shape at a signed distance (pixels)."""
    return max(0.0, min(1.0, 0.5 - distance))


def squircle_distance(px: float, py: float, size: float) -> float:
    """Approximate signed distance to the superellipse |x|^5 + |y|^5 = 1."""
    half = size * 0.5 * 0.94
    nx = abs(px - size * 0.5) / half
    ny = abs(py - size * 0.5) / half
    return ((nx ** 5 + ny ** 5) ** 0.2 - 1.0) * half


def seg_dist(px, py, ax, ay, bx, by):
    vx, vy = bx - ax, by - ay
    t = max(0.0, min(1.0, ((px - ax) * vx + (py - ay) * vy) / (vx * vx + vy * vy)))
    return math.hypot(px - (ax + vx * t), py - (ay + vy * t))


def polygon_distance(px, py, pts):
    """Signed distance to a polygon (negative inside)."""
    inside = False
    nearest = float("inf")
    for i, (ax, ay) in enumerate(pts):
        bx, by = pts[(i + 1) % len(pts)]
        nearest = min(nearest, seg_dist(px, py, ax, ay, bx, by))
        if (ay > py) != (by > py) and px < ax + (py - ay) * (bx - ax) / (by - ay):
            inside = not inside
    return -nearest if inside else nearest


def s_pieces(size: float):
    """The two halves of the bold S, with its middle stroke left out for the
    record light: the top bar running down the left side, and the right side
    running into the bottom bar. Straight strokes, crisp inner corners,
    chamfered outer corners and short hooks on both ends. Coordinates are
    fractions of the icon, y pointing down."""
    left, right, top, bottom = 0.27, 0.73, 0.19, 0.81
    stroke, chamfer, hook = 0.145, 0.07, 0.045
    upper = [
        (right - chamfer, top),
        (left + chamfer, top),
        (left, top + chamfer),
        (left, 0.5),
        (left + stroke, 0.5),
        (left + stroke, top + stroke),
        (right - stroke, top + stroke),
        (right - stroke, top + stroke + hook),
        (right, top + stroke + hook),
        (right, top + chamfer),
    ]
    # The lower half is the upper half turned half a circle.
    lower = [(1.0 - x, 1.0 - y) for x, y in upper]
    return [[(x * size, y * size) for x, y in piece] for piece in (upper, lower)]


def render_hires(size: int, ss: int = 1):
    """Returns straight-alpha RGBA tuples at size*ss resolution: a bold,
    sharp-edged dark S on the aqua rounded square, with a red record light
    in a dark ring where its middle stroke would be."""
    hi = size * ss
    pieces = s_pieces(hi)
    center = hi * 0.5
    dot = hi * 0.072
    ring = hi * 0.022

    pixels = []
    for y in range(hi):
        for x in range(hi):
            px, py = x + 0.5, y + 0.5
            bg = coverage(squircle_distance(px, py, hi))
            if bg <= 0.0:
                pixels.append((0, 0, 0, 0))
                continue
            t = (px + py) / (2.0 * hi)
            col = mix(PRIMARY_LIGHT, PRIMARY, t * 1.6) if t < 0.5 else mix(PRIMARY, PRIMARY_DEEP, (t - 0.5) * 2.0)
            glow = max(0.0, 1.0 - math.hypot(px / hi - 0.3, py / hi - 0.15) * 2.2)
            col = mix(col, WHITE, glow * 0.10)
            letter = min(polygon_distance(px, py, piece) for piece in pieces)
            col = mix(col, INK, coverage(letter))
            d = math.hypot(px - center, py - center)
            col = mix(col, INK, coverage(d - dot - ring))
            col = mix(col, RECORD_RED, coverage(d - dot))

            r, g, b = (int(round(v)) for v in col)
            pixels.append((r, g, b, int(round(bg * 255))))
    return pixels, hi


def downsample(pixels, hi: int, size: int):
    out = []
    scale = hi // size
    inv = 1.0 / (scale * scale)
    for y in range(size):
        for x in range(size):
            ar = ag = ab = aa = 0.0
            for sy in range(scale):
                row = (y * scale + sy) * hi
                for sx in range(scale):
                    r, g, b, a = pixels[row + x * scale + sx]
                    af = a / 255.0
                    ar += r * af
                    ag += g * af
                    ab += b * af
                    aa += af
            if aa <= 0.0001:
                out.append((0, 0, 0, 0))
                continue
            out.append(
                (
                    int(round(ar / aa)),
                    int(round(ag / aa)),
                    int(round(ab / aa)),
                    int(round(aa * inv * 255.0)),
                )
            )
    return out


def ico_bitmap_bits(rgba, size: int):
    header = struct.pack(
        "<IiiHHIIiiII",
        40,
        size,
        size * 2,
        1,
        32,
        0,
        size * size * 4,
        0,
        0,
        0,
        0,
    )
    body = bytearray()
    for y in range(size - 1, -1, -1):
        for x in range(size):
            r, g, b, a = rgba[y * size + x]
            body += bytes((b, g, r, a))
    mask_row = ((size + 31) // 32) * 4
    mask = bytearray()
    for y in range(size - 1, -1, -1):
        row = bytearray(mask_row)
        for x in range(size):
            if rgba[y * size + x][3] < 128:
                row[x // 8] |= 0x80 >> (x % 8)
        mask += row
    return header + bytes(body) + bytes(mask)


def build_ico(path: str):
    images = []
    for size in SIZES:
        pixels, hi = render_hires(size)
        rgba = downsample(pixels, hi, size)
        images.append((size, ico_bitmap_bits(rgba, size)))

    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = bytearray()
    data = bytearray()
    for size, bits in images:
        entries += struct.pack(
            "<BBBBHHII",
            0 if size >= 256 else size,
            0 if size >= 256 else size,
            0,
            0,
            1,
            32,
            len(bits),
            offset,
        )
        data += bits
        offset += len(bits)

    with open(path, "wb") as fh:
        fh.write(header)
        fh.write(entries)
        fh.write(data)


def write_raw_rgba(path: str, size: int):
    pixels, hi = render_hires(size)
    rgba = downsample(pixels, hi, size)
    with open(path, "wb") as fh:
        for r, g, b, a in rgba:
            fh.write(bytes((r, g, b, a)))


def write_png(path: str, size: int, ss: int = SS):
    pixels, hi = render_hires(size, ss)
    rgba = downsample(pixels, hi, size)
    raw = bytearray()
    for y in range(size):
        raw.append(0)
        for x in range(size):
            raw += bytes(rgba[y * size + x])

    def chunk(tag: bytes, payload: bytes) -> bytes:
        return (
            struct.pack(">I", len(payload))
            + tag
            + payload
            + struct.pack(">I", zlib.crc32(tag + payload) & 0xFFFFFFFF)
        )

    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9))
    png += chunk(b"IEND", b"")
    with open(path, "wb") as fh:
        fh.write(png)


def main():
    os.makedirs(RES, exist_ok=True)
    build_ico(os.path.join(RES, "Scroder.ico"))
    write_raw_rgba(os.path.join(RES, "icon_256.rgba"), 256)
    write_png(os.path.join(RES, "icon_256.png"), 256)
    write_png(os.path.join(RES, "icon_1024.png"), 1024)
    print("Generated resources/Scroder.ico, icon_256.rgba, icon_256.png, icon_1024.png")


if __name__ == "__main__":
    main()
