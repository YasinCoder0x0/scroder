#!/usr/bin/env python3
"""Builds Scroder's icon font from the SVG files in resources/icons.

Lucide icons for general actions, and Scroder's own drawings for the
editing tools, the transport and the track headers, drawn on the same 24 px
grid with the same 2 px stroke. See resources/icons/README.md for their
sources and licences.

Strokes are turned into filled outlines so the font renders like any other
text.

Writes resources/fonts/ScroderIcons.ttf and src/icon_glyphs.rs. Needs the
fontTools, picosvg and skia-pathops packages (pip install fonttools
picosvg skia-pathops). Run it from
anywhere:

    python3 scripts/make_icon_font.py
"""

from __future__ import annotations

import os
import re

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.svgLib.path import parse_path
from fontTools.ttLib.removeOverlaps import removeOverlaps
from pathops import FillType, Path as SkPath, PathOp, op
from picosvg.svg import SVG

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ICONS = os.path.join(ROOT, "resources", "icons")
UPM = 1024
FIRST = 0xE000
# The stroke as a share of the icon's side: 2 px on a 24 px grid.
STROKE = 2 / 24

# (constant, folder, file). Codepoints follow this order: add new icons at
# the end so existing codepoints never change.
GLYPHS = [
    ("MONITOR", "lucide", "monitor"),
    ("APP_WINDOW", "lucide", "app-window"),
    ("SQUARE_DASHED", "lucide", "square-dashed"),
    ("CROP", "lucide", "crop"),
    ("FILM", "lucide", "film"),
    ("SLIDERS", "lucide", "sliders-horizontal"),
    ("CPU", "lucide", "cpu"),
    ("VOLUME", "lucide", "volume-2"),
    ("MIC", "lucide", "mic"),
    ("POINTER", "lucide", "mouse-pointer-2"),
    ("WEBCAM", "lucide", "webcam"),
    ("TIMER", "lucide", "timer"),
    ("HOURGLASS", "lucide", "hourglass"),
    ("FOLDER", "lucide", "folder"),
    ("FOLDER_OPEN", "lucide", "folder-open"),
    ("HOUSE", "lucide", "house"),
    ("REFRESH", "lucide", "refresh-cw"),
    ("CAMERA", "lucide", "camera"),
    ("IMAGE", "lucide", "image"),
    ("TRASH", "lucide", "trash"),
    ("CHECK", "lucide", "check"),
    ("EXTERNAL_LINK", "lucide", "external-link"),
    ("KEYBOARD", "lucide", "keyboard"),
    ("WARNING", "lucide", "triangle-alert"),
    ("X", "lucide", "x"),
    ("ZAP", "lucide", "zap"),
    ("FLIP_HORIZONTAL", "lucide", "flip-horizontal"),
    ("PICTURE_IN_PICTURE", "lucide", "picture-in-picture-2"),
    ("INFO", "lucide", "info"),
    ("COPY", "lucide", "copy"),
    ("SCISSORS", "lucide", "scissors"),
    ("UNDO", "lucide", "undo-2"),
    ("REDO", "lucide", "redo-2"),
    ("PLUS", "lucide", "plus"),
    ("MINUS", "lucide", "minus"),
    ("UPLOAD", "lucide", "upload"),
    ("DOWNLOAD", "lucide", "download"),
    ("VOLUME_OFF", "lucide", "volume-off"),
    ("MAXIMIZE", "lucide", "maximize-2"),
    ("COPY_PLUS", "lucide", "copy-plus"),
    ("PENCIL", "lucide", "pencil"),
    ("SAVE", "lucide", "save"),
    ("MAGNET", "lucide", "magnet"),
    ("LOCK", "lucide", "lock"),
    ("LOCK_OPEN", "lucide", "lock-open"),
    ("EYE", "lucide", "eye"),
    ("EYE_OFF", "lucide", "eye-off"),
    ("LINK", "lucide", "link-2"),
    ("MENU", "lucide", "menu"),
    ("SETTINGS", "lucide", "settings"),
    ("SEARCH", "lucide", "search"),
    ("CHEVRON_DOWN", "lucide", "chevron-down"),
    ("CHEVRON_RIGHT", "lucide", "chevron-right"),
    ("CHEVRON_UP", "lucide", "chevron-up"),
    ("CHEVRON_LEFT", "lucide", "chevron-left"),
    ("HEADPHONES", "lucide", "headphones"),
    ("HAND", "lucide", "hand"),
    ("TYPE", "lucide", "type"),
    ("ELLIPSIS", "lucide", "ellipsis"),
    ("ZOOM_IN", "lucide", "zoom-in"),
    ("ZOOM_OUT", "lucide", "zoom-out"),
    ("LAYERS", "lucide", "layers"),
    ("RAZOR", "scroder", "split"),
    ("SELECTION_ARROW", "scroder", "pointer"),
    ("MARKER", "scroder", "flag"),
    ("TRACK_SELECT_FORWARD", "scroder", "select-right"),
    ("TRACK_SELECT_BACKWARD", "scroder", "select-left"),
    ("RIPPLE_EDIT", "scroder", "ripple"),
    ("ROLLING_EDIT", "scroder", "roll"),
    ("RATE_STRETCH", "scroder", "stretch"),
    ("SLIP", "scroder", "slip"),
    ("SLIDE", "scroder", "slide"),
    ("GO_TO_IN", "scroder", "to-in"),
    ("GO_TO_OUT", "scroder", "to-out"),
    ("MARK_IN", "scroder", "in"),
    ("MARK_OUT", "scroder", "out"),
    ("PLAY", "scroder", "play"),
    ("PAUSE", "scroder", "pause"),
    ("STEP_BACK", "scroder", "step-back"),
    ("STEP_FORWARD", "scroder", "step-forward"),
    ("RECORD", "scroder", "dot"),
    ("STOP", "scroder", "stop"),
    ("TRACK_SYNC_LOCK", "scroder", "track-linked"),
    ("TRACK_LOCK_OPEN", "scroder", "track-open"),
    ("TRACK_MIC", "scroder", "track-voice"),
    ("TRACK_KEYFRAMES", "scroder", "track-keys"),
    ("FX", "scroder", "wand"),
    ("FX_BOX", "scroder", "wand-box"),
    ("KEY", "scroder", "key"),
    ("KEY_FILLED", "scroder", "key-filled"),
    ("KEY_PREVIOUS", "scroder", "key-previous"),
    ("KEY_NEXT", "scroder", "key-next"),
    ("LIFT_CLIP", "scroder", "lift"),
    ("EXTRACT_CLIP", "scroder", "extract"),
    ("INSERT_CLIP", "scroder", "insert"),
    ("OVERWRITE_CLIP", "scroder", "overwrite"),
    ("SYNC_LOCK", "scroder", "sync"),
    ("PREVIOUS_EDIT", "scroder", "previous-cut"),
    ("NEXT_EDIT", "scroder", "next-cut"),
    ("PLAY_IN_TO_OUT", "scroder", "play-range"),
    ("FILM_AUDIO", "scroder", "clip-sound"),
    ("MIC_OFF", "lucide", "mic-off"),
    ("VIDEO", "lucide", "video"),
    ("VIDEO_OFF", "lucide", "video-off"),
    ("ROTATE_CCW", "lucide", "rotate-ccw"),
    ("CIRCLE_CHECK", "lucide", "circle-check"),
]

# Icons whose weight is not in the middle of their ink box, moved (right
# and down, in 24 px grid units) so they look centred: triangles toward
# their point, the arrow cursor away from its heavy tip.
OPTICAL_SHIFT = {
    "play": (1.0, 0.0),
    "key-next": (0.5, 0.0),
    "key-previous": (-0.5, 0.0),
    "pointer": (0.6, 0.3),
}

# Each folder's drawn stroke width, in its view box's units.
BASE_STROKE = {"lucide": 2.0, "scroder": 2.0}


def restroke(text: str, folder: str, view: float) -> str:
    """Scales every stroke width so the stroke is STROKE of the icon's side."""
    factor = STROKE * view / BASE_STROKE[folder]

    def scale(m: re.Match) -> str:
        return f'stroke-width="{float(m.group(1)) * factor:.4f}"'

    return re.sub(r'stroke-width="([0-9.]+)"', scale, text)


def glyph(folder: str, name: str):
    path = os.path.join(ICONS, folder, name + ".svg")
    with open(path, encoding="utf-8") as f:
        text = f.read()
    text = re.sub(r"<!--.*?-->", "", text, flags=re.S)
    view = float(re.search(r'viewBox="0 0 ([0-9.]+)', text).group(1))
    text = restroke(text, folder, view)
    pico = SVG.fromstring(text).topicosvg()
    # Join the shapes (strokes turned into outlines, and fills) into one
    # outline, each shape filled by its own rule first, so a fill and the
    # stroke around it cannot cancel out where they overlap.
    ink = None
    for shape in pico.shapes():
        part = SkPath()
        parse_path(shape.d, part.getPen())
        if getattr(shape, "fill_rule", "nonzero") == "evenodd":
            part.fillType = FillType.EVEN_ODD
        part.simplify()
        ink = part if ink is None else op(ink, part, PathOp.UNION)
    tt = TTGlyphPen(None)
    if ink is None:
        return tt.glyph()
    pen = Cu2QuPen(tt, max_err=1.0, reverse_direction=False)
    k = UPM / view
    # Centre the drawing's ink in the em box, so every icon sits in the
    # middle of whatever holds it. Some shapes look off centre when their
    # box is centred, so they move a little (see OPTICAL_SHIFT).
    x0, y0, x1, y1 = ink.bounds
    sx, sy = OPTICAL_SHIFT.get(name, (0.0, 0.0))
    dx = view / 2 - (x0 + x1) / 2 + sx * view / 24
    dy = view / 2 - (y0 + y1) / 2 + sy * view / 24
    # SVG's y axis points down; a font's points up.
    ink.draw(TransformPen(pen, (k, 0, 0, -k, dx * k, UPM - dy * k)))
    return tt.glyph()


def main() -> None:
    order = [".notdef"] + [f"g{i}" for i in range(len(GLYPHS))]
    glyphs = {".notdef": TTGlyphPen(None).glyph()}
    cmap = {}
    for i, (_, folder, name) in enumerate(GLYPHS):
        glyphs[f"g{i}"] = glyph(folder, name)
        cmap[FIRST + i] = f"g{i}"

    fb = FontBuilder(UPM, isTTF=True)
    fb.setupGlyphOrder(order)
    fb.setupCharacterMap(cmap)
    fb.setupGlyf(glyphs)
    # Each glyph's left side bearing must be where its drawing starts: text
    # renderers place the outline by it, and a bearing of 0 on an icon that
    # starts further right moves the icon off centre by that much.
    glyf = fb.font["glyf"]
    bearings = {}
    for name in order:
        g = glyf[name]
        g.recalcBounds(glyf)
        bearings[name] = (UPM, g.xMin if g.numberOfContours else 0)
    fb.setupHorizontalMetrics(bearings)
    # The em box is the line: ascent the whole em, no descent or gap, so an
    # icon laid out as text fills exactly its font size.
    fb.setupHorizontalHeader(ascent=UPM, descent=0, lineGap=0)
    fb.setupNameTable({"familyName": "Scroder Icons", "styleName": "Regular"})
    fb.setupOS2(
        sTypoAscender=UPM,
        sTypoDescender=0,
        sTypoLineGap=0,
        usWinAscent=UPM,
        usWinDescent=0,
        fsSelection=0x40 | 0x80,
        version=4,
    )
    fb.setupPost()
    fb.font["head"].flags |= 1 << 3
    # A stroke and a fill that overlap would cancel out where they meet in
    # renderers that add up coverage, leaving holes: merge them into one
    # outline.
    removeOverlaps(fb.font)
    glyf, hmtx = fb.font["glyf"], fb.font["hmtx"]
    for name in order:
        g = glyf[name]
        g.recalcBounds(glyf)
        hmtx[name] = (UPM, getattr(g, "xMin", 0) if g.numberOfContours else 0)
    fb.save(os.path.join(ROOT, "resources", "fonts", "ScroderIcons.ttf"))

    lines = [
        "// Generated by scripts/make_icon_font.py: the codepoint of each icon",
        "// in resources/fonts/ScroderIcons.ttf. Do not edit by hand.",
        "",
        "#![allow(dead_code)]",
        "",
    ]
    for i, (const, folder, name) in enumerate(GLYPHS):
        lines.append(f"/// `{folder}/{name}.svg`")
        lines.append(f"pub const {const}: char = '\\u{{{FIRST + i:X}}}';")
    with open(os.path.join(ROOT, "src", "icon_glyphs.rs"), "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(lines) + "\n")
    print(f"{len(GLYPHS)} icons")


if __name__ == "__main__":
    main()
