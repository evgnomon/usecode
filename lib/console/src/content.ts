// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

// The site's copy, as plain data, so the views stay about layout.

export const REPO_URL = "https://github.com/evgnomon/usecode";
/** The source's home, where it's worked on: the hero's "Modify the code" goes here. */
export const FORGE_URL = "https://git.usecode.dev/usecode/usecode";
export const CONTACT = "mailto:hg@evgnomon.org";

// What the hosted plan costs; the Stripe price behind it is STRIPE_PRICE_ID.
export const HOSTED_PRICE = {
  amount: "$10",
  period: "per user a month",
};

// The line the paid plans are sold on.
export const PROMISE = "We make sure it doesn't break.";

export const PLANS = {
  individual: {
    name: "Individual",
    price: "Free",
    note: "All of usecode, on your own nodes, run by you and your agents.",
    points: [
      "Every feature, freely distributed.",
      "Unlimited nodes, edge or Kubernetes.",
      "A private WireGuard mesh between your nodes.",
      "API access for your agents.",
    ],
  },
  hosted: {
    name: "Hosted",
    price: HOSTED_PRICE.amount,
    note: "The same usecode, with the heavy parts run by us, outside your cluster.",
    points: [
      "Monitoring and alerts, watched from outside your nodes.",
      "An audit log of what changed, kept where no one can rewrite it.",
      "Backups stored off your nodes.",
      "Upgrades and uptime of what we host are on us.",
    ],
  },
  enterprise: {
    name: "Enterprise",
    price: "Let's talk",
    note: PROMISE,
    points: [
      "Everything in Hosted.",
      "We review what your agents plan to change in production.",
      "We keep it working through upgrades and changes upstream.",
      "Someone who knows your setup answers when it breaks.",
      "A contract, invoicing and terms that fit your company.",
    ],
  },
};

/**
 * The landing page, one screen per idea: ownership first, then the magic.
 * The screens' visuals (src/pages/home.tsx) are drawn around this copy.
 */
export const STORY = {
  hero: {
    title: "You write the prompt.",
    owned: "You own everything after it.",
    sub:
      "The code, the servers it runs on, and the agent and platform that build " +
      "it, all free software. Nothing on your servers runs on code you can't " +
      "change. No lock-in, no license fees.",
  },
  problem: {
    title: "AI builds it, Sure! But you lose it without protection!",
    body:
      "Most AI tools that build your app leave you with a prototype, not a " +
      "product. The ones that put it live run it on someone else's cloud. It's " +
      "yours to use, not yours to keep. They don't even need to flip a switch " +
      "to send you back past the stone age. Keeping it to themselves is enough.",
  },
  turn: {
    title: "What if it ran on yours?",
    body:
      "Same experience: you talk, it gets built and goes live. But it lives on " +
      "machines you control, in a code base you own, with tools that are freely " +
      "modifiable. No single point of failure.",
  },
  machines: {
    title: "Any machine. Yours.",
    body:
      "Your laptop. A $5 VPS. Your company's hardware. Any cloud. Mix them " +
      "however you like, and they all join one private network.",
  },
  work: {
    title: "You own the servers and the code. We do the work.",
    body:
      "We help you connect them, then set up deploys, databases, DNS, mail, " +
      "secrets and monitoring on every one. No DevOps required. The end goal: " +
      "turn off anything that isn't yours.",
  },
  agent: {
    title: "It knows your servers, so it finishes the job.",
    body:
      "Most agent harnesses write code and stop there. This one sets up your " +
      "machines, so it can also deploy, connect, fix and keep things running. It " +
      "handles everything. You own everything.",
  },
  freedom: {
    title: "Move anytime. No license fees, however many servers.",
    body:
      "Switch clouds, add machines, bring your own harness. Nothing is rebuilt, " +
      "and nothing locks you in. The machines are yours to buy or rent; the " +
      "software on them is free under HGL.",
  },
  start: {
    title: "No servers? We'll help you get one.",
    body:
      "Pick a provider, or use a machine you already have. In a few minutes " +
      "it's yours, set up and ready.",
  },
  how: {
    eyebrow: "Ownership first. Then the magic.",
    steps: [
      "Create a free account.",
      "Bring a server, and we'll help you set it up.",
      "Say what you want, in the harness that comes with it or your own.",
    ],
  },
  close: {
    title: "Your code. Your servers. Your call.",
  },
  hglz: "Part of HGL/z — open AI owned by everyone →",
};

const BLOG = "https://evgnomon.org/posts";

/**
 * /why: why "Use Code and/or Make AGI.": where AI stands now, where it goes,
 * who may own it, and the principles HGL/z is built on. From the blog at
 * evgnomon.org, linked in `reading`.
 */
export const AGI = {
  tagline: "Use Code and/or Make AGI.",
  intro: [
    "usecode is part of HGL/z: one platform as code, under HGL, that every " +
      "contribution merges back into. HGL/z is the AGI we can all build, and " +
      "own together.",
    "Start with a coding agent that comes with everything real software needs: " +
      "build, test, deploy, hosting, scaling and free license, already wired in. Nothing to install. " +
      "Open a browser, say what you want, and get an app that’s live today and ready for whatever comes next.",
  ],
  // Highlighted under the intro, a link to the code.
  openSource: "Freely distributed.",
  meaning: {
    q: "What does “Use Code and/or Make AGI” mean?",
    a:
      "HGL/z is AGI: one platform as code that observes, decides and acts, " +
      "built by everyone who uses it, in one branch everything merges back " +
      "into. usecode is the part you can use today, and every tool you or " +
      "your agents add makes it more capable for everyone.",
  },
  kicker: "Why we make AGI.",
  title: "AGI is coming either way. What matters is whose it is.",
  now: {
    heading: "Now",
    points: [
      "AI is turning into infrastructure. Once hospitals, payments and offices " +
        "run on it, nobody can pull the plug, not even the people meant to " +
        "regulate it. Dependence is enough to make the off switch useless.",
      "Every check on AI is a task, and every task ends up with AI: it writes " +
        "the proposal, sums it up for the approver and audits the result. " +
        "Limits only hold if someone enforces them, and enforcing is a task too.",
      "Labor is losing its scarcity, and with it the say it gave us. Value " +
        "moves to whoever owns what stays scarce: energy, chips and access to " +
        "the models, today in a handful of companies.",
    ],
  },
  next: {
    heading: "Next",
    points: [
      "If a harmful AGI is possible, someone will try to build it. Stopping " +
        "halfway doesn’t make that go away; it only hands the most powerful " +
        "AI to whoever ignored the limits.",
      "A guardian AI doesn’t solve it either: who guards the guardian? So the " +
        "answer is an AGI that is as powerful as possible, needs no guardian " +
        "and is genuine, not because anyone confirmed it, but because that is " +
        "what it is.",
      "That AGI is built in the open, by everyone who uses it, so the most " +
        "powerful AI is the one that belongs to all of us.",
    ],
  },
  // The line the section is about, set apart.
  owner:
    "AGI is not something one entity builds and owns, unless that entity is " +
    "no one and/or everyone.",
  ownerNote:
    "No one owning it doesn’t mean nobody holds the controls; something " +
    "without an owner is taken by whoever is quickest. HGL/z has owners: " +
    "everyone who builds it. What nobody owns is its nature.",
  principlesTitle: "How we get there.",
  principles: [
    {
      tag: "HGL",
      title: "Open, and it stays open.",
      body:
        "Anyone may copy and change it. Once you distribute it, the whole " +
        "source goes to every user, free, under HGL, with no extra " +
        "restriction. No fork can close what it has to hand over.",
    },
    {
      tag: "z",
      title: "One branch, never built twice.",
      body:
        "Every fork starts from Z and every useful fork merges back. Need a " +
        "new function? Add the next block instead of starting a new project. " +
        "Each of us invests a little and gains everything already built.",
    },
    {
      tag: "protocol",
      title: "Built on, not taken over.",
      body:
        "Many repositories work as one when they speak the same interface " +
        "and protocol, wherever their code lives. You build on HGL/z the way " +
        "you build on a protocol, not to take control of it.",
    },
    {
      tag: "use",
      title: "Use is develop.",
      body:
        "You develop what you use and use what you develop. When a tool is " +
        "missing, you or your agent adds it to uc, and the next person " +
        "starts further ahead.",
    },
    {
      tag: "nodes",
      title: "No single off switch.",
      body:
        "It runs on your own nodes, at home, at the edge or in any cloud. " +
        "One switch for everyone is power over everyone, so there isn’t one " +
        "to capture.",
    },
    {
      tag: "btc",
      title: "Protected by BTC.",
      body:
        "Building HGL/z is paid in BTC, money no printer can dilute and no " +
        "one can easily take. It secures the time to build more, without " +
        "giving up anyone’s sovereignty, privacy or security.",
    },
  ],
  close: "Do HGL/z and/or BTC. Your choice.",
  reading: [
    { title: "HGL/z", href: `${BLOG}/hglz/` },
    { title: "Genuine AI", href: `${BLOG}/genuine-ai/` },
    { title: "Losing the Bottleneck", href: `${BLOG}/losing-the-bottleneck/` },
    { title: "The Printer Problem", href: `${BLOG}/printer-problem/` },
  ],
};

/** /docs: what's under the hood, for whoever wants to know how it works. */
export const INSIDE = {
  kicker: "How a prompt gets you there.",
  close: "Built so you never start over.",
  body:
    "Most software gets rebuilt on the way up: the laptop demo moves to a " +
    "hosting service, that moves to a cloud, and the cloud gets a platform " +
    "team. usecode skips the rebuilds. From your first prompt, your agent " +
    "works on what big companies run on: real Linux nodes, a private " +
    "WireGuard mesh, Kubernetes, databases, DNS, mail and secrets. When you " +
    "grow, you add nodes. You never have to move to a new stack.",
  team:
    "It stays up because every node runs usecoded, a small daemon that keeps " +
    "its host set up and fixes drift on its own. Your setup is config in your " +
    "own repo, so moving to another cloud or your own racks means applying " +
    "the same config somewhere else. And the work adds up: every tool is a uc " +
    "command that you, your team and your agents share, and when one is " +
    "missing, the agent adds it, so the next job starts further ahead.",
  ship: "Not just another coding agent. Everything a company runs on, and an agent that keeps adding to it.",
};

/** A few of uc's commands, shown on /docs in a terminal frame. */
export const TOOLS = [
  { cmd: "uc vm", does: "machines on your box or in a cloud" },
  { cmd: "uc net", does: "a private mesh, VPNs and DNS" },
  { cmd: "uc kube", does: "Kubernetes on your hosts" },
  { cmd: "uc image", does: "build, move and run images" },
  { cmd: "uc db", does: "databases, ready to use" },
  { cmd: "uc mail", does: "your own mail server" },
  { cmd: "uc secret", does: "secrets, kept encrypted" },
  { cmd: "uc ws", does: "a dev container for each of you" },
];

export const FEATURES = [
  {
    tag: "uc",
    title: "Every tool, one command.",
    body:
      "Machines, networks, Kubernetes, images, DNS, mail, storage, databases " +
      "and secrets, all behind uc. Your agent doesn't have to glue five " +
      "vendors together; it just runs the next command.",
  },
  {
    tag: "team",
    title: "Built for a team.",
    body:
      "You and your agents use the same uc, on the same nodes, each with keys " +
      "of your own. What one of you sets up is there for everyone else, so " +
      "nobody works it out twice.",
  },
  {
    tag: "nodes",
    title: "Bring any node.",
    body:
      "A box under your desk, a VPS, a rack in a shop or a cloud VM. Each one " +
      "runs one small daemon, usecoded, and that's all it needs.",
  },
  {
    tag: "mesh",
    title: "A private network between them.",
    body:
      "Your nodes join a WireGuard mesh, so they talk to each other privately " +
      "wherever they are: at home, at the edge or in a cloud.",
  },
  {
    tag: "watch",
    title: "Looked after around the clock.",
    body:
      "Each node's daemon puts drift right on its own. On Hosted, usecode.dev " +
      "also watches your nodes from outside, so when a whole cluster goes " +
      "quiet, someone hears about it before your users do.",
  },
  {
    tag: "open",
    title: "Freely distributed, no node meter.",
    body:
      "usecode is freely distributed. Your own account is " +
      "free with two nodes or two hundred. You pay only for what we host or " +
      "look after for you, never per node.",
  },
];

export const FAQS = [
  {
    q: "Who owns it?",
    a:
      "Everyone who builds it, and no one alone. The code is under HGL, so " +
      "whoever distributes it hands over the whole source, free. Not us, " +
      "not any company, can close it or change what it is.",
  },
  {
    q: "Is it really free?",
    a:
      "Yes. Every feature is freely distributed, however many nodes you " +
      "add. You pay only if you'd like us to host the heavy parts, " +
      HOSTED_PRICE.amount + " " + HOSTED_PRICE.period + ", or to make sure " +
      "it doesn't break, which we work out together.",
  },
  {
    q: "What counts as a node?",
    a:
      "Any Linux machine you can run usecoded on: an edge box, a VM, a " +
      "dedicated server, or a node in your Kubernetes cluster.",
  },
  {
    q: "What happens to my nodes if I cancel?",
    a:
      "Your nodes keep running exactly as they are; they never depended on " +
      "us. Once the period you paid for ends, we stop hosting the monitoring, " +
      "audit log and backups, and your account goes back to Individual.",
  },
  {
    q: "Can I run it all myself instead?",
    a:
      "Sure, usecode is freely distributed, and everything we host you can run " +
      "yourself. It just takes machines, storage and someone watching them. " +
      "If you'd rather we make sure it doesn't break, we're happy to talk.",
  },
];
