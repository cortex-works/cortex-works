// ── AST Overview — Dashboard-style summary of the CortexAST knowledge base ──

// ── Mock data ─────────────────────────────────────────────────────────────────

const METRICS = [
  {
    label:   "Total Global Rules",
    value:   "42",
    sub:     "across all codebases",
    icon:    "rules",
    accent:  "text-violet-400",
    bg:      "bg-violet-400/10",
    border:  "border-violet-400/20",
  },
  {
    label:   "Managed Codebases",
    value:   "5",
    sub:     "with AST knowledge",
    icon:    "codebase",
    accent:  "text-sky-400",
    bg:      "bg-sky-400/10",
    border:  "border-sky-400/20",
  },
  {
    label:   "Last Sync Activity",
    value:   "2 hrs ago",
    sub:     "cortex-studio — antigravity",
    icon:    "sync",
    accent:  "text-emerald-400",
    bg:      "bg-emerald-400/10",
    border:  "border-emerald-400/20",
  },
] as const;

const TECH_STACK = [
  { name: "Rust",            pct: 45, color: "bg-orange-500"   },
  { name: "TypeScript",      pct: 30, color: "bg-sky-500"      },
  { name: "React",           pct: 28, color: "bg-cyan-400"     },
  { name: "Python",          pct: 15, color: "bg-yellow-400"   },
  { name: "Go",              pct: 8,  color: "bg-teal-400"     },
  { name: "Docker / CI",     pct: 6,  color: "bg-blue-500"     },
];

const ACTIVITY = [
  { when: "4 min ago",  actor: "Agent",   model: "claude-opus-4",   codebase: "CortexAST",   category: "Error Handling",    title: "Propagate anyhow errors as structured JSON in MCP responses" },
  { when: "31 min ago", actor: "Agent",   model: "gemini-2.5-pro",  codebase: "cortex-studio",  category: "Architecture",      title: "Adapter trait must implement health_check() returning bool" },
  { when: "1 hr ago",   actor: "User",    model: null,              codebase: "CortexAST",   category: "Coding Standard",   title: "All public Rust functions require #[inline] unless async" },
  { when: "3 hrs ago",  actor: "Agent",   model: "claude-opus-4",   codebase: "MyDashboard", category: "DB Schema",         title: "Events table indexed on (project_path, captured_at DESC)" },
  { when: "5 hrs ago",  actor: "Agent",   model: "claude-opus-4",   codebase: "cortex-studio",  category: "Testing",           title: "Unit tests must cover the happy path and one error branch" },
  { when: "1 day ago",  actor: "User",    model: null,              codebase: "All",         category: "Architecture",      title: "Prefer zero-copy slices over String clones in hot paths" },
];

// ── Icons ─────────────────────────────────────────────────────────────────────

const IconRulesCard = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <path d="M3 4h10M3 7.5h7M3 11h5" />
  </svg>
);
const IconCodebaseCard = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M1.5 4.5h5l1.5 2H14.5v7h-13v-9z" />
  </svg>
);
const IconSyncCard = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M1.5 5a6 6 0 0 1 11-1.5" />
    <path d="M14.5 11a6 6 0 0 1-11 1.5" />
    <path d="M12.5 3l1 2.5-2.5.5" />
    <path d="M3.5 13l-1-2.5 2.5-.5" />
  </svg>
);
const IconUser = () => (
  <svg className="w-3 h-3" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <circle cx="6" cy="3.5" r="2" />
    <path d="M1.5 10.5c0-2.2 2-4 4.5-4s4.5 1.8 4.5 4" />
  </svg>
);
const IconBot = () => (
  <svg className="w-3 h-3" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <rect x="1.5" y="3.5" width="9" height="7" rx="1.5" />
    <path d="M4.5 7h.5M7 7h.5" strokeWidth="1.6" />
    <path d="M6 1.5V3.5" />
    <circle cx="6" cy="1.5" r=".5" fill="currentColor" stroke="none" />
  </svg>
);
const IconSparkle = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M8 1.5l1.2 3.3 3.3 1.2-3.3 1.2L8 10.5l-1.2-3.3-3.3-1.2 3.3-1.2L8 1.5z" />
    <path d="M2.5 12l.7 1.7 1.7.7-1.7.7-.7 1.7-.7-1.7L.8 14.4l1.7-.7.7-1.7z" strokeWidth="1.2" />
  </svg>
);

// ── Category badge colours ────────────────────────────────────────────────────

const CATEGORY_COLORS: Record<string, string> = {
  "Error Handling":  "bg-red-500/15    text-red-400    border-red-500/25",
  "Architecture":    "bg-violet-500/15 text-violet-400 border-violet-500/25",
  "Coding Standard": "bg-sky-500/15    text-sky-400    border-sky-500/25",
  "DB Schema":       "bg-amber-500/15  text-amber-400  border-amber-500/25",
  "Testing":         "bg-emerald-500/15 text-emerald-400 border-emerald-500/25",
};
const categoryClass = (cat: string) =>
  CATEGORY_COLORS[cat] ?? "bg-zinc-500/15 text-zinc-400 border-zinc-500/25";

// ── MetricCard ────────────────────────────────────────────────────────────────

function MetricCard({ label, value, sub, icon, accent, bg, border }: typeof METRICS[number]) {
  const Icon = icon === "rules" ? IconRulesCard : icon === "codebase" ? IconCodebaseCard : IconSyncCard;
  return (
    <div className={`flex items-start gap-4 px-5 py-4 rounded-xl border ${border} bg-surface-2 shadow-card-hover`}>
      <div className={`mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-lg ${bg} ${accent} border ${border}`}>
        <Icon />
      </div>
      <div className="min-w-0">
        <p className="text-[11px] font-semibold uppercase tracking-widest text-zinc-500">{label}</p>
        <p className={`mt-0.5 text-2xl font-bold tracking-tight ${accent}`}>{value}</p>
        <p className="mt-0.5 text-[11px] text-zinc-600">{sub}</p>
      </div>
    </div>
  );
}

// ── TechStack bar ─────────────────────────────────────────────────────────────

function TechStackBar({ name, pct, color }: typeof TECH_STACK[number]) {
  return (
    <div className="flex items-center gap-3">
      <span className="w-28 shrink-0 text-[12px] text-zinc-400 truncate">{name}</span>
      <div className="relative flex-1 h-2 bg-surface-3 rounded-full overflow-hidden">
        <div
          className={`h-full ${color} rounded-full`}
          style={{ width: `${pct}%` }}
        />
      </div>
      <span className="w-8 text-right text-[11px] text-zinc-600 tabular-nums">{pct}%</span>
    </div>
  );
}

// ── ActivityRow ───────────────────────────────────────────────────────────────

function ActivityRow({ item }: { item: typeof ACTIVITY[number] }) {
  return (
    <div className="flex items-start gap-3 py-2.5 border-b border-border/50 last:border-0 group hover:bg-surface-3/40 rounded-md px-2 -mx-2 transition-colors">
      {/* actor avatar */}
      <div className={`mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full border ${
        item.actor === "User"
          ? "bg-sky-500/15 border-sky-500/30 text-sky-400"
          : "bg-violet-500/15 border-violet-500/30 text-violet-400"
      }`}>
        {item.actor === "User" ? <IconUser /> : <IconBot />}
      </div>

      {/* content */}
      <div className="flex-1 min-w-0">
        <p className="text-[12px] text-zinc-300 leading-snug truncate">
          {item.title}
        </p>
        <div className="flex items-center gap-2 mt-1 flex-wrap">
          <span className="text-[10px] font-medium text-zinc-600 bg-surface-3 border border-border px-1.5 py-0.5 rounded">
            {item.codebase}
          </span>
          <span className={`text-[10px] font-medium px-1.5 py-0.5 rounded border ${categoryClass(item.category)}`}>
            {item.category}
          </span>
          {item.model && (
            <span className="text-[10px] text-zinc-700 italic">{item.model}</span>
          )}
        </div>
      </div>

      {/* timestamp */}
      <span className="shrink-0 text-[10px] text-zinc-700 whitespace-nowrap pt-0.5">{item.when}</span>
    </div>
  );
}

// ── Page ──────────────────────────────────────────────────────────────────────

export default function AstOverviewPage() {
  return (
    <div className="flex-1 overflow-y-auto px-8 py-7 min-h-0">
      {/* header */}
      <div className="flex items-center gap-2.5 mb-7">
        <span className="text-violet-400"><IconSparkle /></span>
        <div>
          <h1 className="text-xl font-semibold text-zinc-100 tracking-tight">AST Overview</h1>
          <p className="mt-0.5 text-[12px] text-zinc-500">
            Centralised knowledge base — rules and architecture patterns across all projects.
          </p>
        </div>
        {/* mock badge */}
        <span className="ml-auto text-[10px] font-semibold uppercase tracking-widest text-zinc-700 bg-surface-3 border border-border px-2 py-1 rounded">
          Mock Data
        </span>
      </div>

      {/* ── Metric cards ──────────────────────────────────────────────────── */}
      <div className="grid grid-cols-3 gap-4 mb-8">
        {METRICS.map(m => <MetricCard key={m.label} {...m} />)}
      </div>

      {/* ── Lower split ───────────────────────────────────────────────────── */}
      <div className="grid grid-cols-[1fr_320px] gap-6">

        {/* Activity feed */}
        <div className="bg-surface-2 border border-border rounded-xl px-5 py-4">
          <div className="flex items-center justify-between mb-3">
            <h2 className="text-[13px] font-semibold text-zinc-300">Recent Rule Activity</h2>
            <span className="text-[10px] text-zinc-700 uppercase tracking-wider">Live feed · Mock</span>
          </div>
          <div>
            {ACTIVITY.map((item, i) => <ActivityRow key={i} item={item} />)}
          </div>
        </div>

        {/* Tech stack */}
        <div className="bg-surface-2 border border-border rounded-xl px-5 py-4 h-fit">
          <div className="flex items-center justify-between mb-4">
            <h2 className="text-[13px] font-semibold text-zinc-300">Tech Stack Breakdown</h2>
            <span className="text-[10px] text-zinc-700 uppercase tracking-wider">Mock</span>
          </div>
          <div className="flex flex-col gap-3">
            {TECH_STACK.map(t => <TechStackBar key={t.name} {...t} />)}
          </div>
          {/* legend note */}
          <p className="mt-4 text-[10px] text-zinc-700 leading-relaxed">
            Distribution inferred from AST-indexed file extensions and
            detected framework imports across all managed codebases.
          </p>
        </div>
      </div>
    </div>
  );
}
