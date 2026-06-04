import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useSearchParams } from "react-router-dom";
import { MemoryEntry } from "../types/memory";

// ── Types ──────────────────────────────────────────────────────────────────

interface FullSyncProgress {
  percent:      number;
  done:         number;
  total:        number;
  imported:     number;
  skipped:      number;
  elapsed_ms:   number;
  current_file: string;
}

interface FullSyncResult {
  imported:      number;
  skipped:       number;
  total_scanned: number;
  elapsed_ms:    number;
}

type SyncState = "idle" | "running" | "done";

// ── Helpers ────────────────────────────────────────────────────────────────

function formatElapsed(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

// ── Spinner icon ───────────────────────────────────────────────────────────

function SpinnerIcon({ className = "w-3 h-3" }: { className?: string }) {
  return (
    <svg className={`animate-spin ${className}`} viewBox="0 0 24 24" fill="none">
      <circle className="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" strokeWidth="4" />
      <path
        className="opacity-75"
        fill="currentColor"
        d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"
      />
    </svg>
  );
}

// ── Sync icon ──────────────────────────────────────────────────────────────

function SyncIcon({ className = "w-3 h-3" }: { className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2.5"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M1 4v6h6M23 20v-6h-6" />
      <path d="M20.49 9A9 9 0 0 0 5.64 5.64L1 10m22 4-4.64 4.36A9 9 0 0 1 3.51 15" />
    </svg>
  );
}

// ── Main component ─────────────────────────────────────────────────────────

export default function ByCodebasePage() {
  const [searchParams, setSearchParams] = useSearchParams();
  const [entries,    setEntries]    = useState<MemoryEntry[]>([]);
  const [loading,    setLoading]    = useState(true);
  const [syncState,  setSyncState]  = useState<SyncState>("idle");
  const [progress,   setProgress]   = useState<FullSyncProgress | null>(null);
  const [syncFilter, setSyncFilter] = useState<string | null>(null);
  const [lastResult, setLastResult] = useState<FullSyncResult | null>(null);

  const unlistenRef = useRef<(() => void) | null>(null);
  const codebaseFilter = searchParams.get("codebase");

  const loadEntries = useCallback(() => {
    setLoading(true);
    invoke<MemoryEntry[]>("get_memories", { limit: 500, since: null })
      .then(setEntries)
      .catch(() => {})
      .finally(() => setLoading(false));
  }, []);

  useEffect(() => {
    loadEntries();
    return () => { unlistenRef.current?.(); };
  }, [loadEntries]);

  const startSync = useCallback(async (codebaseFilter: string | null) => {
    // Clean up previous listener if any
    unlistenRef.current?.();
    unlistenRef.current = null;

    setSyncState("running");
    setSyncFilter(codebaseFilter);
    setProgress(null);
    setLastResult(null);

    // Subscribe BEFORE invoking so we don't miss early events
    const unlisten = await listen<FullSyncProgress>("full-sync-progress", (e) => {
      setProgress(e.payload);
    });
    unlistenRef.current = unlisten;

    try {
      const result = await invoke<FullSyncResult>("full_sync_codebase", {
        projectFilter: codebaseFilter,
      });
      setLastResult(result);
      setSyncState("done");
      loadEntries(); // Reload to reflect newly imported entries
    } catch (err) {
      console.error("[full_sync_codebase]", err);
      setSyncState("idle");
    } finally {
      unlisten();
      unlistenRef.current = null;
    }
  }, [loadEntries]);

  // ── Derived state ─────────────────────────────────────────────────────────

  const filteredEntries = codebaseFilter
    ? entries.filter((entry) => entry.codebase === codebaseFilter)
    : entries;

  const grouped = filteredEntries.reduce<Record<string, number>>((acc, e) => {
    const key = e.codebase || "(unknown)";
    acc[key] = (acc[key] ?? 0) + 1;
    return acc;
  }, {});

  const sorted       = Object.entries(grouped).sort((a, b) => b[1] - a[1]);
  const isRunning    = syncState === "running";
  const showProgress = isRunning || syncState === "done";

  // ── Render ──────────────────────────────────────────────────────────────

  return (
    <div className="px-6 py-5 animate-fade-in">

      {/* ── Header + global sync button ──────────────────────────────────── */}
      <div className="flex items-start justify-between mb-6">
        <div>
          <h1 className="text-lg font-semibold text-zinc-100 mb-1">By Codebase</h1>
          <p className="text-[13px] text-zinc-500">
            {codebaseFilter
              ? `Memory entries filtered to ${codebaseFilter}.`
              : "Memory entries grouped by repository."}
          </p>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {codebaseFilter && (
            <button
              onClick={() => setSearchParams({})}
              className="px-3 py-1.5 rounded-lg text-[12px] font-medium bg-surface-2 border border-border text-zinc-300 hover:text-zinc-100 hover:bg-surface-3 transition-colors"
            >
              Clear Filter
            </button>
          )}
          <button
            onClick={() => startSync(codebaseFilter)}
            disabled={isRunning}
            className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-[12px] font-medium
                       bg-violet-600 hover:bg-violet-500 disabled:opacity-40 disabled:cursor-not-allowed
                       text-white transition-colors shrink-0"
          >
            {isRunning && syncFilter === codebaseFilter
              ? <SpinnerIcon />
              : <SyncIcon />
            }
            {codebaseFilter ? "Sync This Codebase" : "Full Sync All"}
          </button>
        </div>
      </div>

      {/* ── Progress panel ────────────────────────────────────────────────── */}
      {showProgress && (
        <div className="mb-5 p-3.5 rounded-xl bg-surface-2 border border-border space-y-2.5">

          {/* Running — progress bar */}
          {isRunning && (
            <>
              {progress ? (
                <>
                  {/* Current file + percent */}
                  <div className="flex items-center justify-between text-[12px]">
                    <span
                      className="text-zinc-400 truncate max-w-[65%]"
                      title={progress.current_file}
                    >
                      {progress.current_file.split("/").slice(-1)[0] ?? "…"}
                    </span>
                    <span className="text-zinc-200 font-mono tabular-nums font-medium">
                      {progress.percent.toFixed(1)}%
                    </span>
                  </div>

                  {/* Bar */}
                  <div className="w-full h-1.5 bg-surface-4 rounded-full overflow-hidden">
                    <div
                      className="h-full bg-violet-500 rounded-full transition-all duration-150 ease-out"
                      style={{ width: `${progress.percent}%` }}
                    />
                  </div>

                  {/* Statistics */}
                  <div className="flex items-center justify-between text-[11px] text-zinc-500 tabular-nums">
                    <span>{progress.done.toLocaleString()} / {progress.total.toLocaleString()} files</span>
                    <span>
                      {progress.imported} imported · {progress.skipped} skipped · {formatElapsed(progress.elapsed_ms)}
                    </span>
                  </div>
                </>
              ) : (
                <p className="text-[12px] text-zinc-500 animate-pulse">Starting scan…</p>
              )}
            </>
          )}

          {/* Done — summary banner */}
          {syncState === "done" && lastResult && (
            <div className="flex items-center justify-between text-[12px]">
              <span className="text-emerald-400 font-medium">✓ Sync complete</span>
              <span className="text-zinc-500 tabular-nums">
                {lastResult.imported} imported ·{" "}
                {lastResult.skipped} skipped ·{" "}
                {lastResult.total_scanned} scanned ·{" "}
                {formatElapsed(lastResult.elapsed_ms)}
              </span>
            </div>
          )}
        </div>
      )}

      {/* ── Codebase list ───────────────────────────────────────────────── */}
      {loading ? (
        <p className="text-[13px] text-zinc-500">Loading…</p>
      ) : sorted.length === 0 ? (
        <p className="text-[13px] text-zinc-500">No entries yet.</p>
      ) : (
        <div className="space-y-2 max-w-lg">
          {sorted.map(([name, count]) => (
            <div
              key={name}
              className="flex items-center justify-between px-4 py-2.5 rounded-lg
                         bg-surface-2 border border-border hover:bg-surface-3 transition-colors group"
            >
              <span className="text-[13px] font-mono text-zinc-200 truncate mr-3">{name}</span>

              <div className="flex items-center gap-2 shrink-0">
                <span className="text-[12px] font-mono text-zinc-500 bg-surface-4 px-2 py-0.5 rounded-full">
                  {count}
                </span>

                {/* Per-codebase sync button — visible on hover */}
                <button
                  onClick={(e) => { e.stopPropagation(); startSync(name); }}
                  disabled={isRunning}
                  title={`Sync "${name}"`}
                  className="opacity-0 group-hover:opacity-100 flex items-center justify-center
                             w-6 h-6 rounded-md text-zinc-400 hover:text-violet-400
                             hover:bg-violet-500/10 disabled:opacity-30 disabled:cursor-not-allowed
                             transition-all duration-150"
                >
                  {isRunning && syncFilter === name
                    ? <SpinnerIcon />
                    : <SyncIcon />
                  }
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

