import { FormEvent, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import MemoryCard from "../components/MemoryCard";
import { MemoryEntry } from "../types/memory";

type CortexSyncEventDetail = {
  type: string;
  action?: string;
  id?: string | null;
  project_path?: string | null;
};

export default function BrainPage() {
  const [entries, setEntries] = useState<MemoryEntry[]>([]);
  const [queryInput, setQueryInput] = useState("");
  const [activeQuery, setActiveQuery] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [refreshNonce, setRefreshNonce] = useState(0);

  useEffect(() => {
    const onSyncEvent = (event: Event) => {
      const detail = (event as CustomEvent<CortexSyncEventDetail>).detail;
      if (detail?.type === "memory_updated") {
        setRefreshNonce((current) => current + 1);
      }
    };

    window.addEventListener("cortex-sync-event", onSyncEvent as EventListener);
    return () => {
      window.removeEventListener("cortex-sync-event", onSyncEvent as EventListener);
    };
  }, []);

  useEffect(() => {
    let cancelled = false;

    async function load() {
      setLoading(true);
      setError(null);
      try {
        const next = await invoke<MemoryEntry[]>("get_memory_entries", {
          query: activeQuery || null,
        });
        if (!cancelled) {
          setEntries(next);
        }
      } catch (err) {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
          setEntries([]);
        }
      } finally {
        if (!cancelled) {
          setLoading(false);
        }
      }
    }

    load();
    return () => {
      cancelled = true;
    };
  }, [activeQuery, refreshNonce]);

  async function handleDelete(id: string) {
    await invoke<boolean>("delete_memory_entry", { id });
    setEntries((current) => current.filter((entry) => entry.id !== id));
  }

  function handleSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setActiveQuery(queryInput.trim());
  }

  const codebaseCount = new Set(entries.map((entry) => entry.codebase)).size;
  const manualCount = entries.filter((entry) => entry.is_manual).length;

  return (
    <div className="min-h-full bg-surface-0 text-zinc-100">
      <div className="border-b border-border bg-surface-1/90 backdrop-blur px-6 py-5">
        <div className="flex flex-col gap-4 lg:flex-row lg:items-end lg:justify-between">
          <div>
            <h1 className="text-xl font-semibold tracking-tight">Brain</h1>
            <p className="mt-1 text-[13px] text-zinc-500 max-w-2xl">
              Semantic retrieval over captured engineering memory using the journal vector store.
            </p>
          </div>

          <form onSubmit={handleSearch} className="flex w-full max-w-2xl gap-2">
            <input
              value={queryInput}
              onChange={(event) => setQueryInput(event.target.value)}
              placeholder="Search auth migration, grpc, indexer, project path..."
              className="flex-1 rounded-xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] text-zinc-100 placeholder:text-zinc-600 focus:border-accent/50 focus:outline-none"
            />
            <button
              type="submit"
              className="rounded-xl bg-accent px-4 py-2.5 text-[13px] font-medium text-white transition hover:bg-accent/85"
            >
              Search
            </button>
            <button
              type="button"
              onClick={() => {
                setQueryInput("");
                setActiveQuery("");
              }}
              className="rounded-xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] text-zinc-300 transition hover:bg-surface-3"
            >
              Clear
            </button>
          </form>
        </div>

        <div className="mt-4 grid gap-3 md:grid-cols-3">
          <div className="rounded-2xl border border-border bg-surface-2 px-4 py-3">
            <p className="text-[11px] uppercase tracking-[0.18em] text-zinc-500">Visible Memories</p>
            <p className="mt-2 text-2xl font-semibold text-zinc-100">{entries.length}</p>
          </div>
          <div className="rounded-2xl border border-border bg-surface-2 px-4 py-3">
            <p className="text-[11px] uppercase tracking-[0.18em] text-zinc-500">Codebases</p>
            <p className="mt-2 text-2xl font-semibold text-zinc-100">{codebaseCount}</p>
          </div>
          <div className="rounded-2xl border border-border bg-surface-2 px-4 py-3">
            <p className="text-[11px] uppercase tracking-[0.18em] text-zinc-500">Manual Entries</p>
            <p className="mt-2 text-2xl font-semibold text-zinc-100">{manualCount}</p>
          </div>
        </div>
      </div>

      <div className="px-6 py-5">
        <div className="mb-4 flex items-center justify-between gap-3">
          <div>
            <h2 className="text-sm font-semibold text-zinc-200">
              {activeQuery ? `Results for \"${activeQuery}\"` : "Latest Memory Surface"}
            </h2>
            <p className="mt-1 text-[12px] text-zinc-500">
              {activeQuery
                ? "Semantic matches from cortex-db journal vectors."
                : "Most recent journal memories, ready for inspection or deletion."}
            </p>
          </div>
        </div>

        {loading && (
          <div className="rounded-2xl border border-border bg-surface-1 px-5 py-6 text-[13px] text-zinc-500">
            Loading memory entries...
          </div>
        )}

        {!loading && error && (
          <div className="rounded-2xl border border-red-500/20 bg-red-500/5 px-5 py-4 text-[13px] text-red-300">
            {error}
          </div>
        )}

        {!loading && !error && entries.length === 0 && (
          <div className="rounded-2xl border border-border bg-surface-1 px-5 py-8 text-center">
            <p className="text-[14px] font-medium text-zinc-200">No memories matched.</p>
            <p className="mt-1 text-[12px] text-zinc-500">
              Try a broader phrase, a tag name, a file path fragment, or clear the query.
            </p>
          </div>
        )}

        {!loading && !error && entries.length > 0 && (
          <div className="space-y-3">
            {entries.map((entry) => (
              <MemoryCard
                key={entry.id}
                entry={entry}
                onDelete={handleDelete}
                onTagClick={(tag) => {
                  setQueryInput(tag);
                  setActiveQuery(tag);
                }}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}