# Icons

`scripts/make_icon_font.py` builds these into
`resources/fonts/ScroderIcons.ttf`. Every icon is drawn on a 24 px grid with
a 2 px round stroke.

| Folder | Source | Licence |
| --- | --- | --- |
| `lucide/` | [Lucide](https://lucide.dev) 1.63.0 (`lucide-static`), for general actions | ISC (`lucide/LICENSE`) |
| `scroder/` | Drawn for Scroder: the editing tools, transport and track headers | Scroder's licence |

To add an icon, copy its SVG file into the folder, add it at the end of
`GLYPHS` in `scripts/make_icon_font.py`, and run the script.
