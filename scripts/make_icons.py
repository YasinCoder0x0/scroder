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

# Brand green (theme::BRAND_PRIMARY = #42A046) with a lighter top-left and a
# deeper bottom-right for depth.
PRIMARY = (66, 160, 70)        # #42A046
PRIMARY_LIGHT = (96, 182, 86)
PRIMARY_DEEP = (44, 132, 58)
WHITE = (255, 255, 255)


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def mix(c1, c2, t: float):
    t = max(0.0, min(1.0, t))
    return tuple(lerp(a, b, t) for a, b in zip(c1, c2))


def coverage(distance: float) -> float:
    """Anti-aliased coverage of a shape at a signed distance (pixels)."""
    return max(0.0, min(1.0, 0.5 - distance))


def seg_dist(px, py, ax, ay, bx, by):
    vx, vy = bx - ax, by - ay
    t = max(0.0, min(1.0, ((px - ax) * vx + (py - ay) * vy) / (vx * vx + vy * vy)))
    return math.hypot(px - (ax + vx * t), py - (ay + vy * t))


def squircle_distance(px: float, py: float, size: float) -> float:
    """Approximate signed distance to the superellipse |x|^5 + |y|^5 = 1."""
    half = size * 0.5 * 0.94
    nx = abs(px - size * 0.5) / half
    ny = abs(py - size * 0.5) / half
    return ((nx ** 5 + ny ** 5) ** 0.2 - 1.0) * half


def arc_distance(px, py, cx, cy, radius, gap):
    """Distance to a circular arc open on the right by +-`gap` radians, with
    round ends."""
    angle = math.atan2(py - cy, px - cx)
    if abs(angle) >= gap:
        return abs(math.hypot(px - cx, py - cy) - radius)
    ends = [(cx + radius * math.cos(a), cy + radius * math.sin(a)) for a in (gap, -gap)]
    return min(math.hypot(px - ex, py - ey) for ex, ey in ends)


def triangle_distance(px, py, pts, round_r):
    """Signed distance to a triangle with corners rounded by `round_r`.
    `pts` is the triangle already shrunk by `round_r`."""
    sides = []
    for i in range(3):
        ax, ay = pts[i]
        bx, by = pts[(i + 1) % 3]
        sides.append((bx - ax) * (py - ay) - (by - ay) * (px - ax))
    if all(v >= 0 for v in sides) or all(v <= 0 for v in sides):
        return -round_r
    edge = min(seg_dist(px, py, *pts[i], *pts[(i + 1) % 3]) for i in range(3))
    return edge - round_r


def render_hires(size: int, ss: int = 1):
    """Returns straight-alpha RGBA tuples at size*ss resolution.

    The mark is a rounded "C" opening to the right, with a play symbol
    inside it: a recorder and an editor in one letter.
    """
    hi = size * ss
    c = hi * 0.5
    small = size <= 32
    radius = hi * (0.255 if small else 0.262)
    stroke = hi * (0.15 if small else 0.118)
    gap = math.radians(48 if small else 44)
    tri = hi * 0.105
    tri_round = hi * 0.022
    tri_cx = c + hi * 0.012
    # Equilateral-ish play symbol pointing right, then shrunk for rounding.
    raw = [(tri_cx - tri * 0.62, c - tri), (tri_cx - tri * 0.62, c + tri), (tri_cx + tri, c)]
    centroid = (sum(x for x, _ in raw) / 3, sum(y for _, y in raw) / 3)
    shrink = 1.0 - tri_round * 2.6 / tri
    pts = [(centroid[0] + (x - centroid[0]) * shrink, centroid[1] + (y - centroid[1]) * shrink) for x, y in raw]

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

            ink = coverage(arc_distance(px, py, c, c, radius, gap) - stroke * 0.5)
            if not small:
                ink = max(ink, coverage(triangle_distance(px, py, pts, tri_round)))
            col = mix(col, WHITE, ink)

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
