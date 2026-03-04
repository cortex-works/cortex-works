import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Snapshot = {
  project_path: string;
  name: string;
  memory_entries: number;
  file_count: number;
  symbol_count: number;
  rule_count: number;
  last_activity: string | null;
  status: string;
};

type AgentRule = {
  id: string;
  scope: string;
  rule: string;
  ts: string;
};

type MemoryRow = {
  id: string;
  codebase: string;
  ide: string;
  timestamp: string;
  decision: string;
};

const IconSparkle = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M8 1.5l1.2 3.3 3.3 1.2-3.3 1.2L8 10.5l-1.2-3.3-3.3-1.2 3.3-1.2L8 1.5z" />
  </svg>
);

function rel(ts: string | null) {
  if (!ts) return "Never";
  const t = Date.parse(ts);
  if (Number.isNaN(t)) return "Unknown";
  const d = Date.now() - t;
  if (d < 60_000) return "just now";
  if (d < 3_600_000) return `${Math.floor(d / 60_000)} min ago`;
  if (d < 86_400_000) return `${Math.floor(d / 3_600_000)} hr ago`;
  return `${Math.floor(d / 86_400_000)} day ago`;
}

export default function AstOverviewPage() {
  const [snapshots, setSnapshots] = useState<Snapshot[]>([]);
  const [rules, setRules] = useState<AgentRule[]>([]);
  const [timeline, setTimeline] = useState<MemoryRow[]>([]);

  useEffect(() => {
    invoke<Snapshot[]>("get_codebase_sync_snapshot").then(setSnapshots).catch(() => setSnapshots([]));
    invoke<AgentRule[]>("list_agent_rules").then(setRules).catch(() => setRules([]));
    invoke<MemoryRow[]>("get_memory_timeline", { limit: 12 }).then(setTimeline).catch(() => setTimeline([]));
  }, []);

  const totalRules = useMemo(() => snapshots.reduce((acc, s) => acc + s.rule_count, 0), [snapshots]);
  const managedCodebases = snapshots.length;
  const lastSync = useMemo(() => {
    const sorted = [...snapshots].sort((a, b) => Date.parse(b.last_activity ?? "") - Date.parse(a.last_activity ?? ""));
    return sorted[0]?.last_activity ?? null;
  }, [snapshots]);

  return (
    <div className="flex-1 overflow-y-auto px-8 py-7 min-h-0">
      <div className="flex items-center gap-2.5 mb-7">
        <span className="text-violet-400"><IconSparkle /></span>
        <div>
          <h1 className="text-xl font-semibold text-zinc-100 tracking-tight">AST Overview</h1>
          <p className="mt-0.5 text-[12px] text-zinc-500">Live summary from CortexSync + rules store.</p>
        </div>
      </div>

      <div className="grid grid-cols-3 gap-4 mb-8">
        <Metric title="Total Global Rules" value={String(totalRules || rules.length)} sub="from agent_rules" accent="text-violet-400" />
        <Metric title="Managed Codebases" value={String(managedCodebases)} sub="with sync snapshot" accent="text-sky-400" />
        <Metric title="Last Sync Activity" value={rel(lastSync)} sub="latest codebase activity" accent="text-emerald-400" />
      </div>

      <div className="grid grid-cols-[1fr_320px] gap-6">
        <div className="bg-surface-2 border border-border rounded-xl px-5 py-4">
          <div className="flex items-center justify-between mb-3">
            <h2 className="text-[13px] font-semibold text-zinc-300">Recent Activity</h2>
            <span className="text-[10px] text-zinc-700 uppercase tracking-wider">Live</span>
          </div>
          {timeline.length === 0 ? (
            <p className="text-[12px] text-zinc-600">No activity yet.</p>
          ) : (
            <div>
              {timeline.map((item) => (
                <div key={item.id} className="flex items-start gap-3 py-2.5 border-b border-border/50 last:border-0">
                  <div className="flex-1 min-w-0">
                    <p className="text-[12px] text-zinc-300 leading-snug truncate">{item.decision || "(no decision)"}</p>
                    <div className="flex items-center gap-2 mt-1 flex-wrap">
                      <span className="text-[10px] font-medium text-zinc-600 bg-surface-3 border border-border px-1.5 py-0.5 rounded">{item.codebase}</span>
                      <span className="text-[10px] text-zinc-600">{item.ide}</span>
                    </div>
                  </div>
                  <span className="shrink-0 text-[10px] text-zinc-700 whitespace-nowrap pt-0.5">{rel(item.timestamp)}</span>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="bg-surface-2 border border-border rounded-xl px-5 py-4 h-fit">
          <div className="flex items-center justify-between mb-4">
            <h2 className="text-[13px] font-semibold text-zinc-300">Codebase Status</h2>
            <span className="text-[10px] text-zinc-700 uppercase tracking-wider">Live</span>
          </div>
          <div className="flex flex-col gap-3">
            {snapshots.slice(0, 8).map((s) => (
              <div key={s.project_path} className="flex items-center justify-between">
                <span className="text-[12px] text-zinc-400 truncate pr-2">{s.name}</span>
                <span className="text-[11px] text-zinc-500">{s.status}</span>
              </div>
            ))}
            {snapshots.length === 0 && <p className="text-[12px] text-zinc-600">No codebase data.</p>}
          </div>
        </div>
      </div>
    </div>
  );
}

function Metric({ title, value, sub, accent }: { title: string; value: string; sub: string; accent: string }) {
  return (
    <div className="flex items-start gap-4 px-5 py-4 rounded-xl border border-border bg-surface-2 shadow-card-hover">
      <div className="min-w-0">
        <p className="text-[11px] font-semibold uppercase tracking-widest text-zinc-500">{title}</p>
        <p className={`mt-0.5 text-2xl font-bold tracking-tight ${accent}`}>{value}</p>
        <p className="mt-0.5 text-[11px] text-zinc-600">{sub}</p>
      </div>
    </div>
  );
}
