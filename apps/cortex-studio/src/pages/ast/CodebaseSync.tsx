import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type SyncStatus = "Local Only" | "Synced" | "Stale";

interface CodebaseEntry {
  project_path: string;
  name: string;
  memory_entries: number;
  file_count: number;
  symbol_count: number;
  rule_count: number;
  last_activity: string | null;
  status: SyncStatus;
}

const STATUS_STYLE: Record<SyncStatus, { dot: string; badge: string }> = {
  "Synced": { dot: "bg-emerald-400", badge: "bg-emerald-500/15 text-emerald-400 border-emerald-500/25" },
  "Stale": { dot: "bg-amber-400", badge: "bg-amber-500/15 text-amber-400 border-amber-500/25" },
  "Local Only": { dot: "bg-zinc-500", badge: "bg-zinc-700/40 text-zinc-500 border-zinc-700/50" },
};

const IconRefresh = ({ spin = false }: { spin?: boolean }) => (
  <svg className={`w-3.5 h-3.5 ${spin ? "animate-spin" : ""}`} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
    <path d="M1.5 5a6 6 0 0 1 11-1.5" />
    <path d="M14.5 11a6 6 0 0 1-11 1.5" />
    <path d="M12.5 3l1 2.5-2.5.5" />
    <path d="M3.5 13l-1-2.5 2.5-.5" />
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

function formatLastActivity(ts: string | null) {
  if (!ts) return "Never";
  const parsed = Date.parse(ts);
  if (Number.isNaN(parsed)) return "Unknown";
  const diffMs = Date.now() - parsed;
  if (diffMs < 60_000) return "just now";
  if (diffMs < 3_600_000) return `${Math.floor(diffMs / 60_000)} min ago`;
  if (diffMs < 86_400_000) return `${Math.floor(diffMs / 3_600_000)} hr ago`;
  return `${Math.floor(diffMs / 86_400_000)} day ago`;
}

function CodebaseRow({ entry, onRefresh }: { entry: CodebaseEntry; onRefresh: () => void }) {
  const style = STATUS_STYLE[entry.status];

  return (
    <div className="group flex items-center gap-4 px-5 py-4 bg-surface-2 border border-border rounded-xl hover:border-zinc-600 transition-colors shadow-card-hover">
      <div className="shrink-0 w-8 h-8 flex items-center justify-center rounded-lg bg-surface-3 border border-border text-zinc-500 group-hover:text-accent group-hover:border-accent/30 group-hover:bg-accent/10 transition-colors">
        <IconFolder />
      </div>

      <div className="min-w-0 w-56 shrink-0">
        <p className="text-[13px] font-semibold text-zinc-200 truncate">{entry.name}</p>
        <p className="text-[10px] text-zinc-700 font-mono truncate mt-0.5">{entry.project_path}</p>
      </div>

      <div className="flex-1 grid grid-cols-4 gap-4">
        <Metric label="Memories" value={entry.memory_entries} />
        <Metric label="Indexed files" value={entry.file_count} />
        <Metric label="Symbols" value={entry.symbol_count} />
        <Metric label="Rules" value={entry.rule_count} />
      </div>

      <div className="shrink-0 w-36 flex flex-col items-start gap-1">
        <div className={`flex items-center gap-1.5 text-[11px] font-semibold px-2 py-0.5 rounded border ${style.badge}`}>
          <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${style.dot}`} />
          {entry.status}
        </div>
        <p className="text-[10px] text-zinc-700 pl-0.5">Last: {formatLastActivity(entry.last_activity)}</p>
      </div>

      <div className="shrink-0 w-32 flex justify-end">
        <button
          onClick={onRefresh}
          className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-[11px] font-medium transition-colors bg-surface-3 border-border text-zinc-400 hover:text-accent hover:border-accent/30 hover:bg-accent/10"
        >
          <IconRefresh />
          Refresh
        </button>
      </div>
    </div>
  );
}

function Metric({ label, value }: { label: string; value: number }) {
  return (
    <div className="text-center">
      <p className="text-[18px] font-bold text-zinc-300 tabular-nums leading-none">{value}</p>
      <p className="text-[10px] text-zinc-700 mt-1">{label}</p>
    </div>
  );
}

export default function CodebaseSyncPage() {
  const [entries, setEntries] = useState<CodebaseEntry[]>([]);
  const [loading, setLoading] = useState(true);

  const load = async () => {
    setLoading(true);
    try {
      const res = await invoke<CodebaseEntry[]>("get_codebase_sync_snapshot");
      setEntries(res ?? []);
    } catch {
      setEntries([]);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    load();
  }, []);

  const synced = useMemo(() => entries.filter((e) => e.status === "Synced").length, [entries]);
  const stale = useMemo(() => entries.filter((e) => e.status === "Stale").length, [entries]);
  const localOnly = useMemo(() => entries.filter((e) => e.status === "Local Only").length, [entries]);
  const totalRules = useMemo(() => entries.reduce((sum, e) => sum + e.rule_count, 0), [entries]);

  return (
    <div className="flex-1 overflow-y-auto px-8 py-7 min-h-0">
      <div className="flex items-center justify-between mb-6">
        <div className="flex items-center gap-2.5">
          <span className="text-sky-400"><IconBrainCircuit /></span>
          <div>
            <h1 className="text-xl font-semibold text-zinc-100 tracking-tight">Codebase Sync</h1>
            <p className="mt-0.5 text-[12px] text-zinc-500">Live status from project map + memory timeline + code index.</p>
          </div>
        </div>
        <button
          onClick={load}
          className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-[11px] font-medium transition-colors bg-surface-3 border-border text-zinc-400 hover:text-accent hover:border-accent/30 hover:bg-accent/10"
        >
          <IconRefresh spin={loading} />
          Reload
        </button>
      </div>

      <div className="flex items-center gap-5 mb-6 px-4 py-3 bg-surface-2 border border-border rounded-xl">
        <Stat label="Total Codebases" value={entries.length.toString()} color="text-zinc-300" />
        <div className="w-px h-8 bg-border" />
        <Stat label="Synced" value={synced.toString()} color="text-emerald-400" />
        <Stat label="Stale" value={stale.toString()} color="text-amber-400" />
        <Stat label="Local Only" value={localOnly.toString()} color="text-zinc-500" />
        <div className="w-px h-8 bg-border ml-auto" />
        <Stat label="Total Rules" value={totalRules.toString()} color="text-violet-400" />
      </div>

      {loading ? (
        <div className="text-[12px] text-zinc-500">Loading sync snapshot…</div>
      ) : entries.length === 0 ? (
        <div className="text-[12px] text-zinc-500">No synced codebase data yet.</div>
      ) : (
        <div className="flex flex-col gap-3">
          {entries.map((entry) => (
            <CodebaseRow key={entry.project_path} entry={entry} onRefresh={load} />
          ))}
        </div>
      )}
    </div>
  );
}

function Stat({ label, value, color }: { label: string; value: string; color: string }) {
  return (
    <div className="flex flex-col items-center gap-0.5">
      <span className={`text-lg font-bold tabular-nums leading-none ${color}`}>{value}</span>
      <span className="text-[10px] text-zinc-700 whitespace-nowrap">{label}</span>
    </div>
  );
}
