import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import AddMemoryModal from "../components/AddMemoryModal";
import FilterBar from "../components/FilterBar";
import MemoryCard from "../components/MemoryCard";
import { FilterState, MemoryEntry } from "../types/memory";

const API = "http://127.0.0.1:47474";

// ─────────────────────────────────────────────────────────────────────────────
// FeedItem — compact single-line view for the feed mode
// ─────────────────────────────────────────────────────────────────────────────

const IDE_BADGE: Record<string, string> = {
  vscode:   "bg-blue-500/10 text-blue-400 border-blue-500/20",
  cursor:   "bg-purple-500/10 text-purple-400 border-purple-500/20",
  claude:   "bg-amber-500/10 text-amber-400 border-amber-500/20",
  windsurf: "bg-teal-500/10 text-teal-400 border-teal-500/20",
};

function FeedItem({ entry }: { entry: MemoryEntry }) {
  const badgeClass = IDE_BADGE[entry.ide] ?? "bg-zinc-500/10 text-zinc-400 border-zinc-500/20";
  const timeStr = new Date(entry.timestamp).toLocaleTimeString("en-US", {
    hour: "2-digit",
    minute: "2-digit",
  });
  return (
    <div className="flex items-start gap-3 py-2.5 px-1 border-b border-border/50 last:border-0">
      <div className="mt-1.5 w-1.5 h-1.5 rounded-full bg-accent/40 flex-shrink-0" />
      <div className="flex-1 min-w-0">
        <p className="text-[13px] text-zinc-200 leading-5 line-clamp-2">{entry.intent}</p>
        <div className="flex items-center gap-2 mt-1">
          <span className={`inline-flex items-center px-1.5 py-px rounded text-[10px] font-medium border ${badgeClass}`}>
            {entry.ide}
          </span>
          <span className="text-[11px] text-zinc-600 truncate">{entry.codebase}</span>
          <span className="ml-auto text-[11px] text-zinc-600 font-mono flex-shrink-0">{timeStr}</span>
        </div>
      </div>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

function dayLabel(iso: string): string {
  const d = new Date(iso);
  const today = new Date();
  const yesterday = new Date(today);
  yesterday.setDate(yesterday.getDate() - 1);

  const sameDay = (a: Date, b: Date) =>
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate();

  if (sameDay(d, today)) return "Today";
  if (sameDay(d, yesterday)) return "Yesterday";
  return d.toLocaleDateString("en-US", { weekday: "long", month: "short", day: "numeric" });
}

function filterEntries(entries: MemoryEntry[], f: FilterState): MemoryEntry[] {
  return entries.filter((e) => {
    if (f.codebase && e.codebase !== f.codebase) return false;
    if (f.ide && e.ide !== f.ide) return false;
    if (f.tags.size > 0 && ![...f.tags].every((t) => e.tags.includes(t)))
      return false;
    if (f.query) {
      const q = f.query.toLowerCase();
      if (
        !e.intent.toLowerCase().includes(q) &&
        !e.decision.toLowerCase().includes(q) &&
        !e.tags.some((t) => t.includes(q))
      )
        return false;
    }
    return true;
  });
}

/** Group entries by calendar day label (newest first). */
function groupByDay(
  entries: MemoryEntry[]
): { day: string; entries: MemoryEntry[] }[] {
  const map = new Map<string, MemoryEntry[]>();
  for (const e of entries) {
    const label = dayLabel(e.timestamp);
    if (!map.has(label)) map.set(label, []);
    map.get(label)!.push(e);
  }
  return [...map.entries()].map(([day, entries]) => ({ day, entries }));
}

// ─────────────────────────────────────────────────────────────────────────────
// TimelinePage
// ─────────────────────────────────────────────────────────────────────────────

const DEFAULT_FILTER: FilterState = {
  codebase: null,
  ide: null,
  tags: new Set(),
  query: "",
};

export default function TimelinePage() {
  const [filter, setFilter]   = useState<FilterState>(DEFAULT_FILTER);
  const [entries, setEntries]  = useState<MemoryEntry[]>([]);
  const [loading, setLoading]  = useState(true);
  const [showAddModal, setShowAddModal] = useState(false);
  const [viewMode, setViewMode] = useState<"cards" | "feed">("cards");

  // Track entries that have been manually edited this session (persisted to localStorage).
  const [editedIds, setEditedIds] = useState<Set<string>>(() => {
    try {
      return new Set<string>(JSON.parse(localStorage.getItem("cortex-sync:humanEdited") ?? "[]"));
    } catch {
      return new Set<string>();
    }
  });

  // Persist editedIds to localStorage whenever it changes.
  useEffect(() => {
    localStorage.setItem("cortex-sync:humanEdited", JSON.stringify([...editedIds]));
  }, [editedIds]);

  useEffect(() => {
    // Load from both sources in parallel: JSONL file (get_memories) and
    // SQLite mirror (get_memory_timeline).  Merge and deduplicate by
    // session_id | id so the user sees a complete, non-duplicate feed.
    const dedup = (all: MemoryEntry[]): MemoryEntry[] => {
      const map = new Map<string, MemoryEntry>();
      const oldestFirst = [...all].sort(
        (a, b) => new Date(a.timestamp).getTime() - new Date(b.timestamp).getTime()
      );
      for (const e of oldestFirst) map.set(e.session_id || e.id, e);
      return [...map.values()].sort(
        (a, b) => new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime()
      );
    };

    Promise.allSettled([
      invoke<MemoryEntry[]>("get_memories", { limit: 200, since: null }),
      invoke<MemoryEntry[]>("get_memory_timeline", { limit: 200 }),
    ]).then(([journalResult, dbResult]) => {
      const journal = journalResult.status === "fulfilled" ? journalResult.value : [];
      const db      = dbResult.status      === "fulfilled" ? dbResult.value      : [];
      const merged  = dedup([...journal, ...db]);
      if (merged.length > 0) setEntries(merged);
    }).finally(() => setLoading(false));

    // Live push via SSE — daemon broadcasts every write_entry() call.
    const es = new EventSource("http://127.0.0.1:47474/api/memory/stream");
    es.onmessage = (ev) => {
      try {
        const entry: MemoryEntry = JSON.parse(ev.data);
        setEntries((prev) => {
          const map = new Map<string, MemoryEntry>();
          // Sort oldest first so newer entries overwrite older ones in the map
          const oldestFirst = [...prev].sort(
            (a, b) => new Date(a.timestamp).getTime() - new Date(b.timestamp).getTime()
          );
          for (const e of oldestFirst) {
            const key = e.session_id || e.id;
            map.set(key, e);
          }
          const newKey = entry.session_id || entry.id;
          map.set(newKey, entry);
          return [...map.values()].sort(
            (a, b) =>
              new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime()
          );
        });
      } catch {
        // Malformed event — ignore.
      }
    };
    es.onerror = () => {
      // EventSource reconnects automatically; no user action needed.
    };
    return () => es.close();
  }, []);

  // ── CRUD handlers ───────────────────────────────────────────────────────

  const handleEdit = useCallback(async (id: string, intent: string, decision: string) => {
    const res = await fetch(`${API}/api/memory/${id}`, {
      method:  "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ intent, decision }),
    });
    if (!res.ok) throw new Error(await res.text().catch(() => res.statusText));
    setEntries(prev => prev.map(e => e.id === id ? { ...e, intent, decision } : e));
    setEditedIds(prev => new Set([...prev, id]));
  }, []);

  const handleDelete = useCallback(async (id: string) => {
    const res = await fetch(`${API}/api/memory/${id}`, { method: "DELETE" });
    if (!res.ok) throw new Error(await res.text().catch(() => res.statusText));
    setEntries(prev => prev.filter(e => e.id !== id));
  }, []);

  function handleFilterChange(next: Partial<FilterState>) {
    setFilter((prev) => ({ ...prev, ...next }));
  }

  // Derive available filter options from live data.
  const allCodebases = useMemo(
    () => [...new Set(entries.map((e) => e.codebase))].sort(),
    [entries]
  );
  const allTags = useMemo(
    () => [...new Set(entries.flatMap((e) => e.tags))].sort(),
    [entries]
  );

  // Sort newest first, then apply active filters.
  const sorted = useMemo(
    () =>
      [...entries].sort(
        (a, b) => new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime()
      ),
    [entries]
  );

  const filtered = useMemo(
    () => filterEntries(sorted, filter),
    [sorted, filter]
  );

  const grouped = useMemo(() => groupByDay(filtered), [filtered]);

  return (
    <div className="flex flex-col h-full">
      {/* ── Page header ────────────────────────────────────────────────── */}
      <div className="px-6 pt-5 pb-3 flex items-start justify-between gap-4">
        <div>
          <h1 className="text-lg font-semibold text-zinc-100 leading-6">
            Memory Timeline
          </h1>
          <p className="text-[13px] text-zinc-500 mt-0.5">
            Full history of AI-assisted decisions captured across all sessions.
          </p>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          {/* View mode toggle */}
          <div className="flex items-center border border-border rounded-lg overflow-hidden">
            <button
              onClick={() => setViewMode("cards")}
              title="Card view"
              className={`px-2.5 py-1.5 text-[11px] font-medium transition ${
                viewMode === "cards"
                  ? "bg-accent/20 text-accent"
                  : "text-zinc-500 hover:text-zinc-300 hover:bg-surface-3"
              }`}
            >
              <svg className="w-3.5 h-3.5" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5">
                <rect x="1" y="1" width="5" height="5" rx="1" />
                <rect x="8" y="1" width="5" height="5" rx="1" />
                <rect x="1" y="8" width="5" height="5" rx="1" />
                <rect x="8" y="8" width="5" height="5" rx="1" />
              </svg>
            </button>
            <button
              onClick={() => setViewMode("feed")}
              title="Feed view"
              className={`px-2.5 py-1.5 text-[11px] font-medium transition ${
                viewMode === "feed"
                  ? "bg-accent/20 text-accent"
                  : "text-zinc-500 hover:text-zinc-300 hover:bg-surface-3"
              }`}
            >
              <svg className="w-3.5 h-3.5" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5">
                <line x1="3" y1="3" x2="11" y2="3" strokeLinecap="round" />
                <line x1="3" y1="7" x2="11" y2="7" strokeLinecap="round" />
                <line x1="3" y1="11" x2="11" y2="11" strokeLinecap="round" />
              </svg>
            </button>
          </div>

          <button
            onClick={() => setShowAddModal(true)}
            className="flex items-center gap-1.5 text-[13px] font-medium px-3 py-1.5 rounded-lg bg-accent text-white hover:bg-accent/80 active:scale-95 transition-all"
          >
            <span className="text-[16px] leading-none font-light">+</span>
            Add Memory
          </button>
        </div>
      </div>

      {/* ── Add Memory Modal ─────────────────────────────────────────────── */}
      {showAddModal && (
        <AddMemoryModal
          codebases={allCodebases}
          onSuccess={() => {}}
          onClose={() => setShowAddModal(false)}
        />
      )}

      {/* ── Filter bar ─────────────────────────────────────────────────── */}
      <FilterBar
        filter={filter}
        onFilterChange={handleFilterChange}
        totalCount={sorted.length}
        filteredCount={filtered.length}
        codebases={allCodebases}
        tags={allTags}
      />

      {/* ── Timeline list ──────────────────────────────────────────────── */}
      <div className={`flex-1 overflow-y-auto px-6 py-4 animate-fade-in ${
        viewMode === "cards" ? "space-y-6" : ""
      }`}>
        {loading ? (
          <div className="flex items-center justify-center h-40 text-zinc-600 gap-2 text-sm">
            <span className="w-1.5 h-1.5 rounded-full bg-accent animate-pulse-slow" />
            Loading memory…
          </div>
        ) : grouped.length === 0 ? (
          <div className="flex flex-col items-center justify-center h-40 text-zinc-600 gap-2">
            <svg className="w-8 h-8" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
              <circle cx="11" cy="11" r="7" />
              <path d="M21 21l-4-4" strokeLinecap="round" />
            </svg>
            <p className="text-sm">No entries match these filters.</p>
          </div>
        ) : viewMode === "feed" ? (
          // ── Feed mode: compact dense list, no day grouping ───────────
          <div className="rounded-xl border border-border bg-surface-1 divide-y divide-transparent px-2">
            {filtered.map((entry) => (
              <FeedItem key={entry.id} entry={entry} />
            ))}
          </div>
        ) : (
          // ── Card mode: grouped by day ─────────────────────────────────
          grouped.map(({ day, entries }) => (
            <section key={day}>
              {/* Day separator */}
              <div className="flex items-center gap-3 mb-3">
                <span className="text-[12px] font-semibold text-zinc-300 tracking-tight">
                  {day}
                </span>
                <div className="flex-1 h-px bg-border" />
                <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-surface-3 text-zinc-500 border border-border">
                  {entries.length} {entries.length === 1 ? "entry" : "entries"}
                </span>
              </div>

              {/* Cards */}
              <div className="space-y-2">
                {entries.map((entry) => (
                  <MemoryCard
                    key={entry.id}
                    entry={entry}
                    onTagClick={(tag) => {
                      const next = new Set(filter.tags);
                      next.has(tag) ? next.delete(tag) : next.add(tag);
                      handleFilterChange({ tags: next });
                    }}
                    onEdit={handleEdit}
                    onDelete={handleDelete}
                    isHumanEdited={editedIds.has(entry.id)}
                  />
                ))}
              </div>
            </section>
          ))
        )}
      </div>
    </div>
  );
}
