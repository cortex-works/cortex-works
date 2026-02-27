// ── Codebase Sync — per-project AST knowledge status ─────────────────────────

import { useState } from "react";

// ── Types ─────────────────────────────────────────────────────────────────────

type SyncStatus = "Local Only" | "Synced" | "Stale" | "Syncing…";

interface CodebaseEntry {
  id:         number;
  name:       string;
  path:       string;
  techStack:  string[];
  ruleCount:  number;
  lastSynced: string;
  syncStatus: SyncStatus;
}

// ── Mock data ─────────────────────────────────────────────────────────────────

const INITIAL_CODEBASES: CodebaseEntry[] = [
  {
    id: 1,
    name:      "CortexAST",
    path:      "/Users/hero/Documents/GitHub/cortex-studio/CortexAST",
    techStack: ["Rust", "MCP", "tree-sitter"],
    ruleCount: 12,
    lastSynced: "4 min ago",
    syncStatus: "Synced",
  },
  {
    id: 2,
    name:      "cortex-studio",
    path:      "/Users/hero/Documents/GitHub/cortex-studio",
    techStack: ["Rust", "Tauri", "React", "TypeScript"],
    ruleCount: 18,
    lastSynced: "31 min ago",
    syncStatus: "Synced",
  },
  {
    id: 3,
    name:      "MyDashboard",
    path:      "/Users/hero/Projects/my-dashboard",
    techStack: ["TypeScript", "Next.js", "Prisma"],
    ruleCount: 7,
    lastSynced: "3 hours ago",
    syncStatus: "Stale",
  },
  {
    id: 4,
    name:      "api-gateway",
    path:      "/Users/hero/Projects/api-gateway",
    techStack: ["Go", "gRPC", "Redis"],
    ruleCount: 3,
    lastSynced: "2 days ago",
    syncStatus: "Local Only",
  },
  {
    id: 5,
    name:      "ml-pipeline",
    path:      "/Users/hero/Projects/ml-pipeline",
    techStack: ["Python", "PyTorch", "FastAPI"],
    ruleCount: 2,
    lastSynced: "Never",
    syncStatus: "Local Only",
  },
];

// ── Styles ────────────────────────────────────────────────────────────────────

const STATUS_STYLE: Record<SyncStatus, { dot: string; badge: string }> = {
  "Synced":   { dot: "bg-emerald-400",  badge: "bg-emerald-500/15 text-emerald-400 border-emerald-500/25" },
  "Stale":    { dot: "bg-amber-400",   badge: "bg-amber-500/15   text-amber-400   border-amber-500/25"   },
  "Local Only":{ dot: "bg-zinc-500",  badge: "bg-zinc-700/40    text-zinc-500    border-zinc-700/50"     },
  "Syncing…": { dot: "bg-sky-400 animate-pulse", badge: "bg-sky-500/15 text-sky-400 border-sky-500/25"  },
};

const STACK_COLORS: Record<string, string> = {
  "Rust":        "bg-orange-500/15 text-orange-400 border-orange-500/25",
  "TypeScript":  "bg-sky-500/15    text-sky-400    border-sky-500/25",
  "React":       "bg-cyan-500/15   text-cyan-400   border-cyan-500/25",
  "Tauri":       "bg-violet-500/15 text-violet-400 border-violet-500/25",
  "MCP":         "bg-indigo-500/15 text-indigo-400 border-indigo-500/25",
  "tree-sitter": "bg-teal-500/15   text-teal-400   border-teal-500/25",
  "Next.js":     "bg-zinc-600/30   text-zinc-300   border-zinc-600/40",
  "Prisma":      "bg-teal-500/15   text-teal-400   border-teal-500/25",
  "Go":          "bg-sky-400/15    text-sky-300    border-sky-400/25",
  "gRPC":        "bg-blue-500/15   text-blue-400   border-blue-500/25",
  "Redis":       "bg-red-500/15    text-red-400    border-red-500/25",
  "Python":      "bg-yellow-500/15 text-yellow-400 border-yellow-500/25",
  "PyTorch":     "bg-orange-400/15 text-orange-300 border-orange-400/25",
  "FastAPI":     "bg-emerald-500/15 text-emerald-400 border-emerald-500/25",
};
const stackClass = (name: string) =>
  STACK_COLORS[name] ?? "bg-zinc-700/30 text-zinc-400 border-zinc-700/50";

// ── Icons ─────────────────────────────────────────────────────────────────────

const IconRefresh = ({ spin = false }: { spin?: boolean }) => (
  <svg className={`w-3.5 h-3.5 ${spin ? "animate-spin" : ""}`} viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
    <path d="M1.5 5a6 6 0 0 1 11-1.5" />
    <path d="M14.5 11a6 6 0 0 1-11 1.5" />
    <path d="M12.5 3l1 2.5-2.5.5" />
    <path d="M3.5 13l-1-2.5 2.5-.5" />
  </svg>
);
const IconCloudCheck = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M12 10c1.4 0 2.5-1.1 2.5-2.5a2.5 2.5 0 0 0-2.1-2.47A4.5 4.5 0 0 0 3.5 7c0 .18.01.35.03.52A2.5 2.5 0 0 0 4 12h8z" />
    <path d="M6.5 9.5l1.5 1.5 3-3" />
  </svg>
);
const IconBrainCircuit = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <path d="M4 8a4 4 0 1 1 8 0 4 4 0 0 1-8 0z" />
    <path d="M8 4V2M8 14v-2M12 8h2M2 8h2" />
    <path d="M10.83 5.17l1.42-1.42M3.76 12.24l1.41-1.41M10.83 10.83l1.42 1.42M3.76 3.76l1.41 1.41" />
  </svg>
);
const IconFolder = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M1.5 4.5h5l1.5 2H14.5v7h-13v-9z" />
  </svg>
);

// ── Row ───────────────────────────────────────────────────────────────────────

function CodebaseRow({
  entry,
  onResync,
}: {
  entry:    CodebaseEntry;
  onResync: (id: number) => void;
}) {
  const { dot, badge } = STATUS_STYLE[entry.syncStatus];
  const syncing = entry.syncStatus === "Syncing…";

  return (
    <div className="group flex items-center gap-4 px-5 py-4 bg-surface-2 border border-border rounded-xl hover:border-zinc-600 transition-colors shadow-card-hover">
      {/* folder icon */}
      <div className="shrink-0 w-8 h-8 flex items-center justify-center rounded-lg bg-surface-3 border border-border text-zinc-500 group-hover:text-accent group-hover:border-accent/30 group-hover:bg-accent/10 transition-colors">
        <IconFolder />
      </div>

      {/* name + path */}
      <div className="min-w-0 w-44 shrink-0">
        <p className="text-[13px] font-semibold text-zinc-200 truncate">{entry.name}</p>
        <p className="text-[10px] text-zinc-700 font-mono truncate mt-0.5">{entry.path}</p>
      </div>

      {/* tech stack */}
      <div className="flex-1 flex flex-wrap gap-1.5">
        {entry.techStack.map(t => (
          <span key={t} className={`text-[10px] font-semibold px-1.5 py-0.5 rounded border ${stackClass(t)}`}>
            {t}
          </span>
        ))}
      </div>

      {/* rule count */}
      <div className="shrink-0 w-20 text-center">
        <p className="text-[22px] font-bold text-zinc-300 tabular-nums leading-none">{entry.ruleCount}</p>
        <p className="text-[10px] text-zinc-700 mt-0.5">rules</p>
      </div>

      {/* sync status */}
      <div className="shrink-0 w-36 flex flex-col items-start gap-1">
        <div className={`flex items-center gap-1.5 text-[11px] font-semibold px-2 py-0.5 rounded border ${badge}`}>
          <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${dot}`} />
          {entry.syncStatus}
        </div>
        <p className="text-[10px] text-zinc-700 pl-0.5">Last: {entry.lastSynced}</p>
      </div>

      {/* action */}
      <div className="shrink-0 w-36 flex justify-end">
        <button
          onClick={() => onResync(entry.id)}
          disabled={syncing}
          title="Force re-index this codebase's AST knowledge"
          className={[
            "flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-[11px] font-medium transition-colors",
            syncing
              ? "bg-sky-500/10 border-sky-500/25 text-sky-400 cursor-not-allowed"
              : "bg-surface-3 border-border text-zinc-400 hover:text-accent hover:border-accent/30 hover:bg-accent/10",
          ].join(" ")}
        >
          <IconRefresh spin={syncing} />
          {syncing ? "Syncing…" : "Force Re-sync"}
        </button>
      </div>
    </div>
  );
}

// ── Page ──────────────────────────────────────────────────────────────────────

export default function CodebaseSyncPage() {
  const [codebases, setCodebases] = useState<CodebaseEntry[]>(INITIAL_CODEBASES);

  const handleResync = (id: number) => {
    // Optimistically set to Syncing…
    setCodebases(cs => cs.map(c => c.id === id ? { ...c, syncStatus: "Syncing…" } : c));
    // Simulate completion after 2 s
    setTimeout(() => {
      setCodebases(cs => cs.map(c =>
        c.id === id
          ? { ...c, syncStatus: "Synced", lastSynced: "just now" }
          : c
      ));
    }, 2000);
  };

  const synced   = codebases.filter(c => c.syncStatus === "Synced").length;
  const stale    = codebases.filter(c => c.syncStatus === "Stale").length;
  const local    = codebases.filter(c => c.syncStatus === "Local Only").length;
  const totalRules = codebases.reduce((s, c) => s + c.ruleCount, 0);

  return (
    <div className="flex-1 overflow-y-auto px-8 py-7 min-h-0">
      {/* header */}
      <div className="flex items-center justify-between mb-6">
        <div className="flex items-center gap-2.5">
          <span className="text-sky-400"><IconBrainCircuit /></span>
          <div>
            <h1 className="text-xl font-semibold text-zinc-100 tracking-tight">Codebase Sync</h1>
            <p className="mt-0.5 text-[12px] text-zinc-500">
              Per-project AST knowledge status and re-index controls.
            </p>
          </div>
        </div>
        <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-700 bg-surface-3 border border-border px-2 py-1 rounded">
          Mock Data
        </span>
      </div>

      {/* summary strip */}
      <div className="flex items-center gap-5 mb-6 px-4 py-3 bg-surface-2 border border-border rounded-xl">
        <Stat label="Total Codebases" value={codebases.length.toString()} color="text-zinc-300" />
        <div className="w-px h-8 bg-border" />
        <Stat label="Synced" value={synced.toString()} color="text-emerald-400" />
        <Stat label="Stale"  value={stale.toString()}  color="text-amber-400"  />
        <Stat label="Local Only" value={local.toString()} color="text-zinc-500" />
        <div className="w-px h-8 bg-border ml-auto" />
        <Stat label="Total Rules" value={totalRules.toString()} color="text-violet-400" />
        <div className="flex items-center gap-1.5 text-emerald-400 ml-2">
          <IconCloudCheck />
          <span className="text-[11px] font-medium">Cloud sync — coming soon</span>
        </div>
      </div>

      {/* list */}
      <div className="flex flex-col gap-3">
        {codebases.map(entry => (
          <CodebaseRow key={entry.id} entry={entry} onResync={handleResync} />
        ))}
      </div>

      {/* cloud note */}
      <div className="mt-6 px-4 py-3 rounded-xl bg-surface-2 border border-dashed border-sky-500/20 text-[12px] text-zinc-600 flex items-center gap-2">
        <IconCloudCheck />
        <span>
          <strong className="text-zinc-500">Team Cloud Sync</strong> — Coming in the next phase.
          Rules with status <em className="text-zinc-500">Local Only</em> will be shareable with your team
          once the CortexAST cloud endpoint is active.
        </span>
      </div>
    </div>
  );
}

// ── Stat chip ─────────────────────────────────────────────────────────────────

function Stat({ label, value, color }: { label: string; value: string; color: string }) {
  return (
    <div className="flex flex-col items-center gap-0.5">
      <span className={`text-lg font-bold tabular-nums leading-none ${color}`}>{value}</span>
      <span className="text-[10px] text-zinc-700 whitespace-nowrap">{label}</span>
    </div>
  );
}
