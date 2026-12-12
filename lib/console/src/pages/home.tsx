// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

// The landing page, a scroll-through presentation: one screen per idea, each
// adding one thing. The machine is the hero: an outlined box, your server,
// that keeps coming back, and later more of them on one network. The one
// accent colour (primary) is only for what's yours: your machines' names,
// your live URL and "On servers you own."

import { useEffect, useRef, type ReactNode } from "react";
import { ChevronDown } from "lucide-react";
import { Button } from "@/components/ui/button";
import { KeyLegend } from "@/components/kbd";
import { Section } from "@/components/layout";
import { FAQS, STORY } from "@/content";
import { useMe } from "@/lib/api";
import { Link } from "@/lib/router";
import { cn } from "@/lib/utils";

/** The stagger of a screen's new parts, in order; whole classes, so Tailwind sees them. */
const DELAY = ["delay-0", "delay-200", "delay-400", "delay-600", "delay-800", "delay-1000", "delay-1200"];

/**
 * Marks a screen pending until it scrolls into view, so its .reveal parts
 * come in then (src/index.css). A screen already in view, reduced motion and
 * no JavaScript all leave everything showing.
 */
function useReveal<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el || !("IntersectionObserver" in window) || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const box = el.getBoundingClientRect();
    if (box.top < innerHeight * 0.75 && box.bottom > 0) return;
    el.dataset.reveal = "pending";
    const seen = new IntersectionObserver(
      ([entry]) => {
        if (!entry?.isIntersecting) return;
        el.dataset.reveal = "shown";
        seen.disconnect();
      },
      { rootMargin: "0px 0px -25% 0px" },
    );
    seen.observe(el);
    return () => seen.disconnect();
  }, []);
  return ref;
}

/** One screen: the words on one side, what they show on the other. */
function Screen({ head, children, visual }: { head: ReactNode; children?: ReactNode; visual?: ReactNode }) {
  const ref = useReveal<HTMLElement>();
  return (
    <section ref={ref} className="flex items-center py-16 md:min-h-[calc(100svh-2.25rem)] md:py-20">
      <div className={cn("wrap grid items-center gap-10 md:gap-16", visual && "md:grid-cols-2")}>
        <div>
          {head}
          {children}
        </div>
        {visual}
      </div>
    </section>
  );
}

const H2 = ({ children }: { children: ReactNode }) => (
  <h2 className="max-w-[18ch] text-[clamp(26px,4vw,40px)] leading-[1.15] font-semibold tracking-[-0.02em]">{children}</h2>
);

const Body = ({ children }: { children: ReactNode }) => (
  <p className="mt-5 max-w-[46ch] text-base text-muted-foreground sm:text-lg">{children}</p>
);

/**
 * A machine: an outlined box with its name on the top edge, in the accent
 * when it's yours. `dashed` for one that's on its way, or on its way out.
 */
function Machine({
  name,
  mine = true,
  dashed = false,
  className,
  children,
}: {
  name: string;
  mine?: boolean;
  dashed?: boolean;
  className?: string;
  children?: ReactNode;
}) {
  return (
    <div
      className={cn(
        "relative border border-border-strong bg-background px-4 pt-5 pb-4 font-mono text-xs leading-relaxed sm:text-[13px]",
        dashed && "border-dashed",
        className,
      )}
    >
      <span aria-hidden="true" className={cn("absolute -top-2.5 left-3 bg-background px-1.5", mine ? "text-primary" : "text-muted-foreground")}>
        {name}
      </span>
      {children}
    </div>
  );
}

/** Where a screen's machines go: under the words on phones, beside them on wider screens. */
const Stage = ({ hidden = true, className, children }: { hidden?: boolean; className?: string; children: ReactNode }) => (
  <div aria-hidden={hidden || undefined} className={cn("w-full max-w-md md:justify-self-end", className)}>
    {children}
  </div>
);

/** A shell prompt with the cursor waiting, still. */
const Prompt = () => (
  <p className="text-muted-foreground">
    $ <span className="inline-block w-[1ch] translate-y-[2px] bg-muted-foreground/60">&nbsp;</span>
  </p>
);

/** One line of work in a machine, coming in at its turn. */
const Line = ({ at, className, children }: { at: number; className?: string; children: ReactNode }) => (
  <p className={cn("reveal", DELAY[at], className)}>{children}</p>
);

/** A thin line between machines: across beside each other, down when stacked. */
const Wire = ({ at, down = false, className }: { at: number; down?: boolean; className?: string }) => (
  <span className={cn("reveal block bg-border-strong", DELAY[at], down ? "mx-auto h-6 w-px" : "h-px w-full self-center", className)} />
);

function Cta() {
  const { me } = useMe();
  return (
    <Button asChild aria-keyshortcuts={me?.user ? "a" : "s"}>
      <Link href={me?.user ? "/account" : "/signup"}>
        {me?.user ? "Go to your account" : "Get started free"}
        <KeyLegend k={me?.user ? "a" : "s"} />
      </Link>
    </Button>
  );
}

function Hero() {
  const { hero } = STORY;
  return (
    <Screen
      head={
        <h1 className="text-[clamp(30px,5.4vw,52px)] leading-[1.1] font-semibold tracking-[-0.02em]">
          {hero.title} <span className="block text-primary">{hero.owned}</span>
        </h1>
      }
      visual={
        <Stage>
          <Machine name="you@your-server" className="min-h-56">
            <Prompt />
          </Machine>
        </Stage>
      }
    >
      <Body>{hero.sub}</Body>
      <div className="mt-8 flex flex-wrap gap-3">
        <Cta />
        <Button asChild variant="outline" aria-keyshortcuts="p">
          <Link href="/pricing">
            See pricing
            <KeyLegend k="p" />
          </Link>
        </Button>
      </div>
    </Screen>
  );
}

function Problem() {
  const rows: [string, string][] = [
    ["prices", "theirs"],
    ["rules", "theirs"],
    ["off switch", "theirs"],
  ];
  return (
    <Screen
      head={<H2>{STORY.problem.title}</H2>}
      visual={
        <Stage>
          <Machine name="them@their-cloud" mine={false} className="grid grid-cols-[auto_1fr] gap-x-8 gap-y-1 text-muted-foreground">
            <span>your-app</span>
            <span>running</span>
            {rows.map(([what, whose], i) => (
              <Line key={what} at={i + 1} className="col-span-2 grid grid-cols-subgrid">
                <span>{what}</span>
                <span className="text-foreground">{whose}</span>
              </Line>
            ))}
          </Machine>
        </Stage>
      }
    >
      <Body>{STORY.problem.body}</Body>
    </Screen>
  );
}

function Turn() {
  const { turn } = STORY;
  return (
    <Screen
      head={<H2>{turn.title}</H2>}
      visual={
        // The demo reads as text; only the box's name is decoration.
        <Stage hidden={false}>
          <Machine name="you@your-server" className="space-y-1">
            <Line at={0} className="mb-3 text-foreground">
              <span aria-hidden="true" className="text-muted-foreground">
                &gt;{" "}
              </span>
              {turn.prompt}
            </Line>
            {turn.lines.map((l, i) => (
              <Line key={l} at={i + 1} className="text-muted-foreground">
                {l}
              </Line>
            ))}
            <Line at={turn.lines.length + 1} className="text-muted-foreground">
              live at <span className="text-primary">{turn.live}</span>
            </Line>
          </Machine>
        </Stage>
      }
    >
      <Body>{turn.body}</Body>
    </Screen>
  );
}

/** Four machines of yours on one private network, in a ring; stacked on phones. */
function Machines() {
  const nodes = [
    { name: "you@laptop", at: "md:col-start-1 md:row-start-1" },
    { name: "you@vps", at: "md:col-start-3 md:row-start-1" },
    { name: "you@company", at: "md:col-start-1 md:row-start-3" },
    { name: "you@cloud", at: "md:col-start-3 md:row-start-3" },
  ];
  return (
    <Screen
      head={<H2>{STORY.machines.title}</H2>}
      visual={
        <Stage className="grid md:grid-cols-[1fr_2.5rem_1fr] md:grid-rows-[auto_2.5rem_auto]">
          {nodes.map((n, i) => (
            <div key={n.name} className="contents">
              {i > 0 ? <Wire at={i} down className="md:hidden" /> : null}
              <div className={cn("reveal", DELAY[i], n.at)}>
                <Machine name={n.name} className="text-muted-foreground">
                  10.8.0.{i + 1}
                </Machine>
              </div>
            </div>
          ))}
          <Wire at={4} className="max-md:hidden md:col-start-2 md:row-start-1" />
          <Wire at={4} className="max-md:hidden md:col-start-2 md:row-start-3" />
          <Wire at={5} down className="h-full max-md:hidden md:col-start-1 md:row-start-2" />
          <Wire at={5} down className="h-full max-md:hidden md:col-start-3 md:row-start-2" />
          <span className={cn("reveal self-center text-center font-mono text-[11px] text-muted-foreground max-md:hidden md:col-start-2 md:row-start-2", DELAY[6])}>
            mesh
          </span>
        </Stage>
      }
    >
      <Body>{STORY.machines.body}</Body>
    </Screen>
  );
}

function Work() {
  const done = ["deploys", "databases", "dns", "mail", "secrets", "monitoring"];
  return (
    <Screen
      head={<H2>{STORY.work.title}</H2>}
      visual={
        <Stage>
          <Machine name="you@your-server" className="grid grid-cols-2 gap-x-6 gap-y-1">
            {done.map((d, i) => (
              <Line key={d} at={i}>
                <span className="text-muted-foreground">✓</span> {d}
              </Line>
            ))}
          </Machine>
        </Stage>
      }
    >
      <Body>{STORY.work.body}</Body>
    </Screen>
  );
}

function Agent() {
  const after = ["deployed", "database connected", "a failing job fixed"];
  return (
    <Screen
      head={<H2>{STORY.agent.title}</H2>}
      visual={
        <Stage>
          <Machine name="you@your-server" className="space-y-1">
            <p>
              <span className="text-muted-foreground">✓</span> code written
            </p>
            <p className="flex items-center gap-2 py-1 text-[11px] text-muted-foreground">
              <span className="h-px flex-1 border-t border-dashed border-border-strong" />
              most agents stop here
              <span className="h-px flex-1 border-t border-dashed border-border-strong" />
            </p>
            {after.map((a, i) => (
              <Line key={a} at={i + 1}>
                <span className="text-muted-foreground">✓</span> {a}
              </Line>
            ))}
            <Line at={after.length + 1}>
              <span className="text-muted-foreground">●</span> running
            </Line>
          </Machine>
        </Stage>
      }
    >
      <Body>{STORY.agent.body}</Body>
    </Screen>
  );
}

function Freedom() {
  const stuff = ["app", "data", "config"];
  return (
    <Screen
      head={<H2>{STORY.freedom.title}</H2>}
      visual={
        <Stage className="grid items-center md:grid-cols-[1fr_2.5rem_1fr]">
          <Machine name="you@cloud-a" dashed className="text-muted-foreground">
            {stuff.map((s) => (
              <p key={s}>{s}</p>
            ))}
          </Machine>
          <Wire at={0} down className="md:hidden" />
          <Wire at={0} className="max-md:hidden" />
          <div className={cn("reveal", DELAY[1])}>
            <Machine name="you@cloud-b">
              {stuff.map((s) => (
                <p key={s}>{s}</p>
              ))}
            </Machine>
          </div>
          <Line at={2} className="mt-4 font-mono text-xs text-muted-foreground md:col-span-3 md:text-right">
            0 rebuilt · $0 per server
          </Line>
        </Stage>
      }
    >
      <Body>{STORY.freedom.body}</Body>
    </Screen>
  );
}

function Start() {
  return (
    <Screen
      head={<H2>{STORY.start.title}</H2>}
      visual={
        <Stage>
          <Machine name="you@your-first-server" dashed className="space-y-1 text-muted-foreground">
            <p>pick a provider, or bring a machine</p>
            <Line at={1}>setting up…</Line>
            <Line at={2} className="text-foreground">
              ready
            </Line>
          </Machine>
        </Stage>
      }
    >
      <Body>{STORY.start.body}</Body>
    </Screen>
  );
}

function How() {
  const { how } = STORY;
  return (
    <Screen head={<h2 className="text-sm font-medium text-muted-foreground">{how.eyebrow}</h2>}>
      <ol className="mt-8 grid gap-6 md:grid-cols-3 md:gap-10">
        {how.steps.map((s, i) => (
          <li key={s} className={cn("reveal", DELAY[i])}>
            <span className="mb-4 inline-grid size-7 place-items-center border border-border-strong font-mono text-xs text-muted-foreground">
              {i + 1}
            </span>
            <p className="max-w-[22ch] text-[clamp(20px,2.6vw,26px)] leading-[1.25] font-semibold tracking-[-0.01em]">{s}</p>
          </li>
        ))}
      </ol>
    </Screen>
  );
}

function Close() {
  return (
    <Screen
      head={<H2>{STORY.close.title}</H2>}
      visual={
        <Stage>
          <Machine name="you@your-server" className="min-h-56 space-y-1">
            <p className="text-muted-foreground">
              <span className="text-primary">{STORY.turn.live}</span> live
            </p>
            <Prompt />
          </Machine>
        </Stage>
      }
    >
      <div className="mt-8">
        <Cta />
      </div>
    </Screen>
  );
}

export function Faqs() {
  return (
    <Section>
      <div className="wrap max-w-[680px]">
        <h2 className="mb-3 text-base">Questions</h2>
        {/* <details> rather than an accordion, so the answers are in the page's HTML for anything reading it. */}
        {FAQS.map((f) => (
          <details key={f.q} className="group border-b">
            <summary className="flex cursor-pointer list-none items-start justify-between gap-4 py-4 text-sm font-medium outline-none hover:underline focus-visible:ring-[3px] focus-visible:ring-ring/50 [&::-webkit-details-marker]:hidden">
              {f.q}
              <ChevronDown className="pointer-events-none size-4 shrink-0 translate-y-0.5 text-muted-foreground transition-transform duration-200 group-open:rotate-180" />
            </summary>
            <p className="pb-4 text-sm text-muted-foreground">{f.a}</p>
          </details>
        ))}
      </div>
    </Section>
  );
}

export function Home() {
  return (
    <>
      <Hero />
      <Problem />
      <Turn />
      <Machines />
      <Work />
      <Agent />
      <Freedom />
      <Start />
      <How />
      <Close />
      <Faqs />
    </>
  );
}
