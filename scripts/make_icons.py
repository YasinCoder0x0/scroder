#!/usr/bin/env python3
"""Generates Scroder's icons from the logos in resources/logos.

    app.svg         the application: Scroder.ico, icon_256.rgba, icon_256.png
                    and icon_1024.png
    recorder.svg    the recorder window: recorder_256.rgba
    screenshot.svg  the screenshot window: screenshot_256.rgba

The SVGs are drawn by headless Chrome or Edge onto a canvas at each size, so
small icons come from the vector art and not from a scaled-down picture.
Everything else uses only the Python standard library. Run it from the
project root:

    python3 scripts/make_icons.py
"""

from __future__ import annotations

import base64
import json
import os
import re
import shutil
import struct
import subprocess
import tempfile
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RES = os.path.join(ROOT, "resources")
LOGOS = os.path.join(RES, "logos")
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]

BROWSERS = [
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "google-chrome",
    "chromium",
    "chromium-browser",
]


def find_browser() -> str:
    for candidate in BROWSERS:
        if os.path.isfile(candidate):
            return candidate
        found = shutil.which(candidate)
        if found:
            return found
    raise SystemExit("make_icons.py needs Chrome, Chromium or Edge to draw the SVGs")


def load_svg(name: str) -> str:
    with open(os.path.join(LOGOS, name), encoding="utf-8") as fh:
        svg = fh.read()
    # Figma exports its background blur as a foreignObject. It blurs only
    # the flat purple behind the glass, so leaving it out changes nothing,
    # and a canvas that has drawn a foreignObject can no longer be read.
    return re.sub(r"<foreignObject.*?</foreignObject>", "", svg, flags=re.S)


PAGE = """<!DOCTYPE html><html><body><pre id="out"></pre><script>
const jobs = %s;
(async () => {
  const out = {};
  for (const [key, svg, size] of jobs) {
    const img = new Image();
    img.src = "data:image/svg+xml;base64," + btoa(svg);
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = size;
    const ctx = canvas.getContext("2d");
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(img, 0, 0, size, size);
    const data = ctx.getImageData(0, 0, size, size).data;
    let bin = "";
    for (let i = 0; i < data.length; i += 0x8000) {
      bin += String.fromCharCode.apply(null, data.subarray(i, i + 0x8000));
    }
    out[key] = btoa(bin);
  }
  document.getElementById("out").textContent = JSON.stringify(out);
})();
</script></body></html>"""


def render(jobs):
    """Draws each (key, svg file, size) job; returns {key: straight RGBA bytes}."""
    page_jobs = [[key, load_svg(name), size] for key, name, size in jobs]
    with tempfile.TemporaryDirectory() as tmp:
        page = os.path.join(tmp, "icons.html")
        with open(page, "w", encoding="utf-8") as fh:
            fh.write(PAGE % json.dumps(page_jobs))
        dom = subprocess.run(
            [
                find_browser(),
                "--headless=new",
                "--disable-gpu",
                f"--user-data-dir={os.path.join(tmp, 'profile')}",
                "--virtual-time-budget=20000",
                "--dump-dom",
                "file:///" + page.replace(os.sep, "/"),
            ],
            capture_output=True,
            text=True,
            check=True,
        ).stdout
    match = re.search(r'<pre id="out">(.*?)</pre>', dom, flags=re.S)
    if not match or not match.group(1):
        raise SystemExit("the browser did not draw the icons")
    drawn = json.loads(match.group(1))
    out = {}
    for key, _, size in jobs:
        rgba = base64.b64decode(drawn[key])
        assert len(rgba) == size * size * 4, key
        out[key] = rgba
    return out


def ico_bitmap_bits(rgba: bytes, size: int) -> bytes:
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, size * size * 4, 0, 0, 0, 0)
    body = bytearray()
    for y in range(size - 1, -1, -1):
        for x in range(size):
            i = (y * size + x) * 4
            r, g, b, a = rgba[i : i + 4]
            body += bytes((b, g, r, a))
    mask_row = ((size + 31) // 32) * 4
    mask = bytearray()
    for y in range(size - 1, -1, -1):
        row = bytearray(mask_row)
        for x in range(size):
            if rgba[(y * size + x) * 4 + 3] < 128:
                row[x // 8] |= 0x80 >> (x % 8)
        mask += row
    return header + bytes(body) + bytes(mask)


def write_ico(path: str, images):
    """images: list of (size, rgba)."""
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = bytearray()
    data = bytearray()
    for size, rgba in images:
        bits = ico_bitmap_bits(rgba, size)
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(bits), offset)
        data += bits
        offset += len(bits)
    with open(path, "wb") as fh:
        fh.write(header + entries + data)


def write_png(path: str, rgba: bytes, size: int):
    raw = bytearray()
    for y in range(size):
        raw.append(0)
        raw += rgba[y * size * 4 : (y + 1) * size * 4]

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


def write_raw(path: str, rgba: bytes):
    with open(path, "wb") as fh:
        fh.write(rgba)


def main():
    jobs = [(f"app{s}", "app.svg", s) for s in ICO_SIZES + [1024]]
    jobs += [("recorder256", "recorder.svg", 256), ("screenshot256", "screenshot.svg", 256)]
    drawn = render(jobs)

    write_ico(os.path.join(RES, "Scroder.ico"), [(s, drawn[f"app{s}"]) for s in ICO_SIZES])
    write_raw(os.path.join(RES, "icon_256.rgba"), drawn["app256"])
    write_png(os.path.join(RES, "icon_256.png"), drawn["app256"], 256)
    write_png(os.path.join(RES, "icon_1024.png"), drawn["app1024"], 1024)
    write_raw(os.path.join(RES, "recorder_256.rgba"), drawn["recorder256"])
    write_raw(os.path.join(RES, "screenshot_256.rgba"), drawn["screenshot256"])
    print(
        "Generated resources/Scroder.ico, icon_256.rgba, icon_256.png, icon_1024.png,"
        " recorder_256.rgba and screenshot_256.rgba"
    )


if __name__ == "__main__":
    main()
