<!--
License-Identifier: HGL
Copyright (C) The Usecode Authors (see AUTHORS)
-->

# Art

`devils-letter-glyphs.svg` holds the 90 glyphs of the "Devil's letter", the
page Sister Maria Crocifissa della Concezione wrote at Palma di Montechiaro
in 1676, as SVG `<symbol>`s (`glyph-01` … `glyph-90`). They were traced from
a public-domain scan of the letter: each one is a single line through the
middle of the pen stroke, coloured by `currentColor`.

`scripts/glyphs.py` scatters them into `public/glyphs.svg`, the faint
backdrop of the front page's first screen. Run it after changing the glyphs.

`usecode.svg` is usecode's icon, as it was drawn. `scripts/icons.sh` makes
everything else from it: `public/icon.svg` (squared and slimmed), the PNGs,
and the copies the usecode.dev site serves. Its colours are the accent
everywhere: amber `#dc9723`, a deeper `#a97218`, cream `#f5eee1` and the
near-black ink. The deeper amber (`#b0791c` fills, `#845b15` text) is what
light backgrounds get, so text keeps its contrast.
