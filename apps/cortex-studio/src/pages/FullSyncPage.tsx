import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// ── Types ──────────────────────────────────────────────────────────────────

/** Codebase already present in the memory journal. */
interface JournalCodebase {
  name:         string;
  project_path: string;
  entry_count:  number;
}

/** IDE-discovered codebase that may or may not be in the journal yet. */
interface SyncableCodebase {
  name:         string;
  project_path: string;
  file_count:   number;
  source_ides:  string[];
}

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

type RowState =
  | { status: "idle" }
  | { status: "waiting" }
  | { status: "running"; progress: FullSyncProgress }
  | { status: "done";    result:   FullSyncResult }
  | { status: "error";   message:  string };

// ── Helpers ────────────────────────────────────────────────────────────────

function fmtMs(ms: number) {
  return ms < 1000 ? `${ms}ms` : `${(ms / 1000).toFixed(1)}s`;
}

const EMPTY_PROGRESS: FullSyncProgress = {
  percent: 0, done: 0, total: 0, imported: 0, skipped: 0, elapsed_ms: 0, current_file: "",
};

// ── Icons ──────────────────────────────────────────────────────────────────

const IconRefresh = ({ spin = false }: { spin?: boolean }) => (
  <svg
    className={`w-3.5 h-3.5 ${spin ? "animate-spin" : ""}`}
    viewBox="0 0 16 16" fill="none" stroke="currentColor"
    strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"
  >
    <path d="M1.5 8a6.5 6.5 0 1 0 1.9-4.6L1.5 5.5" />
    <path d="M1.5 2.5v3h3" />
  </svg>
);

const IconCheck = () => (
  <svg className="w-3.5 h-3.5 text-emerald-400" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2.5 8.5l3.5 3.5 7-7" />
  </svg>
);

const IconClock = () => (
  <svg className="w-3 h-3 text-zinc-500" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="8" r="6.5" />
    <path d="M8 4.5V8l2 2" />
  </svg>
);

const IconChevron = ({ open }: { open: boolean }) => (
  <svg
    className={`w-3.5 h-3.5 transition-transform duration-200 ${open ? "rotate-180" : ""}`}
    viewBox="0 0 16 16" fill="none" stroke="currentColor"
    strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"
  >
    <path d="M4 6l4 4 4-4" />
  </svg>
);

const IconPlus = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
    <path d="M8 3v10M3 8h10" />
  </svg>
);

// ── Progress bar ───────────────────────────────────────────────────────────

function ProgressBar({ percent }: { percent: number }) {
  return (
    <div className="w-full h-1 bg-surface-4 rounded-full overflow-hidden mt-1.5">
      <div
        className="h-full bg-violet-500 rounded-full transition-all duration-200 ease-out"
        style={{ width: `${percent}%` }}
      />
    </div>
  );
}

// ── IDE pill ──────────────────────────────────────────────────────────────

const IDE_COLORS: Record<string, string> = {
  "VS Code":  "bg-blue-500/10 text-blue-400",
  "Windsurf": "bg-teal-500/10 text-teal-400",
  "Claude":   "bg-amber-500/10 text-amber-400",
  "Codex":    "bg-sky-500/10 text-sky-400",
  "Factory":  "bg-orange-500/10 text-orange-400",
  "Gemini":   "bg-cyan-500/10 text-cyan-400",
  "Cursor":      "bg-purple-500/10 text-purple-400",
  "Antigravity": "bg-rose-500/10 text-rose-400",
};

function IdePill({ name }: { name: string }) {
  const cls = IDE_COLORS[name] ?? "bg-zinc-500/10 text-zinc-400";
  return (
    <span className={`text-[10px] px-1.5 py-0.5 rounded-md font-medium ${cls}`}>
      {name}
    </span>
  );
}

// ── Journal codebase row ───────────────────────────────────────────────────

function JournalRow({
  codebase,
  checked,
  rowState,
  onToggle,
  onSyncSingle,
  isBusy,
}: {
  codebase:     JournalCodebase;
  checked:      boolean;
  rowState:     RowState;
  onToggle:     () => void;
  onSyncSingle: (projectPath: string) => void;
  isBusy:       boolean;
}) {
  const st = rowState;

  return (
    <div className={[
      "px-4 py-3 rounded-xl border transition-colors",
      checked
        ? "bg-surface-2 border-violet-700/40"
        : "bg-surface-2 border-border",
      st.status === "running" ? "border-violet-500/60" : "",
    ].join(" ")}>

      <div className="flex items-center gap-3">

        <button
          onClick={onToggle}
          disabled={isBusy}
          className={[
            "w-4 h-4 rounded border flex items-center justify-center flex-shrink-0 transition-colors",
            checked
              ? "border-violet-500 bg-violet-600"
              : "border-zinc-600 bg-surface-3 hover:border-zinc-500",
            isBusy ? "opacity-50 cursor-not-allowed" : "cursor-pointer",
          ].join(" ")}
          aria-label={checked ? "Deselect" : "Select"}
        >
          {checked && (
            <svg className="w-2.5 h-2.5 text-white" viewBox="0 0 10 10" fill="none"
              stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
              <path d="M1.5 5.5l2.5 2.5 4.5-4.5" />
            </svg>
          )}
        </button>

        <div className="flex-1 min-w-0">
          <div className="flex items-center gap-2 flex-wrap">
            <span className="text-[13px] font-mono font-medium text-zinc-100 truncate max-w-[260px]">
              {codebase.name}
            </span>
            <span className="text-[11px] text-zinc-600 tabular-nums">
              {codebase.entry_count} {codebase.entry_count === 1 ? "memory" : "memories"}
            </span>
          </div>
          <p className="text-[11px] text-zinc-700 truncate mt-0.5">{codebase.project_path}</p>
        </div>

        <div className="flex-shrink-0 flex items-center gap-2">
          {st.status === "idle" && (
            <button
              onClick={() => onSyncSingle(codebase.project_path)}
              disabled={isBusy}
              className="text-zinc-600 hover:text-violet-400 disabled:opacity-30
                         disabled:cursor-not-allowed transition-colors p-1"
              title="Sync this codebase"
            >
              <IconRefresh />
            </button>
          )}
          {st.status === "waiting" && (
            <span className="flex items-center gap-1 text-[11px] text-zinc-500">
              <IconClock /> Queued
            </span>
          )}
          {st.status === "running" && (
            <span className="flex items-center gap-1 text-[11px] text-violet-400">
              <IconRefresh spin />
              {st.progress.percent.toFixed(0)}%
            </span>
          )}
          {st.status === "done" && (
            <span className="flex items-center gap-1 text-[11px] text-emerald-400">
              <IconCheck />
              {st.result.imported} new · {fmtMs(st.result.elapsed_ms)}
            </span>
          )}
          {st.status === "error" && (
            <span className="text-[11px] text-red-400">Error</span>
          )}
        </div>
      </div>

      {st.status === "running" && (
        <div className="mt-2 space-y-1">
          <ProgressBar percent={st.progress.percent} />
          <div className="flex items-center justify-between text-[10px] text-zinc-600 tabular-nums">
            <span className="truncate max-w-[55%]">
              {st.progress.current_file.split("/").slice(-1)[0]}
            </span>
            <span>
              {st.progress.done}/{st.progress.total} &nbsp;·&nbsp;
              {st.progress.imported} imported &nbsp;·&nbsp;
              {fmtMs(st.progress.elapsed_ms)}
            </span>
          </div>
        </div>
      )}

      {st.status === "done" && (
        <div className="mt-1.5 flex items-center justify-end gap-3 text-[10px] text-zinc-600 tabular-nums">
          <span className="text-emerald-500/80">
            {st.result.imported} imported &nbsp;·&nbsp;
            {st.result.skipped} skipped &nbsp;·&nbsp;
            {st.result.total_scanned} scanned &nbsp;·&nbsp;
            {fmtMs(st.result.elapsed_ms)}
          </span>
        </div>
      )}
    </div>
  );
}

// ── Discover row ───────────────────────────────────────────────────────────

function DiscoverRow({
  codebase,
  rowState,
  onSyncThis,
  isBusy,
}: {
  codebase:   SyncableCodebase;
  rowState:   RowState;
  onSyncThis: (projectPath: string) => void;
  isBusy:     boolean;
}) {
  const st = rowState;

  return (
    <div className={[
      "px-4 py-3 rounded-xl border transition-colors",
      "bg-surface-2/60 border-border/60",
      st.status === "running" ? "border-violet-500/50" : "",
    ].join(" ")}>

      <div className="flex items-center gap-3">

        <div className="flex-1 min-w-0">
          <div className="flex items-center gap-2 flex-wrap">
            <span className="text-[13px] font-mono font-medium text-zinc-300 truncate max-w-[260px]">
              {codebase.name}
            </span>
            <span className="text-[11px] text-zinc-600 tabular-nums">
              {codebase.file_count} {codebase.file_count === 1 ? "file" : "files"}
            </span>
          </div>
          <div className="flex items-center gap-1 mt-1 flex-wrap">
            {codebase.source_ides.map(ide => <IdePill key={ide} name={ide} />)}
          </div>
        </div>

        <div className="flex-shrink-0">
          {st.status === "idle" && (
            <button
              onClick={() => onSyncThis(codebase.project_path)}
              disabled={isBusy}
              className="flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-[11px] font-medium
                         text-zinc-400 border border-zinc-700 hover:border-violet-600
                         hover:text-violet-400 disabled:opacity-30 disabled:cursor-not-allowed
                         transition-colors"
            >
              <IconPlus />
              Sync Now
            </button>
          )}
          {st.status === "waiting" && (
            <span className="flex items-center gap-1 text-[11px] text-zinc-500">
              <IconClock /> Queued
            </span>
          )}
          {st.status === "running" && (
            <span className="flex items-center gap-1 text-[11px] text-violet-400">
              <IconRefresh spin />
              {st.progress.percent.toFixed(0)}%
            </span>
          )}
          {st.status === "done" && (
            <span className="flex items-center gap-1 text-[11px] text-emerald-400">
              <IconCheck />
              {st.result.imported} imported
            </span>
          )}
          {st.status === "error" && (
            <span className="text-[11px] text-red-400">Error</span>
          )}
        </div>
      </div>

      {st.status === "running" && (
        <div className="mt-2 space-y-1">
          <ProgressBar percent={st.progress.percent} />
          <div className="text-right text-[10px] text-zinc-600 tabular-nums">
            {st.progress.done}/{st.progress.total} · {fmtMs(st.progress.elapsed_ms)}
          </div>
        </div>
      )}
    </div>
  );
}

// ── Main page ──────────────────────────────────────────────────────────────

export default function FullSyncPage() {
  const [journalCodebases, setJournalCodebases] = useState<JournalCodebase[]>([]);
  const [discoverables,    setDiscoverables]    = useState<SyncableCodebase[]>([]);
  const [loading,          setLoading]          = useState(true);
  const [loadError,        setLoadError]        = useState<string | null>(null);
  const [discoverOpen,     setDiscoverOpen]     = useState(false);
  const [selected,         setSelected]         = useState<Set<string>>(new Set());
  const [rowStates,        setRowStates]        = useState<Record<string, RowState>>({});
  const [queue,            setQueue]            = useState<string[]>([]);

  const currentRef  = useRef<string | null>(null);
  const unlistenRef = useRef<(() => void) | null>(null);
  const queueRef    = useRef<string[]>([]);

  useEffect(() => { queueRef.current = queue; }, [queue]);

  // ── Load data ──────────────────────────────────────────────────────────

  const loadData = useCallback(async () => {
    setLoading(true);
    setLoadError(null);
    try {
      const journal = await invoke<JournalCodebase[]>("list_journal_codebases");

      let syncable: SyncableCodebase[] = [];
      try {
        const allSyncable = await invoke<SyncableCodebase[]>("list_syncable_codebases");
        const journalPaths = new Set(journal.map(j => j.project_path));
        syncable = allSyncable.filter(s => !journalPaths.has(s.project_path));
      } catch {
        // Non-fatal — discover panel just shows empty
      }

      setJournalCodebases(journal);
      setDiscoverables(syncable);
      setSelected(new Set(journal.map(c => c.project_path)));

      const initial: Record<string, RowState> = {};
      journal.forEach(c  => { initial[c.project_path] = { status: "idle" }; });
      syncable.forEach(c => { initial[c.project_path] = { status: "idle" }; });
      setRowStates(initial);

      if (journal.length === 0) setDiscoverOpen(true);
    } catch (err) {
      setLoadError(String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => { loadData(); }, [loadData]);

  // ── Sync engine ────────────────────────────────────────────────────────

  const runNext = useCallback(async (q: string[]) => {
    if (q.length === 0) {
      currentRef.current = null;
      unlistenRef.current?.();
      unlistenRef.current = null;
      loadData(); // refresh journal after sync
      return;
    }

    const [next, ...rest] = q;
    currentRef.current = next;
    setQueue(rest);
    queueRef.current = rest;

    setRowStates(prev => ({
      ...prev,
      [next]: { status: "running", progress: EMPTY_PROGRESS },
    }));

    unlistenRef.current?.();
    const unlisten = await listen<FullSyncProgress>("full-sync-progress", e => {
      if (currentRef.current !== next) return;
      setRowStates(prev => ({
        ...prev,
        [next]: { status: "running", progress: e.payload },
      }));
    });
    unlistenRef.current = unlisten;

    const projectName = next.split("/").slice(-1)[0] ?? next;

    try {
      const result = await invoke<FullSyncResult>("full_sync_codebase", {
        projectFilter: projectName,
      });
      unlisten();
      if (currentRef.current === next) unlistenRef.current = null;
      setRowStates(prev => ({ ...prev, [next]: { status: "done", result } }));
    } catch (err) {
      unlisten();
      setRowStates(prev => ({
        ...prev,
        [next]: { status: "error", message: String(err) },
      }));
    }

    await runNext(queueRef.current);
  }, [loadData]);

  const startSync = useCallback((projectPaths: string[]) => {
    if (projectPaths.length === 0) return;
    if (currentRef.current !== null) return;

    setRowStates(prev => {
      const next = { ...prev };
      projectPaths.forEach((pp, i) => {
        next[pp] = i === 0
          ? { status: "running", progress: EMPTY_PROGRESS }
          : { status: "waiting" };
      });
      return next;
    });

    const [first, ...rest] = projectPaths;
    queueRef.current = rest;
    setQueue(rest);
    runNext([first, ...rest]);
  }, [runNext]);

  // ── Selection ─────────────────────────────────────────────────────────

  const toggleAll = () => {
    if (selected.size === journalCodebases.length) setSelected(new Set());
    else setSelected(new Set(journalCodebases.map(c => c.project_path)));
  };

  const toggleOne = (pp: string) => {
    setSelected(prev => {
      const next = new Set(prev);
      next.has(pp) ? next.delete(pp) : next.add(pp);
      return next;
    });
  };

  // ── Derived ───────────────────────────────────────────────────────────

  const isBusy      = Object.values(rowStates).some(r => r.status === "running" || r.status === "waiting");
  const allSelected = selected.size === journalCodebases.length && journalCodebases.length > 0;
  const nSelected   = selected.size;
  const isAllDone   = journalCodebases.length > 0
    && Object.values(rowStates).filter(r => r.status === "done").length === journalCodebases.length;

  // ── Render ────────────────────────────────────────────────────────────

  return (
    <div className="px-6 py-5 animate-fade-in flex flex-col h-full">

      {/* Header */}
      <div className="flex items-start justify-between mb-5 flex-shrink-0">
        <div>
          <h1 className="text-lg font-semibold text-zinc-100 mb-0.5">Full Sync</h1>
          <p className="text-[13px] text-zinc-500">
            Re-import history from your known codebases into the memory journal.
          </p>
        </div>
        <button
          onClick={loadData}
          disabled={loading || isBusy}
          className="flex items-center gap-1.5 text-[12px] text-zinc-500 hover:text-zinc-300
                     disabled:opacity-40 disabled:cursor-not-allowed transition-colors px-2 py-1"
        >
          <IconRefresh spin={loading} />
          Refresh
        </button>
      </div>

      {/* Error banner */}
      {loadError && (
        <div className="mb-4 px-4 py-2.5 rounded-xl bg-red-500/5 border border-red-500/20
                        text-[12px] text-red-400 flex items-center gap-2">
          <span>⚠</span>
          <span>Failed to load — {loadError}</span>
        </div>
      )}

      {/* All-done banner */}
      {isAllDone && !isBusy && (
        <div className="mb-4 flex items-center gap-2 px-4 py-2.5 rounded-xl
                        bg-emerald-500/5 border border-emerald-500/20 text-[12px] text-emerald-400">
          <IconCheck />
          All codebases synced successfully
        </div>
      )}

      {/* Loading skeleton */}
      {loading ? (
        <div className="space-y-2">
          {[1, 2, 3].map(i => (
            <div key={i} className="h-16 rounded-xl bg-surface-2 border border-border animate-pulse" />
          ))}
        </div>
      ) : (
        <div className="flex-1 overflow-y-auto space-y-5 pb-2">

          {/* Primary: Journal Codebases */}
          <section>
            {journalCodebases.length === 0 ? (
              <div className="flex flex-col items-center justify-center py-12 text-center">
                <p className="text-[13px] text-zinc-400 mb-1">No memory entries found yet.</p>
                <p className="text-[12px] text-zinc-600">
                  Use the{" "}
                  <span className="text-zinc-400 font-medium">Discover More</span>{" "}
                  panel below to import history from your IDEs for the first time.
                </p>
              </div>
            ) : (
              <>
                <div className="flex items-center justify-between mb-3">
                  <label className="flex items-center gap-2 cursor-pointer select-none group">
                    <button
                      onClick={toggleAll}
                      disabled={isBusy}
                      className={[
                        "w-4 h-4 rounded border flex items-center justify-center transition-colors",
                        allSelected
                          ? "border-violet-500 bg-violet-600"
                          : "border-zinc-600 bg-surface-3 group-hover:border-zinc-500",
                        isBusy ? "opacity-50 cursor-not-allowed" : "cursor-pointer",
                      ].join(" ")}
                    >
                      {allSelected && (
                        <svg className="w-2.5 h-2.5 text-white" viewBox="0 0 10 10" fill="none"
                          stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
                          <path d="M1.5 5.5l2.5 2.5 4.5-4.5" />
                        </svg>
                      )}
                      {!allSelected && selected.size > 0 && (
                        <span className="w-2 h-0.5 bg-zinc-400 rounded-full" />
                      )}
                    </button>
                    <span className="text-[12px] text-zinc-500">
                      {allSelected ? "Deselect all" : "Select all"}
                      {selected.size > 0 && !allSelected && ` (${selected.size})`}
                    </span>
                  </label>

                  <div className="flex items-center gap-2">
                    <span className="text-[11px] text-zinc-700">
                      {journalCodebases.length} {journalCodebases.length === 1 ? "codebase" : "codebases"}
                    </span>
                    <button
                      onClick={() =>
                        startSync(
                          journalCodebases
                            .filter(c => selected.has(c.project_path))
                            .map(c => c.project_path)
                        )
                      }
                      disabled={nSelected === 0 || isBusy}
                      className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-[12px]
                                 font-medium bg-violet-600 hover:bg-violet-500 text-white
                                 disabled:opacity-40 disabled:cursor-not-allowed transition-colors"
                    >
                      {isBusy ? <IconRefresh spin /> : <IconRefresh />}
                      {isBusy
                        ? "Syncing…"
                        : nSelected === journalCodebases.length
                          ? "Sync All"
                          : `Sync Selected (${nSelected})`}
                    </button>
                  </div>
                </div>

                <div className="space-y-2">
                  {journalCodebases.map(cb => (
                    <JournalRow
                      key={cb.project_path}
                      codebase={cb}
                      checked={selected.has(cb.project_path)}
                      rowState={rowStates[cb.project_path] ?? { status: "idle" }}
                      onToggle={() => toggleOne(cb.project_path)}
                      onSyncSingle={pp => startSync([pp])}
                      isBusy={isBusy}
                    />
                  ))}
                </div>
              </>
            )}
          </section>

          {/* Secondary: Discover More */}
          <section>
            <button
              onClick={() => setDiscoverOpen(o => !o)}
              className="w-full flex items-center justify-between px-4 py-2.5 rounded-xl
                         bg-surface-2/50 border border-border/60 hover:border-zinc-600
                         text-[12px] text-zinc-400 hover:text-zinc-300 transition-colors"
            >
              <span className="font-medium">
                Discover More
                {discoverables.length > 0 && (
                  <span className="ml-2 text-[10px] px-1.5 py-0.5 rounded-md
                                   bg-violet-500/15 text-violet-400 font-semibold">
                    {discoverables.length} new
                  </span>
                )}
              </span>
              <span className="flex items-center gap-1.5 text-zinc-600">
                <span className="text-[11px]">IDE-discovered, not yet in journal</span>
                <IconChevron open={discoverOpen} />
              </span>
            </button>

            {discoverOpen && (
              <div className="mt-2 space-y-2">
                {discoverables.length === 0 ? (
                  <p className="text-center text-[12px] text-zinc-600 py-6">
                    All IDE-discovered codebases are already in your journal.
                  </p>
                ) : (
                  discoverables.map(cb => (
                    <DiscoverRow
                      key={cb.project_path}
                      codebase={cb}
                      rowState={rowStates[cb.project_path] ?? { status: "idle" }}
                      onSyncThis={pp => startSync([pp])}
                      isBusy={isBusy}
                    />
                  ))
                )}
              </div>
            )}
          </section>

        </div>
      )}
    </div>
  );
}
