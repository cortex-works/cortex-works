import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MemoryEntry } from "../types/memory";

interface DeviceGroup {
  key: string;
  machine: string;
  user: string;
  entries: MemoryEntry[];
  codebases: number;
  lastSeen: string;
}

function formatRelative(value: string) {
  const parsed = Date.parse(value);
  if (Number.isNaN(parsed)) return value;
  const diffMs = Date.now() - parsed;
  const diffHours = Math.floor(diffMs / 3_600_000);
  if (diffHours < 1) return "just now";
  if (diffHours < 24) return `${diffHours}h ago`;
  return `${Math.floor(diffHours / 24)}d ago`;
}

export default function ByDevicePage() {
  const [entries, setEntries] = useState<MemoryEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [query, setQuery] = useState("");

  useEffect(() => {
    const dedup = (all: MemoryEntry[]) => {
      const map = new Map<string, MemoryEntry>();
      for (const entry of all) {
        map.set(entry.session_id || entry.id, entry);
      }
      return [...map.values()].sort(
        (a, b) => new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime()
      );
    };

    Promise.allSettled([
      invoke<MemoryEntry[]>("get_memories", { limit: 300, since: null }),
      invoke<MemoryEntry[]>("get_memory_timeline", { limit: 300 }),
    ])
      .then(([journal, db]) => {
        const merged = dedup([
          ...(journal.status === "fulfilled" ? journal.value : []),
          ...(db.status === "fulfilled" ? db.value : []),
        ]);
        setEntries(merged);
      })
      .finally(() => setLoading(false));
  }, []);

  const grouped = useMemo(() => {
    const groups = new Map<string, DeviceGroup>();
    for (const entry of entries) {
      const machine = entry.machine_name || "unknown-machine";
      const user = entry.os_user || "unknown-user";
      const key = `${machine}::${user}`;
      if (!groups.has(key)) {
        groups.set(key, {
          key,
          machine,
          user,
          entries: [],
          codebases: 0,
          lastSeen: entry.timestamp,
        });
      }
      const group = groups.get(key)!;
      group.entries.push(entry);
      if (new Date(entry.timestamp).getTime() > new Date(group.lastSeen).getTime()) {
        group.lastSeen = entry.timestamp;
      }
    }

    return [...groups.values()]
      .map((group) => ({
        ...group,
        codebases: new Set(group.entries.map((entry) => entry.codebase)).size,
        entries: group.entries.sort(
          (a, b) => new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime()
        ),
      }))
      .filter((group) => {
        if (!query.trim()) return true;
        const haystack = `${group.machine} ${group.user} ${group.entries
          .flatMap((entry) => [entry.codebase, ...(entry.tags || [])])
          .join(" ")}`.toLowerCase();
        return haystack.includes(query.trim().toLowerCase());
      })
      .sort((a, b) => new Date(b.lastSeen).getTime() - new Date(a.lastSeen).getTime());
  }, [entries, query]);

  return (
    <div className="px-6 py-5 animate-fade-in">
      <div className="flex items-start justify-between gap-4 mb-6">
        <div>
          <h1 className="text-lg font-semibold text-zinc-100 mb-0.5">By Device</h1>
          <p className="text-[13px] text-zinc-500">
            Memory activity grouped by machine hostname and OS user.
          </p>
        </div>
        <input
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder="Filter by machine, user, codebase, or tag"
          className="w-72 px-3 py-2 rounded-lg bg-surface-2 border border-border text-[12px] text-zinc-200 focus:outline-none focus:border-accent"
        />
      </div>

      {loading ? (
        <p className="text-[13px] text-zinc-500">Loading device activity…</p>
      ) : grouped.length === 0 ? (
        <div className="rounded-xl bg-surface-2 border border-border px-5 py-8 text-center text-[13px] text-zinc-500">
          No device activity found.
        </div>
      ) : (
        <div className="grid grid-cols-1 xl:grid-cols-2 gap-4">
          {grouped.map((group) => (
            <div key={group.key} className="rounded-xl bg-surface-2 border border-border p-4">
              <div className="flex items-start justify-between gap-3 mb-4">
                <div>
                  <h2 className="text-[14px] font-semibold text-zinc-100">{group.machine}</h2>
                  <p className="text-[12px] text-zinc-500 mt-0.5">user: {group.user}</p>
                </div>
                <span className="text-[11px] text-zinc-600">last seen {formatRelative(group.lastSeen)}</span>
              </div>

              <div className="grid grid-cols-3 gap-2 mb-4 text-[11px]">
                <div className="rounded-lg bg-surface-3 border border-border px-3 py-2">
                  <span className="text-zinc-500">Entries</span>
                  <p className="text-zinc-200 font-mono mt-1">{group.entries.length}</p>
                </div>
                <div className="rounded-lg bg-surface-3 border border-border px-3 py-2">
                  <span className="text-zinc-500">Codebases</span>
                  <p className="text-zinc-200 font-mono mt-1">{group.codebases}</p>
                </div>
                <div className="rounded-lg bg-surface-3 border border-border px-3 py-2">
                  <span className="text-zinc-500">Models</span>
                  <p className="text-zinc-200 font-mono mt-1">
                    {new Set(group.entries.map((entry) => entry.agent_model).filter(Boolean)).size}
                  </p>
                </div>
              </div>

              <div className="space-y-2">
                {group.entries.slice(0, 6).map((entry) => (
                  <div key={entry.id} className="rounded-lg bg-surface-3 border border-border px-3 py-2">
                    <div className="flex items-center justify-between gap-3 mb-1">
                      <span className="text-[12px] text-zinc-200 truncate">{entry.intent}</span>
                      <span className="text-[10px] text-zinc-600 shrink-0">
                        {new Date(entry.timestamp).toLocaleString()}
                      </span>
                    </div>
                    <div className="flex items-center gap-2 text-[10px] text-zinc-500 flex-wrap">
                      <span>{entry.codebase}</span>
                      <span>{entry.ide}</span>
                      {entry.agent_model && <span>{entry.agent_model}</span>}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
