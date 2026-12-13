// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

// The landing page's pictures: hand-drawn sketches, one per screen, telling
// one story with no words in them. You ask for a booking page for your
// studio (a little browser window with a calendar), it's built and runs on a
// server of yours, and from then on that server and that page come back on
// every screen. Strokes are drawn a little off (overshooting corners, bowed
// lines) and an SVG filter makes them wobble, so they look drawn by hand.
// Ink follows the theme (currentColor); the accent is only for what's yours.
// The parts of a sketch come in on scroll as .reveal groups (src/index.css).

import { createContext, useContext, type ReactNode } from "react";
import { cn } from "@/lib/utils";

/** The stagger of a screen's new parts, in order; whole classes, so Tailwind sees them. */
export const DELAY = ["delay-0", "delay-200", "delay-400", "delay-600", "delay-800", "delay-1000", "delay-1200"];

/** The sketch's id, for its filter and hatch patterns. */
const Ids = createContext("sk");
const useHatch = () => {
  const id = useContext(Ids);
  return { ink: `url(#${id}-hatch)`, mine: `url(#${id}-mine)` };
};

const r1 = (n: number) => Math.round(n * 10) / 10;

/** Jitter in [-1, 1) from a point, the same on the server and in every browser. */
function jit(a: number, b: number): number {
  let h = Math.imul(Math.round(a * 10), 73856093) ^ Math.imul(Math.round(b * 10), 19349663);
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  h ^= h >>> 16;
  return (h & 0xffff) / 0x8000 - 1;
}

/** A line as a hand draws it: a little bowed, running past its ends. */
function line(x1: number, y1: number, x2: number, y2: number): string {
  const dx = x2 - x1;
  const dy = y2 - y1;
  const len = Math.hypot(dx, dy) || 1;
  const ux = dx / len;
  const uy = dy / len;
  const over = Math.min(4, len * 0.04);
  const s = over * (0.3 + 0.7 * Math.abs(jit(x1, y1)));
  const e = over * (0.3 + 0.7 * Math.abs(jit(x2, y2)));
  const bow = jit(x1 + y2, y1 + x2) * Math.min(2.5, len * 0.02);
  const mx = (x1 + x2) / 2 - uy * bow;
  const my = (y1 + y2) / 2 + ux * bow;
  return `M${r1(x1 - ux * s)} ${r1(y1 - uy * s)}Q${r1(mx)} ${r1(my)} ${r1(x2 + ux * e)} ${r1(y2 + uy * e)}`;
}

/** A box of four such lines, crossing at the corners. */
const box = (x: number, y: number, w: number, h: number) =>
  line(x, y, x + w, y) + line(x + w, y, x + w, y + h) + line(x + w, y + h, x, y + h) + line(x, y + h, x, y);

/** An ellipse drawn in one go, a little more than once round. */
function ellipse(cx: number, cy: number, rx: number, ry: number): string {
  const start = jit(cx, cy) * Math.PI;
  const pts: [number, number][] = [];
  for (let i = 0; i < 12; i++) {
    const a = start + (i / 10) * 2 * Math.PI;
    const k = 1 + 0.04 * jit(cx + i, cy - i);
    pts.push([cx + Math.cos(a) * rx * k, cy + Math.sin(a) * ry * k]);
  }
  const mid = (i: number) => `${r1((pts[i]![0] + pts[i + 1]![0]) / 2)} ${r1((pts[i]![1] + pts[i + 1]![1]) / 2)}`;
  let d = `M${mid(0)}`;
  for (let i = 1; i < pts.length - 1; i++) d += `Q${r1(pts[i]![0])} ${r1(pts[i]![1])} ${mid(i)}`;
  return d;
}

/** A sketch: 400 by 300, its ink in the theme's foreground. */
function Sketch({ id, children }: { id: string; children: ReactNode }) {
  return (
    <svg viewBox="0 0 400 300" fill="none" className="h-auto w-full overflow-visible text-foreground">
      <defs>
        <filter id={`${id}-rough`} x="-10%" y="-10%" width="120%" height="120%">
          <feTurbulence type="fractalNoise" baseFrequency="0.035" numOctaves={2} seed={7} />
          <feDisplacementMap in="SourceGraphic" scale={2.5} />
        </filter>
        <pattern id={`${id}-hatch`} width={6} height={6} patternUnits="userSpaceOnUse" patternTransform="rotate(45)" className="text-muted-foreground">
          <line x1={0} y1={0} x2={0} y2={6} stroke="currentColor" strokeWidth={1} />
        </pattern>
        <pattern id={`${id}-mine`} width={6} height={6} patternUnits="userSpaceOnUse" patternTransform="rotate(45)" className="text-primary-text">
          <line x1={0} y1={0} x2={0} y2={6} stroke="currentColor" strokeWidth={1.2} />
        </pattern>
      </defs>
      <Ids.Provider value={id}>
        <g filter={`url(#${id}-rough)`} stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round">
          {children}
        </g>
      </Ids.Provider>
    </svg>
  );
}

/** One part of a sketch, coming in at its turn. */
const Part = ({ at, children }: { at: number; children: ReactNode }) => <g className={cn("reveal", DELAY[at])}>{children}</g>;

const Ground = ({ y }: { y: number }) => <path d={line(18, y, 382, y)} className="text-border-strong" />;

/** A server: a box of bays, each with a light and a slot; in the accent and hatched when it's yours. */
function Server({ x, y, w, h, bays = 3, mine = true, dashed = false }: { x: number; y: number; w: number; h: number; bays?: number; mine?: boolean; dashed?: boolean }) {
  const hatch = useHatch();
  const bay = h / bays;
  return (
    <g className={mine ? "text-primary-text" : "text-muted-foreground"} strokeDasharray={dashed ? "6 6" : undefined}>
      <rect x={x} y={y} width={w} height={h} stroke="none" className="fill-background" />
      {mine ? <rect x={x} y={y} width={w} height={h} stroke="none" fill={hatch.mine} opacity={0.35} /> : null}
      <path d={box(x, y, w, h)} />
      {Array.from({ length: bays }, (_, i) => {
        const cy = y + bay * i + bay / 2;
        return (
          <g key={i}>
            {i > 0 ? <path d={line(x, y + bay * i, x + w, y + bay * i)} strokeWidth={1.5} /> : null}
            <circle cx={x + 12} cy={cy} r={2.5} fill="currentColor" stroke="none" />
            <path d={line(x + w * 0.45, cy, x + w - 12, cy)} strokeWidth={1.5} />
          </g>
        );
      })}
    </g>
  );
}

/** The studio's booking page: a browser window with a week of slots, two of them booked. */
function App({ x, y, w, h, ghost = false }: { x: number; y: number; w: number; h: number; ghost?: boolean }) {
  const hatch = useHatch();
  if (ghost) return <path d={box(x, y, w, h)} strokeDasharray="6 6" className="text-muted-foreground" />;
  const bar = Math.min(14, h * 0.2);
  const gap = Math.max(3, w * 0.04);
  const gx = x + 8;
  const gy = y + bar + 7;
  const cw = (w - 16 - 3 * gap) / 4;
  const ch = (h - bar - 15 - gap) / 2;
  const booked = (r: number, c: number) => (r === 0 && c === 2) || (r === 1 && c === 0);
  return (
    <g>
      <rect x={x} y={y} width={w} height={h} stroke="none" className="fill-background" />
      <path d={box(x, y, w, h)} />
      <path d={line(x, y + bar, x + w, y + bar)} strokeWidth={1.5} />
      {[0, 1, 2].map((i) => (
        <circle key={i} cx={x + 7 + i * 6} cy={y + bar / 2} r={1.6} fill="currentColor" stroke="none" />
      ))}
      {[0, 1].map((r) =>
        [0, 1, 2, 3].map((c) => {
          const cx = gx + c * (cw + gap);
          const cy = gy + r * (ch + gap);
          return booked(r, c) ? (
            <g key={`${r}${c}`} className="text-primary-text">
              <rect x={cx} y={cy} width={cw} height={ch} stroke="none" fill={hatch.mine} />
              <path d={box(cx, cy, cw, ch)} strokeWidth={1.5} />
            </g>
          ) : (
            <path key={`${r}${c}`} d={box(cx, cy, cw, ch)} strokeWidth={1.2} className="text-muted-foreground" />
          );
        }),
      )}
    </g>
  );
}

/** You: a head and shoulders, the head's centre at (x, y), 46 tall below it. */
const Person = ({ x, y }: { x: number; y: number }) => (
  <g>
    <path d={ellipse(x, y, 11, 12)} />
    <path d={`M${x - 22} ${y + 46}Q${x - 23} ${y + 19} ${x} ${y + 18}Q${x + 23} ${y + 19} ${x + 22} ${y + 46}`} />
  </g>
);

/** A speech bubble with its tail pointing at (tx, ty). */
function Bubble({ cx, cy, rx, ry, tx, ty, children }: { cx: number; cy: number; rx: number; ry: number; tx: number; ty: number; children?: ReactNode }) {
  const a = Math.atan2((ty - cy) / ry, (tx - cx) / rx);
  const at = (d: number) => `${r1(cx + Math.cos(a + d) * rx)} ${r1(cy + Math.sin(a + d) * ry)}`;
  return (
    <g>
      <ellipse cx={cx} cy={cy} rx={rx} ry={ry} stroke="none" className="fill-background" />
      <path d={ellipse(cx, cy, rx, ry)} />
      <path d={`M${at(-0.2)}L${tx} ${ty}L${at(0.2)}`} />
      {children}
    </g>
  );
}

const CLOUD = "M18 58C4 58 0 44 10 38C4 26 18 16 28 22C32 6 56 2 64 16C76 8 92 18 88 32C100 36 98 58 84 58Z";

/** A cloud, 100 by 60 times s, at (x, y). */
function Cloud({ x, y, s, mine = false, dashed = false, hatched = false }: { x: number; y: number; s: number; mine?: boolean; dashed?: boolean; hatched?: boolean }) {
  const hatch = useHatch();
  return (
    <g transform={`translate(${x} ${y}) scale(${s})`} className={mine ? "text-primary-text" : "text-muted-foreground"}>
      <path d={CLOUD} stroke="none" className="fill-background" />
      {hatched ? <path d={CLOUD} stroke="none" fill={mine ? hatch.mine : hatch.ink} opacity={0.4} /> : null}
      <path d={CLOUD} vectorEffect="non-scaling-stroke" strokeDasharray={dashed ? "6 6" : undefined} />
    </g>
  );
}

/** A laptop w wide, its screen's top left at (x, y). */
function Laptop({ x, y, w, mine = true }: { x: number; y: number; w: number; mine?: boolean }) {
  const hatch = useHatch();
  const h = w * 0.62;
  return (
    <g className={mine ? "text-primary-text" : "text-muted-foreground"}>
      <rect x={x} y={y} width={w} height={h} stroke="none" className="fill-background" />
      {mine ? <rect x={x} y={y} width={w} height={h} stroke="none" fill={hatch.mine} opacity={0.35} /> : null}
      <path d={box(x, y, w, h)} />
      <path d={box(x + 6, y + 6, w - 12, h - 12)} strokeWidth={1.2} />
      <path d={line(x, y + h, x - 10, y + h + 9) + line(x - 10, y + h + 9, x + w + 10, y + h + 9) + line(x + w + 10, y + h + 9, x + w, y + h)} />
    </g>
  );
}

/** An arrow from (x1, y1) bending towards (cx, cy) to (x2, y2). */
function Arrow({ x1, y1, cx, cy, x2, y2, className = "text-primary-text" }: { x1: number; y1: number; cx: number; cy: number; x2: number; y2: number; className?: string }) {
  const a = Math.atan2(y2 - cy, x2 - cx);
  const head = (d: number) => `${r1(x2 - 11 * Math.cos(a + d))} ${r1(y2 - 11 * Math.sin(a + d))}`;
  return (
    <g className={className}>
      <path d={`M${x1} ${y1}Q${cx} ${cy} ${x2} ${y2}`} />
      <path d={`M${head(-0.5)}L${x2} ${y2}L${head(0.5)}`} />
    </g>
  );
}

/** Icons about 36 across, centred on (x, y). */
const At = ({ x, y, s = 1, className, children }: { x: number; y: number; s?: number; className?: string; children: ReactNode }) => (
  <g transform={`translate(${x} ${y})${s === 1 ? "" : ` scale(${s})`}`} className={className}>
    {children}
  </g>
);

const Sparkle = ({ x, y, s = 1 }: { x: number; y: number; s?: number }) => (
  <At x={x} y={y} s={s} className="text-primary-text">
    <path d="M0 -8L1.6 -1.6L8 0L1.6 1.6L0 8L-1.6 1.6L-8 0L-1.6 -1.6Z" strokeWidth={1.5} />
  </At>
);

const Check = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y} className="text-primary-text">
    <path d="M-5 0L-1.5 4L6 -5" />
  </At>
);

const Padlock = ({ x, y, open = false, s = 1 }: { x: number; y: number; open?: boolean; s?: number }) => (
  <At x={x} y={y} s={s}>
    <rect x={-11} y={-2} width={22} height={18} stroke="none" className="fill-background" />
    <path d={box(-11, -2, 22, 18)} />
    <path d={open ? "M-6 -2L-6 -12A6 6 0 0 1 6 -12L6 -9" : "M-6 -2L-6 -8A6 6 0 0 1 6 -8L6 -2"} />
    <circle cx={0} cy={6} r={1.8} fill="currentColor" stroke="none" />
  </At>
);

const Rocket = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y}>
    <path d="M0 -18C9 -10 8 6 5 11L-5 11C-8 6 -9 -10 0 -18Z" />
    <circle cx={0} cy={-4} r={3} />
    <path d="M-6 3L-12 13L-5 11M6 3L12 13L5 11M-3 15L0 20L3 15" strokeWidth={1.5} />
  </At>
);

const Database = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y}>
    <ellipse cx={0} cy={-12} rx={13} ry={4.5} />
    <path d="M-13 -12L-13 12A13 4.5 0 0 0 13 12L13 -12M-13 0A13 4.5 0 0 0 13 0" />
  </At>
);

const Globe = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y}>
    <circle cx={0} cy={0} r={15} />
    <ellipse cx={0} cy={0} rx={6} ry={15} strokeWidth={1.5} />
    <path d="M-15 0L15 0M-12 -8L12 -8M-12 8L12 8" strokeWidth={1.5} />
  </At>
);

const Mail = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y}>
    <path d={box(-16, -11, 32, 22)} />
    <path d="M-16 -11L0 3L16 -11" />
  </At>
);

const Key = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y}>
    <circle cx={-9} cy={0} r={7} />
    <path d="M-2 0L16 0M11 0L11 6M15 0L15 5" />
  </At>
);

const Pulse = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y}>
    <path d={box(-17, -13, 34, 26)} />
    <path d="M-12 1L-6 1L-3 -7L2 8L5 1L12 1" strokeWidth={1.5} />
  </At>
);

const Wrench = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y}>
    <path d="M14.9 -7.2A7 7 0 1 1 9.2 -12.9" />
    <path d="M3 -1L-12 14" strokeWidth={3.5} />
  </At>
);

/** A coin, crossed out: nothing to pay. */
const NoCoin = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y}>
    <circle cx={0} cy={0} r={14} />
    <circle cx={0} cy={0} r={8} strokeWidth={1.5} />
    <path d="M-15 15L15 -15" />
  </At>
);

const Flag = ({ x, y }: { x: number; y: number }) => {
  const hatch = useHatch();
  return (
    <At x={x} y={y} className="text-primary-text">
      <path d="M0 -40L28 -32L0 -24Z" stroke="none" fill={hatch.mine} />
      <path d="M0 -40L28 -32L0 -24" />
      <path d={line(0, 0, 0, -42)} />
    </At>
  );
};

/** A road barrier: where most agent harnesses stop. */
const Barrier = ({ x, y }: { x: number; y: number }) => (
  <At x={x} y={y} className="text-muted-foreground">
    <rect x={-26} y={-14} width={52} height={14} stroke="none" className="fill-background" />
    <path d={box(-26, -14, 52, 14)} />
    <path d="M-18 0L-10 -14M-6 0L2 -14M6 0L14 -14M18 0L24 -10" strokeWidth={1.5} />
    <path d="M-18 0L-18 30M18 0L18 30" />
  </At>
);

// The screens' sketches, in the page's order.

/** A drop of blood, its point up, its round bottom on (x, y). */
const Drop = ({ x, y, s = 1 }: { x: number; y: number; s?: number }) => (
  <At x={x} y={y} s={s} className="text-destructive">
    <path d="M0 -11C2 -6 4 -3 4 0A4 4 0 0 1 -4 0C-4 -3 -2 -6 0 -11Z" fill="currentColor" strokeWidth={1} />
  </At>
);

/** A hand coming up out of the ground at (x, y), leaning by tilt degrees. */
const ZombieHand = ({ x, y, tilt = 0 }: { x: number; y: number; tilt?: number }) => (
  <g transform={`translate(${x} ${y}) rotate(${tilt})`} className="text-muted-foreground">
    <path d="M-16 0Q0 -9 16 0" />
    <path d="M-5 -3L-6 -26Q-9 -34 -7 -40M5 -3L6 -26L7 -38" />
    <path d="M-7 -40L-11 -50M-3 -41L-4 -55M1 -41L2 -56M5 -39L8 -51M6 -29L13 -35" strokeWidth={1.8} />
  </g>
);

/** An umbrella over (cx, top), 144 wide; its canopy spattered and dripping. */
const Umbrella = ({ cx, top }: { cx: number; top: number }) => {
  const b = top + 46;
  const edge = [cx + 72, cx + 36, cx, cx - 36, cx - 72];
  const canopy =
    `M${cx - 72} ${b}Q${cx - 72} ${top + 2} ${cx} ${top}Q${cx + 72} ${top + 2} ${cx + 72} ${b}` +
    edge.slice(1).map((x) => `Q${x + 18} ${b - 10} ${x} ${b}`).join("");
  return (
    <g>
      <path d={canopy} stroke="none" className="fill-background" />
      <path d={canopy} />
      <path d={`M${cx} ${top}Q${cx - 22} ${top + 14} ${cx - 36} ${b}M${cx} ${top}Q${cx + 22} ${top + 14} ${cx + 36} ${b}M${cx} ${top}L${cx} ${b}`} strokeWidth={1.5} />
      <path d={`M${cx} ${top}L${cx} ${top - 9}`} />
      <path d={`M${cx} ${b}L${cx} ${top + 104}Q${cx} ${top + 116} ${cx - 9} ${top + 116}Q${cx - 18} ${top + 116} ${cx - 18} ${top + 107}`} />
    </g>
  );
};

/** What's left after: a prototype, or your page up in someone else's cloud, and it's raining blood out there. */
export const ProblemSketch = () => (
  <Sketch id="sk-problem">
    <Ground y={272} />
    <Cloud x={110} y={4} s={1.8} hatched />
    <App x={150} y={49} w={99} h={52} />
    <Part at={1}>
      {[
        [146, 128], [176, 140], [198, 124], [232, 136], [262, 126], [120, 158], [292, 162], [104, 210], [312, 222],
      ].map(([x, y]) => (
        <Drop key={`${x}-${y}`} x={x!} y={y!} s={0.8} />
      ))}
    </Part>
    <Part at={2}>
      <Umbrella cx={210} top={148} />
      <g className="text-destructive" fill="currentColor" stroke="none">
        <circle cx={192} cy={158} r={4} />
        <circle cx={200} cy={153} r={2} />
        <circle cx={236} cy={160} r={3} />
        <circle cx={226} cy={152} r={1.6} />
        <circle cx={256} cy={172} r={2.4} />
      </g>
    </Part>
    <Part at={3}>
      <path d={`M246 194L246 204M282 194L282 210M138 194L138 200`} strokeWidth={1.5} className="text-destructive" />
      <Drop x={246} y={212} s={0.7} />
      <Drop x={282} y={218} s={0.7} />
      <Person x={168} y={218} />
    </Part>
    <Part at={4}>
      <ZombieHand x={64} y={272} tilt={-8} />
      <ZombieHand x={338} y={272} tilt={10} />
    </Part>
  </Sketch>
);

/** What if it ran on yours: the page leaves their cloud for your server; you talk to it as before. */
export const TurnSketch = () => (
  <Sketch id="sk-turn">
    <Ground y={272} />
    <Part at={0}>
      <g opacity={0.7}>
        <Cloud x={20} y={60} s={1.4} dashed />
        <App x={60} y={97} w={66} h={36} ghost />
      </g>
    </Part>
    <Part at={1}>
      <Arrow x1={150} y1={86} cx={200} cy={20} x2={238} y2={100} />
    </Part>
    <Part at={2}>
      <Server x={258} y={176} w={100} h={94} />
      <App x={245} y={94} w={125} h={78} />
    </Part>
    <Part at={3}>
      <Person x={105} y={216} />
      <Bubble cx={162} cy={180} rx={27} ry={17} tx={122} ty={204}>
        {[152, 162, 172].map((x) => (
          <circle key={x} cx={x} cy={180} r={2} fill="currentColor" stroke="none" />
        ))}
      </Bubble>
    </Part>
  </Sketch>
);

/** Any machine: a laptop, a VPS, the company's rack and a cloud, all yours, on one network carrying your page. */
export const MachinesSketch = () => {
  const wires: [number, number, number, number][] = [
    [126, 98, 164, 129],
    [292, 99, 236, 129],
    [118, 192, 164, 171],
    [276, 210, 236, 171],
  ];
  return (
    <Sketch id="sk-machines">
      <Part at={0}>
        <Laptop x={30} y={35} w={90} />
      </Part>
      <Part at={1}>
        <Server x={290} y={40} w={85} h={56} bays={2} />
      </Part>
      <Part at={2}>
        <Server x={40} y={165} w={75} h={110} bays={4} />
      </Part>
      <Part at={3}>
        <Cloud x={265} y={185} s={1.15} mine hatched />
      </Part>
      <Part at={4}>
        <g className="text-primary-text">
          {wires.map(([a, b, c, d]) => (
            <path key={a} d={line(a, b, c, d)} strokeWidth={1.5} />
          ))}
          <path d={ellipse(200, 150, 52, 30)} strokeDasharray="5 6" />
        </g>
      </Part>
      <Part at={5}>
        <App x={176} y={134} w={48} h={32} />
        <g className="text-primary-text">
          {wires.map(([a, b, c, d]) => (
            <circle key={a} cx={(a + c) / 2} cy={(b + d) / 2} r={3} fill="currentColor" stroke="none" />
          ))}
        </g>
      </Part>
    </Sketch>
  );
};

/** We do the work: around your server, deploys, a database, DNS, mail, secrets and monitoring, each ticked off. */
export const WorkSketch = () => {
  const icons = [Rocket, Database, Globe, Mail, Key, Pulse];
  return (
    <Sketch id="sk-work">
      <Server x={160} y={105} w={80} h={95} />
      {icons.map((Icon, i) => {
        const a = (-90 + i * 60) * (Math.PI / 180);
        const dx = Math.cos(a) * 140;
        const dy = Math.sin(a) * 100;
        const x = r1(200 + dx);
        const y = r1(152 + dy);
        return (
          <Part key={i} at={i}>
            <path d={line(200 + dx * 0.53, 152 + dy * 0.53, 200 + dx * 0.77, 152 + dy * 0.77)} strokeDasharray="4 5" strokeWidth={1.5} className="text-border-strong" />
            <Icon x={x} y={y} />
            <Check x={x + 20} y={y - 16} />
          </Part>
        );
      })}
    </Sketch>
  );
};

/** It finishes the job: most harnesses stop at the barrier after the code; this one goes over it to your server, fixes and keeps it running. */
export const AgentSketch = () => (
  <Sketch id="sk-agent">
    <Ground y={247} />
    <g>
      <path d={box(25, 165, 60, 80)} />
      {[
        [33, 64],
        [41, 76],
        [41, 70],
        [33, 58],
        [41, 72],
      ].map(([x0, x1], i) => (
        <path key={i} d={line(x0!, 180 + i * 12, x1!, 180 + i * 12)} strokeWidth={1.5} className="text-muted-foreground" />
      ))}
    </g>
    <path d={line(92, 232, 132, 232)} strokeDasharray="4 6" className="text-muted-foreground" />
    <Barrier x={165} y={217} />
    <Part at={1}>
      <Arrow x1={90} y1={168} cx={170} cy={30} x2={252} y2={190} />
    </Part>
    <Part at={2}>
      <Server x={258} y={150} w={85} h={97} />
      <App x={248} y={72} w={105} h={74} />
    </Part>
    <Part at={3}>
      <Wrench x={372} y={205} />
    </Part>
    <Part at={4}>
      <circle cx={354} cy={72} r={12} stroke="none" className="fill-background" />
      <g className="text-primary-text">
        <path d={ellipse(354, 72, 12, 12)} />
      </g>
      <Check x={354} y={72} />
    </Part>
  </Sketch>
);

/** Move anytime: the page leaves one server for another, unlocked, and no license fee for any of them. */
export const FreedomSketch = () => (
  <Sketch id="sk-freedom">
    <Ground y={252} />
    <Part at={0}>
      <Server x={30} y={157} w={90} h={95} mine={false} dashed />
      <App x={25} y={88} w={100} h={62} ghost />
    </Part>
    <Part at={1}>
      <Arrow x1={80} y1={80} cx={200} cy={-6} x2={318} y2={80} />
      <Padlock x={200} y={140} s={1.3} open />
    </Part>
    <Part at={2}>
      <Server x={280} y={157} w={90} h={95} />
      <App x={275} y={88} w={100} h={62} />
    </Part>
    <Part at={3}>
      <NoCoin x={200} y={218} />
    </Part>
  </Sketch>
);

/** No servers: a cloud, a VPS or the laptop you have; one is picked and becomes your first server. */
export const StartSketch = () => (
  <Sketch id="sk-start">
    <Ground y={262} />
    <Part at={0}>
      <Cloud x={25} y={35} s={0.9} />
      <Server x={165} y={35} w={70} h={52} bays={2} mine={false} />
      <Laptop x={297} y={38} w={76} mine={false} />
    </Part>
    <Part at={1}>
      <path d={ellipse(200, 61, 56, 42)} className="text-primary-text" />
    </Part>
    <Part at={2}>
      <Arrow x1={200} y1={112} cx={207} cy={132} x2={200} y2={150} />
    </Part>
    <Part at={3}>
      <Server x={150} y={162} w={100} h={100} />
      <Sparkle x={128} y={176} />
      <Sparkle x={274} y={196} />
      <Sparkle x={266} y={156} s={0.7} />
    </Part>
  </Sketch>
);

/** Your call: your server with your page on it and your flag on top, and you beside it. */
export const CloseSketch = () => (
  <Sketch id="sk-close">
    <Ground y={262} />
    <Server x={130} y={150} w={110} h={112} />
    <App x={108} y={64} w={115} h={80} />
    <Part at={1}>
      <Flag x={234} y={150} />
    </Part>
    <Part at={2}>
      <Person x={322} y={214} />
    </Part>
    <Part at={3}>
      <Sparkle x={90} y={78} />
      <Sparkle x={292} y={112} s={0.8} />
    </Part>
  </Sketch>
);
