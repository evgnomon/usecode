// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

// The glyphs of the Devil's letter (1676), scattered faint behind the front
// page's first screen. They smoulder at random, burn where the pointer
// passes, a click on the page's background sends a ring of light out and
// stirs them in one of four patterns for a while, and a double-click lights
// them all. The field fades as the page scrolls and is gone once the second
// screen is in view. The look is .glyph-field in src/index.css; the glyphs
// are public/glyphs.svg, from scripts/glyphs.py.

import { useEffect, useRef } from "react";
import { GLYPH_SIZES, GLYPH_SPRITE } from "@/lib/glyphs";

const SVG = "http://www.w3.org/2000/svg";
/** Each glyph comes this many times, turned and sized a little differently. */
const COPIES = 8;
/** What a click or double-click on these starts nothing for. */
const INTERACTIVE = "a, button, input, textarea, select, summary, label, details, [role=button], [contenteditable]";

type Glyph = { el: SVGGElement; w: number; h: number; rot: number; jit: number; x: number; y: number; r: number; t?: number };
type Point = { x: number; y: number };
type Pattern = { next: () => Glyph[]; gap: () => number };

const rnd = (a: number, b: number) => a + Math.random() * (b - a);
const pick = <T,>(a: readonly T[]) => a[Math.floor(Math.random() * a.length)]!;
const dist = (a: Point, b: Point) => Math.hypot(a.x - b.x, a.y - b.y);

export function GlyphField() {
  const ref = useRef<SVGSVGElement>(null);

  useEffect(() => {
    const svg = ref.current;
    const layer = svg?.querySelector<SVGGElement>("g.glyph-layer");
    if (!svg || !layer) return;
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const timers = new Set<number>();
    const later = (fn: () => void, ms: number) => {
      const t = window.setTimeout(() => {
        timers.delete(t);
        fn();
      }, ms);
      timers.add(t);
      return t;
    };

    const glyphs: Glyph[] = [];
    for (let c = 0; c < COPIES; c++)
      GLYPH_SIZES.forEach(([w, h], i) => {
        const el = document.createElementNS(SVG, "g");
        el.setAttribute("class", "glyph");
        const use = document.createElementNS(SVG, "use");
        use.setAttribute("href", `${GLYPH_SPRITE}#glyph-${String(i + 1).padStart(2, "0")}`);
        use.setAttribute("width", String(w));
        use.setAttribute("height", String(h));
        use.setAttribute("x", String(-w / 2));
        use.setAttribute("y", String(-h / 2));
        el.append(use);
        glyphs.push({ el, w, h, rot: rnd(-28, 28), jit: rnd(0.8, 1.2), x: 0, y: 0, r: 0 });
      });
    layer.replaceChildren(...glyphs.map((g) => g.el));

    // U: the usual spacing between glyphs. R: the pointer's and a click's
    // reach, which stays the same however dense the glyphs are.
    let U = 0;
    let R = 0;
    const scatter = () => {
      const W = innerWidth;
      const H = innerHeight;
      svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
      U = Math.sqrt((W * H) / glyphs.length);
      R = Math.sqrt((W * H) / (GLYPH_SIZES.length * 4));
      const scale = Math.sqrt((W * H) / GLYPH_SIZES.length) / 330 / 4;
      const placed: Glyph[] = [];
      // Biggest first, so they find room.
      for (const g of [...glyphs].sort((a, b) => b.w * b.h - a.w * a.h)) {
        const s = scale * g.jit;
        const r = Math.max(g.w, g.h) * s * 0.42;
        const m = r + 4;
        let best: Point = { x: W / 2, y: H / 2 };
        let bestGap = -Infinity;
        for (let t = 0; t < 40; t++) {
          const p = { x: rnd(m, W - m), y: rnd(m, H - m) };
          let gap = Infinity;
          for (const q of placed) gap = Math.min(gap, dist(p, q) - q.r - r);
          if (gap > bestGap) [best, bestGap] = [p, gap];
          if (gap > U * 0.12) break;
        }
        Object.assign(g, best, { r });
        placed.push(g);
        g.el.setAttribute("transform", `translate(${g.x.toFixed(1)} ${g.y.toFixed(1)}) rotate(${g.rot.toFixed(1)}) scale(${s.toFixed(4)})`);
      }
    };
    scatter();

    // Fading out with the first screen; nothing burns once it's gone.
    let visible = 1;
    const fade = () => {
      const first = document.querySelector<HTMLElement>("[data-screen]");
      visible = Math.max(0, 1 - scrollY / (first?.offsetHeight || innerHeight));
      svg.style.opacity = String(visible);
    };
    fade();

    let frame = 0;
    let resized = 0;
    const onScroll = () => {
      frame ||= requestAnimationFrame(() => {
        frame = 0;
        fade();
      });
    };
    const onResize = () => {
      clearTimeout(resized);
      resized = window.setTimeout(() => {
        scatter();
        fade();
      }, 200);
    };
    addEventListener("scroll", onScroll, { passive: true });
    addEventListener("resize", onResize);
    const stop = () => {
      cancelAnimationFrame(frame);
      clearTimeout(resized);
      removeEventListener("scroll", onScroll);
      removeEventListener("resize", onResize);
    };
    if (still) return stop;

    const ignite = (g: Glyph, ms: number) => {
      if (g.t) {
        clearTimeout(g.t);
        timers.delete(g.t);
      } else {
        g.el.classList.add("lit", "flicker");
        later(() => g.el.classList.remove("flicker"), 350);
      }
      g.t = later(() => {
        g.t = undefined;
        g.el.classList.remove("lit");
      }, ms);
    };

    // The background smoulder, and the patterns a click switches it to.
    const idle: Pattern = { next: () => [pick(glyphs), pick(glyphs), pick(glyphs), pick(glyphs)], gap: () => rnd(150, 700) };
    const patterns: ((c: Point) => Pattern)[] = [
      // Haunt: the glyphs near the click keep stirring.
      (c) => {
        const near = [...glyphs].sort((a, b) => dist(a, c) - dist(b, c)).slice(0, 36);
        return { next: () => [pick(near)], gap: () => rnd(80, 260) };
      },
      // Tide: a band through the click, swept left to right and back.
      (c) => {
        const row = glyphs.filter((g) => Math.abs(g.y - c.y) < U * 0.9).sort((a, b) => a.x - b.x);
        let k = 0;
        let d = 1;
        return {
          next() {
            const g = row[k];
            k += d;
            if (k >= row.length || k < 0) {
              d = -d;
              k += 2 * d;
            }
            return g ? [g] : [];
          },
          gap: () => 70,
        };
      },
      // Echo: each glyph answered from the point mirrored through the click.
      (c) => ({
        next() {
          const a = pick(glyphs);
          const t = { x: 2 * c.x - a.x, y: 2 * c.y - a.y };
          return [a, glyphs.reduce((p, g) => (dist(g, t) < dist(p, t) ? g : p))];
        },
        gap: () => rnd(200, 450),
      }),
      // Spiral: from far away, closing in on the click.
      (c) => {
        const byDist = [...glyphs].sort((a, b) => dist(b, c) - dist(a, c));
        let k = 0;
        return { next: () => [byDist[k++ % byDist.length]!], gap: () => 12 };
      },
    ];
    let pattern = idle;
    let mode = 0;
    let revert = 0;
    const loop = () => {
      if (visible > 0.02 && !document.hidden) for (const g of pattern.next()) ignite(g, rnd(800, 2600));
      later(loop, pattern.gap());
    };
    loop();

    // The pointer burns what it passes: close ones longer, the edge in sparks.
    let moved = 0;
    let at: Point = { x: 0, y: 0 };
    const onMove = (e: PointerEvent) => {
      if (e.pointerType !== "mouse" || visible <= 0.02) return;
      at = { x: e.clientX, y: e.clientY };
      moved ||= requestAnimationFrame(() => {
        moved = 0;
        const reach = R * 1.8;
        for (const g of glyphs) {
          const d = dist(g, at);
          if (d < reach * 0.45) ignite(g, rnd(900, 1500));
          else if (d < reach && Math.random() < 0.08) ignite(g, rnd(250, 600));
        }
      });
    };

    const onBackground = (e: MouseEvent) =>
      visible > 0.02 && !(e.target instanceof Element && e.target.closest(INTERACTIVE)) && !getSelection()?.toString();

    // A click on the background: a ring of light spreading from it, then a pattern for a while.
    const onDown = (e: PointerEvent) => {
      if (e.button !== 0 || !onBackground(e)) return;
      const c = { x: e.clientX, y: e.clientY };
      const reach = R * 5;
      const speed = reach / 450;
      for (const g of glyphs) {
        const d = dist(g, c);
        if (d < reach) later(() => ignite(g, d < R * 1.6 ? 2600 : 900), d / speed);
      }
      pattern = patterns[mode++ % patterns.length]!(c);
      clearTimeout(revert);
      timers.delete(revert);
      revert = later(() => (pattern = idle), 9000);
    };

    // A double-click: the whole letter burns, spreading from the point.
    const onDouble = (e: MouseEvent) => {
      if (!onBackground(e)) return;
      const c = { x: e.clientX, y: e.clientY };
      for (const g of glyphs) later(() => ignite(g, 2400), dist(g, c) * 1.4);
    };

    addEventListener("pointermove", onMove, { passive: true });
    addEventListener("pointerdown", onDown);
    addEventListener("dblclick", onDouble);
    return () => {
      stop();
      cancelAnimationFrame(moved);
      timers.forEach(clearTimeout);
      removeEventListener("pointermove", onMove);
      removeEventListener("pointerdown", onDown);
      removeEventListener("dblclick", onDouble);
    };
  }, []);

  return (
    <svg ref={ref} aria-hidden="true" className="glyph-field pointer-events-none fixed inset-0 -z-10 size-full overflow-visible">
      <defs>
        <filter id="glyph-burn" x="-150%" y="-150%" width="400%" height="400%">
          <feGaussianBlur in="SourceAlpha" stdDeviation="64" result="b1" />
          <feFlood className="glyph-halo" />
          <feComposite in2="b1" operator="in" result="g1" />
          <feGaussianBlur in="SourceAlpha" stdDeviation="16" result="b2" />
          <feFlood className="glyph-glow" />
          <feComposite in2="b2" operator="in" result="g2" />
          <feMerge>
            <feMergeNode in="g1" />
            <feMergeNode in="g2" />
            <feMergeNode in="SourceGraphic" />
          </feMerge>
        </filter>
      </defs>
      <g className="glyph-layer" />
    </svg>
  );
}
