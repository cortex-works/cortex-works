import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

// ─────────────────────────────────────────────────────────────────────────────
// Types
// ─────────────────────────────────────────────────────────────────────────────

interface IndexStats {
  project_path: string;
  file_count: number;
  symbol_count: number;
}

interface SymbolResult {
  project_path: string;
  file_path: string;
  symbol_name: string;
  kind: string;
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

function leafName(path: string): string {
  return path.split("/").filter(Boolean).pop() ?? path;
}

function shortPath(path: string): string {
  const parts = path.split("/").filter(Boolean);
  if (parts.length <= 3) return "/" + parts.join("/");
  return "…/" + parts.slice(-2).join("/");
}

const KIND_COLORS: Record<string, string> = {
  function:  "bg-blue-500/15 text-blue-300 border-blue-500/25",
  method:    "bg-sky-500/15 text-sky-300 border-sky-500/25",
  struct:    "bg-emerald-500/15 text-emerald-300 border-emerald-500/25",
  class:     "bg-violet-500/15 text-violet-300 border-violet-500/25",
  enum:      "bg-amber-500/15 text-amber-300 border-amber-500/25",
  trait:     "bg-fuchsia-500/15 text-fuchsia-300 border-fuchsia-500/25",
  interface: "bg-cyan-500/15 text-cyan-300 border-cyan-500/25",
  type:      "bg-pink-500/15 text-pink-300 border-pink-500/25",
  const:     "bg-orange-500/15 text-orange-300 border-orange-500/25",
  variable:  "bg-zinc-500/15 text-zinc-300 border-zinc-500/25",
};

function kindBadge(kind: string) {
  const cls =
    KIND_COLORS[kind.toLowerCase()] ??
    "bg-zinc-700/50 text-zinc-300 border-zinc-600/40";
  return (
    <span
      className={`inline-flex items-center px-1.5 py-0.5 rounded text-[10px] font-mono font-semibold border ${cls}`}
    >
      {kind}
    </span>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// StatsCard
// ─────────────────────────────────────────────────────────────────────────────

function StatsCard({
  stats,
  selected,
  onClick,
}: {
  stats: IndexStats;
  selected: boolean;
  onClick: () => void;
}) {
  const initials = leafName(stats.project_path)
    .split(/[-_ ]/)
    .slice(0, 2)
    .map((w) => w[0]?.toUpperCase() ?? "")
    .join("");

  return (
    <button
      onClick={onClick}
      className={[
        "w-full text-left flex flex-col gap-2 p-4 rounded-xl border transition-all duration-150",
        selected
          ? "bg-accent/10 border-accent/50 shadow-[0_0_0_1px_rgba(124,106,247,0.15)]"
          : "bg-surface-2 hover:bg-surface-3 border-border hover:border-zinc-600",
      ].join(" ")}
    >
      <div className="flex items-center gap-3">
        {/* Avatar */}
        <div
          className={[
            "w-9 h-9 rounded-lg flex items-center justify-center text-[13px] font-bold flex-shrink-0",
            "bg-gradient-to-br shadow-inner",
            selected
              ? "from-accent/30 to-accent/10 text-accent"
              : "from-zinc-800 to-zinc-900 text-zinc-400",
          ].join(" ")}
        >
          {initials || leafName(stats.project_path).slice(0, 2).toUpperCase()}
        </div>
        <div className="flex-1 min-w-0">
          <div className="text-sm font-medium text-zinc-100 truncate">
            {leafName(stats.project_path)}
          </div>
          <div className="text-[11px] text-zinc-500 truncate mt-0.5">
            {shortPath(stats.project_path)}
          </div>
        </div>
      </div>

      {/* Counters */}
      <div className="flex items-center gap-3 mt-1">
        <div className="flex items-center gap-1.5">
          <span className="text-lg font-bold text-zinc-100 leading-none">
            {stats.symbol_count.toLocaleString()}
          </span>
          <span className="text-[11px] text-zinc-500">symbols</span>
        </div>
        <div className="w-px h-4 bg-border" />
        <div className="flex items-center gap-1.5">
          <span className="text-sm font-semibold text-zinc-300 leading-none">
            {stats.file_count.toLocaleString()}
          </span>
          <span className="text-[11px] text-zinc-500">files</span>
        </div>
      </div>
    </button>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// SymbolRow
// ─────────────────────────────────────────────────────────────────────────────

function SymbolRow({ result }: { result: SymbolResult }) {
  return (
    <div className="flex items-start gap-3 px-4 py-3 hover:bg-surface-3 transition-colors rounded-lg group">
      <div className="mt-0.5 flex-shrink-0">{kindBadge(result.kind)}</div>
      <div className="flex-1 min-w-0">
        <div className="text-sm font-mono text-zinc-100 truncate">{result.symbol_name}</div>
        <div className="text-[11px] text-zinc-500 truncate mt-0.5">
          {shortPath(result.file_path)}
          <span className="mx-1.5 text-zinc-700">·</span>
          <span className="text-zinc-600">{leafName(result.project_path)}</span>
        </div>
      </div>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Empty state
// ─────────────────────────────────────────────────────────────────────────────

function EmptyState({ message }: { message: string }) {
  return (
    <div className="flex flex-col items-center justify-center flex-1 gap-3 py-16 text-zinc-600 select-none">
      <svg
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth={1.25}
        className="w-10 h-10 opacity-40"
      >
        <path
          strokeLinecap="round"
          strokeLinejoin="round"
          d="M21 21l-4.35-4.35M11 19a8 8 0 100-16 8 8 0 000 16z"
        />
      </svg>
      <span className="text-sm">{message}</span>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// CodeIndexPage
// ─────────────────────────────────────────────────────────────────────────────

export default function CodeIndexPage() {
  // ── Stats ────────────────────────────────────────────────────────────────
  const [stats, setStats] = useState<IndexStats[]>([]);
  const [statsLoading, setStatsLoading] = useState(true);
  const [selectedProject, setSelectedProject] = useState<string | null>(null);

  // ── Search ───────────────────────────────────────────────────────────────
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SymbolResult[]>([]);
  const [searching, setSearching] = useState(false);
  const [searched, setSearched] = useState(false);
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  // Total symbol count across all projects
  const totalSymbols = stats.reduce((s, p) => s + p.symbol_count, 0);

  // ── Load stats on mount ──────────────────────────────────────────────────
  useEffect(() => {
    invoke<IndexStats[]>("get_code_index_stats")
      .then(setStats)
      .catch(console.error)
      .finally(() => setStatsLoading(false));
  }, []);

  // ── Debounced search ─────────────────────────────────────────────────────
  useEffect(() => {
    if (debounceRef.current) clearTimeout(debounceRef.current);
    if (!query.trim()) {
      setResults([]);
      setSearched(false);
      return;
    }
    debounceRef.current = setTimeout(() => {
      setSearching(true);
      invoke<SymbolResult[]>("search_code_symbols", {
        query: query.trim(),
        projectPath: selectedProject ?? undefined,
        limit: 20,
      })
        .then((r) => {
          setResults(r);
          setSearched(true);
        })
        .catch(console.error)
        .finally(() => setSearching(false));
    }, 300);
  }, [query, selectedProject]);

  const toggleProject = (path: string) => {
    setSelectedProject((prev) => (prev === path ? null : path));
  };

  // ─────────────────────────────────────────────────────────────────────────
  return (
    <div className="flex flex-col h-full overflow-hidden">
      {/* ── Header ── */}
      <div className="flex-shrink-0 px-6 pt-6 pb-4 border-b border-border">
        <div className="flex items-center justify-between gap-4">
          <div>
            <h1 className="text-lg font-semibold text-zinc-100">Code Index</h1>
            <p className="text-sm text-zinc-500 mt-0.5">
              Hybrid semantic search over indexed symbols
            </p>
          </div>
          {!statsLoading && (
            <div className="flex items-center gap-4 text-sm">
              <div className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-surface-2 border border-border">
                <span className="font-bold text-zinc-100">
                  {totalSymbols.toLocaleString()}
                </span>
                <span className="text-zinc-500">symbols</span>
              </div>
              <div className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-surface-2 border border-border">
                <span className="font-bold text-zinc-100">{stats.length}</span>
                <span className="text-zinc-500">projects</span>
              </div>
            </div>
          )}
        </div>

        {/* ── Search bar ── */}
        <div className="relative mt-4">
          <svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth={2}
            className="absolute left-3 top-1/2 -translate-y-1/2 w-4 h-4 text-zinc-500 pointer-events-none"
          >
            <path
              strokeLinecap="round"
              strokeLinejoin="round"
              d="M21 21l-4.35-4.35M11 19a8 8 0 100-16 8 8 0 000 16z"
            />
          </svg>
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={
              selectedProject
                ? `Search symbols in ${leafName(selectedProject)}…`
                : "Search symbols across all projects…"
            }
            className={[
              "w-full pl-9 pr-4 py-2.5 rounded-xl text-sm",
              "bg-surface-2 border border-border",
              "text-zinc-100 placeholder:text-zinc-600",
              "focus:outline-none focus:border-accent/60 focus:ring-1 focus:ring-accent/20",
              "transition-colors",
            ].join(" ")}
          />
          {searching && (
            <div className="absolute right-3 top-1/2 -translate-y-1/2">
              <div className="w-4 h-4 rounded-full border-2 border-accent/30 border-t-accent animate-spin" />
            </div>
          )}
        </div>
      </div>

      {/* ── Body ── */}
      <div className="flex flex-1 overflow-hidden">
        {/* ── Left: project stats ── */}
        <aside className="w-64 flex-shrink-0 border-r border-border overflow-y-auto p-3 flex flex-col gap-1.5">
          <p className="text-[10px] font-semibold uppercase tracking-wider text-zinc-600 px-1 mb-1 mt-1">
            Projects
          </p>
          {statsLoading ? (
            <div className="flex flex-col gap-2 px-1 mt-2">
              {[...Array(4)].map((_, i) => (
                <div
                  key={i}
                  className="h-20 rounded-xl bg-surface-2 border border-border animate-pulse"
                />
              ))}
            </div>
          ) : stats.length === 0 ? (
            <div className="flex flex-col items-center justify-center flex-1 gap-2 text-zinc-600 py-10 select-none">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.25} className="w-8 h-8 opacity-40">
                <path strokeLinecap="round" strokeLinejoin="round" d="M3 7h18M3 12h18M3 17h18" />
              </svg>
              <span className="text-xs text-center px-2">
                No indexed projects yet. Run a sync to populate.
              </span>
            </div>
          ) : (
            stats.map((s) => (
              <StatsCard
                key={s.project_path}
                stats={s}
                selected={selectedProject === s.project_path}
                onClick={() => toggleProject(s.project_path)}
              />
            ))
          )}
        </aside>

        {/* ── Right: search results ── */}
        <main className="flex-1 overflow-y-auto">
          {!query.trim() ? (
            <div className="flex flex-col items-center justify-center h-full gap-4 text-zinc-600 select-none">
              <svg
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth={1.25}
                className="w-12 h-12 opacity-30"
              >
                <path
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  d="M10 20l4-16m4 4l4 4-4 4M6 16l-4-4 4-4"
                />
              </svg>
              <div className="text-center">
                <p className="text-sm font-medium text-zinc-500">
                  Semantic symbol search
                </p>
                <p className="text-xs text-zinc-600 mt-1">
                  Type a concept, function name, or description
                </p>
              </div>
              {selectedProject && (
                <div className="flex items-center gap-2 px-3 py-1.5 rounded-full bg-accent/10 border border-accent/25 text-xs text-accent">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} className="w-3 h-3">
                    <path strokeLinecap="round" strokeLinejoin="round" d="M3 7h18M3 12h18M3 17h18" />
                  </svg>
                  Scoped to {leafName(selectedProject)}
                  <button
                    onClick={() => setSelectedProject(null)}
                    className="ml-1 hover:text-white transition-colors"
                  >
                    ×
                  </button>
                </div>
              )}
            </div>
          ) : searched && results.length === 0 ? (
            <EmptyState message={`No symbols matched "${query}"`} />
          ) : (
            <div className="p-3 flex flex-col gap-0.5">
              {/* result count */}
              {searched && (
                <p className="text-[11px] text-zinc-600 px-4 py-2 select-none">
                  {results.length} result{results.length !== 1 ? "s" : ""}
                  {selectedProject ? ` in ${leafName(selectedProject)}` : ""}
                </p>
              )}
              {results.map((r, i) => (
                <SymbolRow key={`${r.file_path}-${r.symbol_name}-${i}`} result={r} />
              ))}
              {/* skeleton while loading first results */}
              {searching && results.length === 0 &&
                [...Array(5)].map((_, i) => (
                  <div
                    key={i}
                    className="h-12 mx-1 rounded-lg bg-surface-2 animate-pulse"
                  />
                ))}
            </div>
          )}
        </main>
      </div>
    </div>
  );
}
