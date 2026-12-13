#!/usr/bin/env python3
# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)

# Scatters the 90 glyphs of the Devil's letter (1676, public domain; traced
# into art/devils-letter-glyphs.svg) over one field and writes it to
# public/glyphs.svg, the faint backdrop of the front page's first screen.
# The scatter is seeded, so a run gives the same field every time. Run it
# after changing the art; the field is committed, so the build needs no
# Python.
import math
import random
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "art" / "devils-letter-glyphs.svg"
OUT = ROOT / "public" / "glyphs.svg"

# Wider than tall: the page shows it with `cover`, so a phone sees the middle.
W, H = 1600, 1000

rng = random.Random(1676)
art = SRC.read_text()
glyphs = []
for m in re.finditer(r'<symbol id="(glyph-\d+)" viewBox="([-\d.]+) ([-\d.]+) ([\d.]+) ([\d.]+)">(.*?)</symbol>', art, re.S):
    _, vx, vy, w, h, body = m.groups()
    glyphs.append(
        dict(vx=float(vx), vy=float(vy), w=float(w), h=float(h), body=body.strip(), rot=rng.uniform(-28, 28), jit=rng.uniform(0.8, 1.2))
    )
assert len(glyphs) == 90, len(glyphs)

# Even spacing over the field, biggest first so they find room.
unit = math.sqrt(W * H / len(glyphs))
scale = unit / 330
placed = []
for g in sorted(glyphs, key=lambda g: -g["w"] * g["h"]):
    s = scale * g["jit"]
    r = max(g["w"], g["h"]) * s * 0.42
    m = r + 8
    best, best_gap = None, -1e9
    for _ in range(80):
        x, y = rng.uniform(m, W - m), rng.uniform(m, H - m)
        gap = min((math.hypot(x - q["x"], y - q["y"]) - q["r"] - r for q in placed), default=1e9)
        if gap > best_gap:
            best, best_gap = (x, y), gap
        if gap > unit * 0.12:
            break
    g.update(x=best[0], y=best[1], r=r, s=s)
    placed.append(g)

out = [
    f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}">',
    '<g fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round">',
]
for g in glyphs:
    cx, cy = g["vx"] + g["w"] / 2, g["vy"] + g["h"] / 2
    out.append(
        f'<g transform="translate({g["x"]:.1f} {g["y"]:.1f}) rotate({g["rot"]:.1f}) scale({g["s"]:.3f}) translate({-cx:.1f} {-cy:.1f})">{g["body"]}</g>'
    )
out += ["</g>", "</svg>", ""]
OUT.write_text("\n".join(out))
print(f"{OUT.relative_to(ROOT)}: {len(glyphs)} glyphs, {OUT.stat().st_size // 1024} KiB")
