#!/usr/bin/env python3
"""Builds Scroder's icon font from the SVG files in resources/icons.

The icons are the ones the FilmCraft editor draws: Lucide icons for general
actions, and FilmCraft's own drawings (from craft-libs) for the editing tools,
the transport and the track headers. See resources/icons/README.md for their
sources and licences.

Every stroke is drawn at 7.29 % of the icon's size, as FilmCraft draws them,
then turned into filled outlines so the font renders like any other text.

Writes resources/fonts/ScroderIcons.ttf and src/icon_glyphs.rs. Needs the
fontTools and picosvg packages (pip install fonttools picosvg). Run it from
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
from picosvg.svg import SVG

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ICONS = os.path.join(ROOT, "resources", "icons")
UPM = 1024
FIRST = 0xE000
# FilmCraft's `stroke.icon`: the stroke as a share of the icon's side.
STROKE = 0.0729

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
    ("RAZOR", "craft", "razor"),
    ("SELECTION_ARROW", "craft", "selection-arrow"),
    ("MARKER", "craft", "marker"),
    ("TRACK_SELECT_FORWARD", "craft", "track-select-forward"),
    ("TRACK_SELECT_BACKWARD", "craft", "track-select-backward"),
    ("RIPPLE_EDIT", "craft", "ripple-edit"),
    ("ROLLING_EDIT", "craft", "rolling-edit"),
    ("RATE_STRETCH", "craft", "rate-stretch"),
    ("SLIP", "craft", "slip"),
    ("SLIDE", "craft", "slide"),
    ("GO_TO_IN", "craft", "go-to-in"),
    ("GO_TO_OUT", "craft", "go-to-out"),
    ("MARK_IN", "craft", "mark-in"),
    ("MARK_OUT", "craft", "mark-out"),
    ("PLAY", "craft", "play-filled"),
    ("PAUSE", "craft", "pause-filled"),
    ("STEP_BACK", "craft", "step-back-filled"),
    ("STEP_FORWARD", "craft", "step-forward-filled"),
    ("CIRCLE_FILLED", "craft", "circle-filled"),
    ("STOP", "craft", "stop-filled"),
    ("TRACK_SYNC_LOCK", "craft", "track-sync-lock"),
    ("TRACK_LOCK_OPEN", "craft", "track-lock-open"),
    ("TRACK_MIC", "craft", "track-mic"),
    ("TRACK_KEYFRAMES", "craft", "track-keyframes"),
    ("FX", "craft", "fx"),
    ("FX_BOX", "craft", "fx-box"),
    ("KEY", "craft", "key-linear"),
    ("KEY_FILLED", "craft", "key-linear-filled"),
    ("KEY_PREVIOUS", "craft", "key-previous"),
    ("KEY_NEXT", "craft", "key-next"),
    ("LIFT_CLIP", "craft", "lift-clip"),
    ("EXTRACT_CLIP", "craft", "extract-clip"),
    ("INSERT_CLIP", "craft", "insert-clip"),
    ("OVERWRITE_CLIP", "craft", "overwrite-clip"),
    ("SYNC_LOCK", "craft", "sync-lock"),
    ("PREVIOUS_EDIT", "craft", "previous-edit"),
    ("NEXT_EDIT", "craft", "next-edit"),
    ("PLAY_IN_TO_OUT", "craft", "play-in-to-out"),
    ("FILM_AUDIO", "craft", "film-audio"),
]

# Each folder's drawn stroke width, in its view box's units.
BASE_STROKE = {"lucide": 2.0, "craft": 16.0}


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
    tt = TTGlyphPen(None)
    pen = Cu2QuPen(tt, max_err=1.0, reverse_direction=False)
    k = UPM / view
    # SVG's y axis points down; a font's points up.
    flip = TransformPen(pen, (k, 0, 0, -k, 0, UPM))
    for shape in pico.shapes():
        parse_path(shape.d, flip)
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
    fb.setupHorizontalMetrics({g: (UPM, 0) for g in order})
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
