#!/usr/bin/env python3
# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)

# Makes the front page's glyphs of the Devil's letter (1676, public domain;
# traced into art/devils-letter-glyphs.svg) ready for the page:
#
#   public/glyphs.svg   the sprite, one <symbol> per glyph, drawn in
#                       currentColor with the stroke width left to the page
#   src/lib/glyphs.ts   each glyph's size, so the page can scatter them
#                       before the sprite has loaded
#
# Run it after changing the art; both are committed, so the build needs no
# Python.
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "art" / "devils-letter-glyphs.svg"
SPRITE = ROOT / "public" / "glyphs.svg"
SIZES = ROOT / "src" / "lib" / "glyphs.ts"

symbols, sizes = [], []
for m in re.finditer(r'<symbol id="(glyph-\d+)" viewBox="([^"]+)">(.*?)</symbol>', SRC.read_text(), re.S):
    sid, box, body = m.groups()
    _, _, w, h = box.split()
    sizes.append((int(float(w)), int(float(h))))
    body = re.sub(r'\s*stroke-width="[^"]*"', "", body.strip())
    symbols.append(
        f'<symbol id="{sid}" viewBox="{box}" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">{body}</symbol>'
    )
assert len(symbols) == 90, len(symbols)

SPRITE.write_text('<svg xmlns="http://www.w3.org/2000/svg">\n' + "\n".join(symbols) + "\n</svg>\n")
SIZES.write_text(
    "// License-Identifier: HGL\n"
    "// Copyright (C) The Usecode Authors (see AUTHORS)\n\n"
    "// Made by scripts/glyphs.py from art/devils-letter-glyphs.svg; don't edit.\n\n"
    "/** The sprite of the Devil's letter's glyphs: `${GLYPH_SPRITE}#glyph-01` and on. */\n"
    'export const GLYPH_SPRITE = "/glyphs.svg";\n\n'
    "/** Each glyph's width and height in its symbol's units, glyph-01 first. */\n"
    "export const GLYPH_SIZES: readonly (readonly [number, number])[] = [\n"
    + "".join(f"  [{w}, {h}],\n" for w, h in sizes)
    + "];\n"
)
print(f"{SPRITE.relative_to(ROOT)}, {SIZES.relative_to(ROOT)}: {len(symbols)} glyphs")
