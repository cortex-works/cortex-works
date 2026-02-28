import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

// ─────────────────────────────────────────────────────────────────────────────
// Types
// ─────────────────────────────────────────────────────────────────────────────

interface ProjectEntry {
  path: string;
  name: string;
  is_manual: boolean;
  last_scanned_at: string;
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

function relativeTime(iso: string): string {
  const diff = Date.now() - new Date(iso).getTime();
  const mins  = Math.floor(diff / 60_000);
  const hours = Math.floor(diff / 3_600_000);
  const days  = Math.floor(diff / 86_400_000);
  if (mins  < 1)   return "just now";
  if (mins  < 60)  return `${mins}m ago`;
  if (hours < 24)  return `${hours}h ago`;
  if (days  < 30)  return `${days}d ago`;
  return new Date(iso).toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
}

// Last segment of an absolute path — the "leaf" folder name.
function leafName(path: string): string {
  return path.split("/").filter(Boolean).pop() ?? path;
}

// Shorten path for display: show last 2 segments with leading ellipsis.
function shortPath(path: string): string {
  const parts = path.split("/").filter(Boolean);
  if (parts.length <= 3) return "/" + parts.join("/");
  return "…/" + parts.slice(-2).join("/");
}

// ─────────────────────────────────────────────────────────────────────────────
// ProjectCard
// ─────────────────────────────────────────────────────────────────────────────

function ProjectCard({ project }: { project: ProjectEntry }) {
  const initials = project.name
    .split(/[-_ ]/)
    .slice(0, 2)
    .map((w) => w[0]?.toUpperCase() ?? "")
    .join("");

  return (
    <div
      className={[
        "relative flex flex-col gap-3 p-4 rounded-xl border transition-all duration-150 cursor-default group",
        "bg-surface-2 hover:bg-surface-3",
        project.is_manual
          ? "border-accent/30 hover:border-accent/50 shadow-[0_0_0_1px_rgba(124,106,247,0.08)]"
          : "border-border hover:border-zinc-600",
      ].join(" ")}
    >
      {/* ── Top row: avatar + name ── */}
      <div className="flex items-start gap-3">
        {/* Avatar */}
        <div
          className={[
            "w-9 h-9 rounded-lg flex items-center justify-center text-[13px] font-bold flex-shrink-0",
            "bg-gradient-to-br shadow-inner",
            project.is_manual
              ? "from-accent/30 to-accent/10 text-accent"
              : "from-zinc-800 to-zinc-900 text-zinc-400",
          ].join(" ")}
        >
          {initials || leafName(project.name).slice(0, 2).toUpperCase()}
        </div>

        {/* Name + badge */}
        <div className="flex-1 min-w-0">
          <div className="flex items-center gap-1.5 flex-wrap">
            <span className="text-[14px] font-semibold text-zinc-100 truncate">
              {project.name || leafName(project.path)}
            </span>
            {project.is_manual ? (
              <span className="inline-flex items-center gap-0.5 px-1.5 py-px rounded text-[9px] font-bold tracking-wide bg-accent/10 text-accent border border-accent/20">
                📌 PINNED
              </span>
            ) : (
              <span className="px-1.5 py-px rounded text-[9px] font-medium tracking-wide bg-zinc-700/40 text-zinc-500 border border-zinc-700/60">
                AUTO
              </span>
            )}
          </div>
          {/* Shortened path */}
          <p
            title={project.path}
            className="text-[11px] text-zinc-600 font-mono mt-0.5 truncate"
          >
            {shortPath(project.path)}
          </p>
        </div>
      </div>

      {/* ── Bottom row: last scanned ── */}
      <div className="flex items-center justify-between">
        <div className="flex items-center gap-1 text-[11px] text-zinc-600">
          <svg className="w-3 h-3" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5">
            <circle cx="6" cy="6" r="4.5" />
            <path d="M6 3.5V6l1.5 1.5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          <span>{relativeTime(project.last_scanned_at)}</span>
        </div>
        <span className="text-[10px] text-zinc-700 font-mono opacity-0 group-hover:opacity-100 transition-opacity truncate max-w-[120px]" title={project.path}>
          {project.path.split("/").pop()}
        </span>
      </div>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Skeleton loader
// ─────────────────────────────────────────────────────────────────────────────

function SkeletonCard() {
  return (
    <div className="flex flex-col gap-3 p-4 rounded-xl border border-border bg-surface-2 animate-pulse">
      <div className="flex items-start gap-3">
        <div className="w-9 h-9 rounded-lg bg-zinc-800 flex-shrink-0" />
        <div className="flex-1 space-y-2">
          <div className="h-3.5 w-2/3 rounded bg-zinc-800" />
          <div className="h-2.5 w-1/2 rounded bg-zinc-800/60" />
        </div>
      </div>
      <div className="h-2 w-1/3 rounded bg-zinc-800/60 mt-1" />
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// ProjectMapPage
// ─────────────────────────────────────────────────────────────────────────────

export default function ProjectMapPage() {
  const [projects, setProjects] = useState<ProjectEntry[]>([]);
  const [loading,  setLoading]  = useState(true);
  const [error,    setError]    = useState<string | null>(null);
  const [query,    setQuery]    = useState("");
  const [filter,   setFilter]   = useState<"all" | "pinned" | "auto">("all");

  useEffect(() => {
    invoke<{ count: number; projects: ProjectEntry[] }>("get_project_map")
      .then((res) => setProjects(res.projects ?? []))
      .catch((e)  => setError(String(e)))
      .finally(()  => setLoading(false));
  }, []);

  const filtered = useMemo(() => {
    let list = projects;
    if (filter === "pinned") list = list.filter((p) => p.is_manual);
    if (filter === "auto")   list = list.filter((p) => !p.is_manual);
    if (query.trim()) {
      const q = query.toLowerCase();
      list = list.filter(
        (p) => p.name.toLowerCase().includes(q) || p.path.toLowerCase().includes(q)
      );
    }
    return list;
  }, [projects, filter, query]);

  const pinnedCount = projects.filter((p) => p.is_manual).length;
  const autoCount   = projects.length - pinnedCount;

  return (
    <div className="flex flex-col h-full">

      {/* ── Page header ────────────────────────────────────────────────── */}
      <div className="px-6 pt-5 pb-4 flex items-start justify-between gap-4 border-b border-border">
        <div>
          <h1 className="text-lg font-semibold text-zinc-100 leading-6 flex items-center gap-2">
            <span>Project Map</span>
            {!loading && (
              <span className="px-1.5 py-0.5 rounded-md bg-surface-3 text-zinc-500 text-[11px] font-mono border border-border">
                {projects.length}
              </span>
            )}
          </h1>
          <p className="text-[13px] text-zinc-500 mt-0.5">
            All auto-discovered and manually tracked codebases from the Cortex Mesh SQLite store.
          </p>
        </div>

        {/* Stats pills */}
        {!loading && projects.length > 0 && (
          <div className="flex items-center gap-2 flex-shrink-0">
            <div className="flex items-center gap-1 px-2.5 py-1.5 rounded-lg bg-accent/10 border border-accent/20 text-[12px] text-accent font-medium">
              <span>📌</span>
              <span>{pinnedCount} pinned</span>
            </div>
            <div className="flex items-center gap-1 px-2.5 py-1.5 rounded-lg bg-surface-3 border border-border text-[12px] text-zinc-400">
              <span>🔍</span>
              <span>{autoCount} auto</span>
            </div>
          </div>
        )}
      </div>

      {/* ── Filter + search bar ─────────────────────────────────────────── */}
      <div className="px-6 py-3 flex items-center gap-3 border-b border-border">
        {/* Segmented filter */}
        <div className="flex items-center border border-border rounded-lg overflow-hidden flex-shrink-0">
          {(["all", "pinned", "auto"] as const).map((f) => (
            <button
              key={f}
              onClick={() => setFilter(f)}
              className={[
                "px-3 py-1.5 text-[11px] font-medium capitalize transition",
                filter === f
                  ? "bg-accent/20 text-accent"
                  : "text-zinc-500 hover:text-zinc-300 hover:bg-surface-3",
              ].join(" ")}
            >
              {f}
            </button>
          ))}
        </div>

        {/* Search */}
        <div className="relative flex-1 max-w-xs">
          <svg
            className="absolute left-2.5 top-1/2 -translate-y-1/2 w-3.5 h-3.5 text-zinc-600"
            viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
          >
            <circle cx="7" cy="7" r="4.5" />
            <path d="M11 11l3 3" strokeLinecap="round" />
          </svg>
          <input
            type="text"
            placeholder="Filter by name or path…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            className="w-full pl-8 pr-3 py-1.5 rounded-lg bg-surface-2 border border-border text-[13px] text-zinc-200 placeholder-zinc-600 focus:outline-none focus:border-accent/50 transition"
          />
        </div>

        {filtered.length !== projects.length && (
          <span className="text-[12px] text-zinc-600">
            showing {filtered.length} of {projects.length}
          </span>
        )}
      </div>

      {/* ── Content ─────────────────────────────────────────────────────── */}
      <div className="flex-1 overflow-y-auto px-6 py-5">

        {/* Loading skeletons */}
        {loading && (
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
            {Array.from({ length: 6 }).map((_, i) => <SkeletonCard key={i} />)}
          </div>
        )}

        {/* Error state */}
        {!loading && error && (
          <div className="flex flex-col items-center justify-center h-40 gap-3 text-zinc-600">
            <svg className="w-8 h-8" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M12 9v4M12 17h.01" strokeLinecap="round" />
              <path d="M10.29 3.86L1.82 18a2 2 0 001.71 3h16.94a2 2 0 001.71-3L13.71 3.86a2 2 0 00-3.42 0z" />
            </svg>
            <p className="text-sm text-red-400">Failed to load project map</p>
            <p className="text-[12px] font-mono text-zinc-700">{error}</p>
          </div>
        )}

        {/* Empty state */}
        {!loading && !error && filtered.length === 0 && (
          <div className="flex flex-col items-center justify-center h-48 gap-3 text-zinc-600">
            <svg className="w-10 h-10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.2">
              <path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2V7z" />
            </svg>
            {query ? (
              <p className="text-sm">No projects match <span className="text-zinc-400 font-mono">"{query}"</span></p>
            ) : (
              <p className="text-sm">No projects tracked yet. Open a workspace to auto-discover.</p>
            )}
          </div>
        )}

        {/* Project grid */}
        {!loading && !error && filtered.length > 0 && (
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3 animate-fade-in">
            {filtered.map((p) => (
              <ProjectCard key={p.path} project={p} />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
