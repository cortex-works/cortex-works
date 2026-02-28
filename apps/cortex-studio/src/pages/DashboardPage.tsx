import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface ProjectEntry {
  path: string;
  name: string;
  is_manual: boolean;
}

interface TimelineEntry {
  id: string;
  intent: string;
  decision: string;
  source_ide?: string;
  ts?: string;
  timestamp?: string;
  project_path?: string;
}

function relativeTime(iso?: string): string {
  if (!iso) return "unknown time";
  const time = new Date(iso).getTime();
  if (Number.isNaN(time)) return iso;

  const diffMs = Date.now() - time;
  const mins = Math.floor(diffMs / 60_000);
  const hours = Math.floor(diffMs / 3_600_000);
  const days = Math.floor(diffMs / 86_400_000);

  if (mins < 1) return "just now";
  if (mins < 60) return `${mins}m ago`;
  if (hours < 24) return `${hours}h ago`;
  if (days < 7) return `${days}d ago`;
  return new Date(iso).toLocaleString();
}

function ideLabel(value?: string): string {
  if (!value) return "unknown";
  return value;
}

export default function DashboardPage() {
  const [projects, setProjects] = useState<ProjectEntry[]>([]);
  const [timeline, setTimeline] = useState<TimelineEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    Promise.allSettled([
      invoke<{ count?: number; projects?: ProjectEntry[] } | ProjectEntry[]>("get_project_map"),
      invoke<TimelineEntry[]>("get_memory_timeline", { limit: 50 }),
    ])
      .then(([projectResult, timelineResult]) => {
        if (projectResult.status === "fulfilled") {
          const payload = projectResult.value;
          const list = Array.isArray(payload) ? payload : payload.projects ?? [];
          setProjects(list);
        } else {
          setError(String(projectResult.reason));
        }

        if (timelineResult.status === "fulfilled") {
          setTimeline(timelineResult.value ?? []);
        } else {
          setError((prev) => prev ?? String(timelineResult.reason));
        }
      })
      .finally(() => setLoading(false));
  }, []);

  const hasData = useMemo(() => projects.length > 0 || timeline.length > 0, [projects.length, timeline.length]);

  return (
    <div className="h-full flex bg-surface-1 text-zinc-100">
      <aside className="w-80 border-r border-border bg-surface-2/80 flex flex-col">
        <div className="px-4 py-4 border-b border-border">
          <h1 className="text-sm font-semibold tracking-wide">Project Map</h1>
          <p className="text-[11px] text-zinc-500 mt-1">Connected repositories</p>
        </div>

        <div className="flex-1 overflow-y-auto px-3 py-3 space-y-2">
          {loading && (
            <p className="text-[12px] text-zinc-500 px-2 py-1">Loading projects…</p>
          )}

          {!loading && projects.length === 0 && (
            <p className="text-[12px] text-zinc-500 px-2 py-1">No projects found.</p>
          )}

          {projects.map((project) => (
            <div
              key={project.path}
              title={project.path}
              className="rounded-lg border border-border bg-surface-3/70 px-3 py-2 hover:border-zinc-600 transition"
            >
              <div className="flex items-start gap-2">
                <p className="text-[13px] font-medium text-zinc-100 truncate flex-1">
                  {project.name || project.path.split("/").pop() || project.path}
                </p>
                {project.is_manual && <span className="text-[12px] leading-none">📌</span>}
              </div>
              <p className="text-[11px] text-zinc-500 truncate mt-1">{project.path}</p>
            </div>
          ))}
        </div>
      </aside>

      <main className="flex-1 min-w-0 flex flex-col">
        <div className="px-6 py-4 border-b border-border bg-surface-2/50">
          <h2 className="text-sm font-semibold tracking-wide">Memory Timeline</h2>
          <p className="text-[11px] text-zinc-500 mt-1">Latest 50 entries from Cortex memory</p>
        </div>

        <div className="flex-1 overflow-y-auto px-6 py-4 space-y-3">
          {loading && <p className="text-[12px] text-zinc-500">Loading timeline…</p>}

          {!loading && !hasData && (
            <p className="text-[12px] text-zinc-500">No memory entries yet.</p>
          )}

          {!loading && timeline.map((entry) => {
            const source = ideLabel(entry.source_ide);
            const stamp = entry.ts ?? entry.timestamp;
            return (
              <article
                key={entry.id}
                className="rounded-xl border border-border bg-surface-2 px-4 py-3 shadow-sm"
              >
                <div className="flex items-start justify-between gap-3">
                  <h3 className="text-[14px] font-semibold text-zinc-100 leading-5">
                    {entry.intent || "Untitled memory entry"}
                  </h3>
                  <span className="text-[11px] text-zinc-500 whitespace-nowrap">
                    {relativeTime(stamp)}
                  </span>
                </div>

                <p className="text-[12px] text-zinc-300 mt-2 leading-5">
                  {entry.decision || "No decision details provided."}
                </p>

                <div className="mt-3 flex items-center gap-2 text-[10px]">
                  <span className="px-2 py-0.5 rounded border border-accent/30 bg-accent/10 text-accent uppercase tracking-wide font-semibold">
                    {source}
                  </span>
                  {entry.project_path && (
                    <span className="text-zinc-500 truncate">{entry.project_path}</span>
                  )}
                </div>
              </article>
            );
          })}

          {!loading && error && (
            <p className="text-[12px] text-amber-400">Some data could not be loaded: {error}</p>
          )}
        </div>
      </main>
    </div>
  );
}
