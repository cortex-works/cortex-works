import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface ToolStat {
  tool: string;
  calls: number;
  sessions: number;
  codebases: number;
  last_used_at: string | null;
}

interface ToolStatsSummary {
  tool_count: number;
  total_calls: number;
  total_sessions: number;
  total_codebases: number;
  stats: ToolStat[];
}

function formatTimestamp(value: string | null) {
  if (!value) return "No recent usage";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return date.toLocaleString();
}

export default function ToolStatsPage() {
  const [summary, setSummary] = useState<ToolStatsSummary | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    setLoading(true);
    invoke<ToolStatsSummary>("get_tool_stats")
      .then((result) => {
        if (active) {
          setSummary(result);
          setError(null);
        }
      })
      .catch((err) => {
        if (active) setError(String(err));
      })
      .finally(() => {
        if (active) setLoading(false);
      });

    return () => {
      active = false;
    };
  }, []);

  const maxCalls = Math.max(1, ...(summary?.stats.map((stat) => stat.calls) ?? [1]));

  return (
    <div className="px-6 py-5 animate-fade-in">
      <h1 className="text-lg font-semibold text-zinc-100 mb-1">Tool Stats</h1>
      <p className="text-[13px] text-zinc-500 mb-6">
        Aggregated MCP and agent tool usage derived from the persisted memory journal.
      </p>

      {loading ? (
        <p className="text-[13px] text-zinc-500">Loading tool activity…</p>
      ) : error ? (
        <p className="text-[13px] text-red-400">{error}</p>
      ) : !summary || summary.stats.length === 0 ? (
        <p className="text-[13px] text-zinc-500">No recorded tool activity yet.</p>
      ) : (
        <>
          <div className="grid grid-cols-1 md:grid-cols-4 gap-3 mb-5 max-w-4xl">
            <div className="rounded-xl bg-surface-2 border border-border px-4 py-3">
              <p className="text-[11px] uppercase tracking-wider text-zinc-600">Tools</p>
              <p className="text-xl font-semibold text-zinc-100 mt-1">{summary.tool_count}</p>
            </div>
            <div className="rounded-xl bg-surface-2 border border-border px-4 py-3">
              <p className="text-[11px] uppercase tracking-wider text-zinc-600">Calls</p>
              <p className="text-xl font-semibold text-zinc-100 mt-1">{summary.total_calls.toLocaleString()}</p>
            </div>
            <div className="rounded-xl bg-surface-2 border border-border px-4 py-3">
              <p className="text-[11px] uppercase tracking-wider text-zinc-600">Sessions</p>
              <p className="text-xl font-semibold text-zinc-100 mt-1">{summary.total_sessions.toLocaleString()}</p>
            </div>
            <div className="rounded-xl bg-surface-2 border border-border px-4 py-3">
              <p className="text-[11px] uppercase tracking-wider text-zinc-600">Codebases</p>
              <p className="text-xl font-semibold text-zinc-100 mt-1">{summary.total_codebases.toLocaleString()}</p>
            </div>
          </div>

          <div className="max-w-4xl space-y-2">
            {summary.stats.map((stat) => {
              const pct = Math.round((stat.calls / maxCalls) * 100);
              return (
                <div key={stat.tool} className="rounded-lg bg-surface-2 border border-border px-4 py-3">
                  <div className="flex items-start justify-between gap-4 mb-2">
                    <div>
                      <span className="text-[12px] font-mono text-zinc-200">{stat.tool}</span>
                      <p className="text-[11px] text-zinc-600 mt-1">Last used: {formatTimestamp(stat.last_used_at)}</p>
                    </div>
                    <div className="flex items-center gap-4 text-[11px] font-mono text-zinc-500 shrink-0">
                      <span>{stat.calls} calls</span>
                      <span>{stat.sessions} sessions</span>
                      <span>{stat.codebases} codebases</span>
                    </div>
                  </div>
                  <div className="h-1.5 w-full rounded-full bg-surface-4 overflow-hidden">
                    <div
                      className="h-full rounded-full bg-accent/70 transition-all duration-500"
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                </div>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}