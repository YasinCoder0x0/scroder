# Icons

Scroder draws the icons of the FilmCraft video editor
(<https://github.com/storytold/filmcraft>), taken unchanged from the icon
catalog of craft-libs (<https://github.com/storytold/craft-libs>,
`crates/ui-contract/icons`). `scripts/make_icon_font.py` builds them into
`resources/fonts/ScroderIcons.ttf`, drawing every stroke at 7.29 % of the
icon's size as FilmCraft does.

| Folder | Source | Licence |
| --- | --- | --- |
| `lucide/` | [Lucide](https://lucide.dev) 1.63.0 (`lucide-static`), the set FilmCraft shows | ISC (`lucide/LICENSE`) |
| `craft/` | craft-libs' own drawings for FilmCraft's editing tools, transport and track headers | MIT or Apache 2.0 (`craft/LICENSE-MIT`, `craft/LICENSE-APACHE`) |
| `craft/circle-filled.svg` | [Phosphor](https://phosphoricons.com) 2.0.8, fill weight | MIT (`craft/Phosphor-LICENSE`) |
| `craft/stop-filled.svg` | Drawn for Scroder in the style of `play-filled.svg` | MIT (Scroder's licence) |

To add an icon, copy its SVG file into the folder, add it at the end of
`GLYPHS` in `scripts/make_icon_font.py`, and run the script.
