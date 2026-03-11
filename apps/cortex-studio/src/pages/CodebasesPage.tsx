import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useNavigate } from "react-router-dom";

// ── Constants ──────────────────────────────────────────────────────────────

const API = "http://127.0.0.1:47474";

// ── Types ──────────────────────────────────────────────────────────────────

interface JournalCodebase {
  name:         string;
  project_path: string;
  entry_count:  number;
}

interface CodebaseRow {
  path:    string;
  name:    string;
  count:   number;
  tracked: boolean;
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

type SyncState =
  | { status: "idle" }
  | { status: "running"; progress: FullSyncProgress }
  | { status: "done"; result: FullSyncResult }
  | { status: "error"; message: string };

interface DeleteOptions {
  removeTracking: boolean;
  wipeMemories:   boolean;
}

// ── Helpers ────────────────────────────────────────────────────────────────

function basename(p: string): string {
  return p.split("/").filter(Boolean).pop() ?? p;
}

function fmtMs(ms: number): string {
  return ms < 1000 ? `${ms}ms` : `${(ms / 1000).toFixed(1)}s`;
}

// ── Icons ──────────────────────────────────────────────────────────────────

const IconFolder = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round">
    <path d="M1.5 4.5h5l1.5 2H14.5v7h-13v-9z" />
  </svg>
);

const IconTrash = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M3 4h10M5.5 4V2.5h5V4M6 7v5M10 7v5" />
  </svg>
);

const IconSync = ({ spin = false }: { spin?: boolean }) => (
  <svg className={`w-3.5 h-3.5 ${spin ? "animate-spin" : ""}`} viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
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

const IconPlus = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="2" strokeLinecap="round">
    <path d="M8 3v10M3 8h10" />
  </svg>
);

const IconX = () => (
  <svg className="w-3 h-3" viewBox="0 0 12 12" fill="none"
    stroke="currentColor" strokeWidth="2" strokeLinecap="round">
    <path d="M2 2l8 8M10 2l-8 8" />
  </svg>
);

const IconInfo = () => (
  <svg className="w-3.5 h-3.5 shrink-0" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <circle cx="8" cy="8" r="6.5" />
    <path d="M8 7v4.5M8 5v.5" strokeWidth="1.8" />
  </svg>
);

const IconDots = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="currentColor">
    <circle cx="3"  cy="8" r="1.4" />
    <circle cx="8"  cy="8" r="1.4" />
    <circle cx="13" cy="8" r="1.4" />
  </svg>
);

const IconEye = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M1.5 8S4 3 8 3s6.5 5 6.5 5-2.5 5-6.5 5S1.5 8 1.5 8z" />
    <circle cx="8" cy="8" r="1.8" />
  </svg>
);

const IconStop = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <rect x="2.5" y="2.5" width="11" height="11" rx="2" />
  </svg>
);

// ── Checkbox helpers ───────────────────────────────────────────────────────

function Checkbox({ checked, onChange, label, description }: {
  checked:     boolean;
  onChange:    (v: boolean) => void;
  label:       string;
  description?: string;
}) {
  return (
    <label className="flex items-start gap-3 cursor-pointer select-none">
      <div
        onClick={() => onChange(!checked)}
        className={[
          "mt-0.5 w-4 h-4 rounded border flex items-center justify-center shrink-0 transition-colors",
          checked
            ? "bg-red-500 border-red-500"
            : "bg-surface-3 border-zinc-600 hover:border-zinc-400",
        ].join(" ")}
      >
        {checked && (
          <svg className="w-2.5 h-2.5 text-white" viewBox="0 0 10 10" fill="none"
            stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
            <path d="M1.5 5l2.5 2.5 4.5-4" />
          </svg>
        )}
      </div>
      <div className="flex flex-col gap-0.5">
        <span className="text-[13px] text-zinc-200 font-medium">{label}</span>
        {description && <span className="text-[11px] text-zinc-500">{description}</span>}
      </div>
    </label>
  );
}

// ── Delete dialog ──────────────────────────────────────────────────────────

function DeleteDialog({ path, onClose, onConfirm }: {
  path:      string;
  onClose:   () => void;
  onConfirm: (opts: DeleteOptions) => Promise<void>;
}) {
  const [opts, setOpts] = useState<DeleteOptions>({
    removeTracking: true,
    wipeMemories:   false,
  });
  const [loading, setLoading] = useState(false);
  const [error,   setError]   = useState<string | null>(null);

  const canSubmit = opts.removeTracking || opts.wipeMemories;

  const submit = async () => {
    if (!canSubmit) return;
    setLoading(true);
    setError(null);
    try { await onConfirm(opts); onClose(); }
    catch (e: unknown) { setError(String(e)); }
    finally { setLoading(false); }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 backdrop-blur-sm"
      onClick={e => { if (e.target === e.currentTarget) onClose(); }}
    >
      <div className="w-[440px] bg-surface-1 border border-red-500/30 rounded-xl shadow-card-hover p-5 flex flex-col gap-4">
        {/* header */}
        <div className="flex items-center justify-between">
          <h2 className="text-[14px] font-semibold text-zinc-100">Remove Codebase</h2>
          <button onClick={onClose} className="text-zinc-600 hover:text-zinc-300 transition-colors">
            <IconX />
          </button>
        </div>

        {/* path pill */}
        <div className="px-3 py-2 bg-surface-2 border border-border rounded-md">
          <p className="text-[11px] text-zinc-500 font-mono truncate">{path}</p>
        </div>

        {/* options */}
        <div className="flex flex-col gap-3 py-1">
          <Checkbox
            checked={opts.removeTracking}
            onChange={v => setOpts(o => ({ ...o, removeTracking: v }))}
            label="Stop tracking"
            description="Remove from the whitelist — future events from this path will be dropped."
          />
          <Checkbox
            checked={opts.wipeMemories}
            onChange={v => setOpts(o => ({ ...o, wipeMemories: v }))}
            label="Wipe all memories"
            description="Permanently delete every journal entry associated with this path. This cannot be undone."
          />
        </div>

        {error && (
          <p className="text-[11px] text-red-400 px-1">{error}</p>
        )}

        {/* actions */}
        <div className="flex justify-end gap-2 pt-1">
          <button
            onClick={onClose}
            className="px-3 py-1.5 text-[12px] text-zinc-400 hover:text-zinc-200 transition-colors"
          >
            Cancel
          </button>
          <button
            onClick={submit}
            disabled={!canSubmit || loading}
            className={[
              "flex items-center gap-1.5 px-4 py-1.5 rounded-md text-[12px] font-medium transition-colors",
              canSubmit && !loading
                ? "bg-red-600 hover:bg-red-500 text-white"
                : "bg-surface-3 text-zinc-600 cursor-not-allowed",
            ].join(" ")}
          >
            {loading ? <IconSync spin /> : <IconTrash />}
            Confirm
          </button>
        </div>
      </div>
    </div>
  );
}

// ── 3-dot action menu ──────────────────────────────────────────────────────

function ActionMenu({ tracked, onSync, onViewMemories, onStopTracking, onDelete }: {
  tracked:        boolean;
  onSync:         () => void;
  onViewMemories: () => void;
  onStopTracking: () => void;
  onDelete:       () => void;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  // close on outside click
  useEffect(() => {
    if (!open) return;
    const handler = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", handler);
    return () => document.removeEventListener("mousedown", handler);
  }, [open]);

  const item = (
    icon:    React.ReactNode,
    label:   string,
    action:  () => void,
    danger = false,
    disabled = false,
  ) => (
    <button
      key={label}
      disabled={disabled}
      onClick={() => { if (!disabled) { action(); setOpen(false); } }}
      className={[
        "w-full flex items-center gap-2.5 px-3 py-1.5 text-[12px] text-left transition-colors",
        disabled
          ? "text-zinc-700 cursor-not-allowed"
          : danger
            ? "text-red-400 hover:bg-red-500/10"
            : "text-zinc-400 hover:text-zinc-100 hover:bg-surface-3",
      ].join(" ")}
    >
      {icon}
      {label}
    </button>
  );

  return (
    <div ref={ref} className="relative">
      <button
        onClick={() => setOpen(v => !v)}
        title="Actions"
        className="p-1.5 text-zinc-700 hover:text-zinc-300 hover:bg-surface-3 rounded-md transition-colors"
      >
        <IconDots />
      </button>

      {open && (
        <div className="absolute right-0 top-full mt-1 w-44 bg-surface-2 border border-border rounded-lg shadow-card-hover z-30 py-1 overflow-hidden">
          {item(<IconSync />, "Sync history", onSync)}
          {item(<IconEye />, "View memories", onViewMemories)}
          <div className="border-t border-border my-1" />
          {item(<IconStop />, "Stop tracking", onStopTracking, false, !tracked)}
          <div className="border-t border-border my-1" />
          {item(<IconTrash />, "Delete…", onDelete, true)}
        </div>
      )}
    </div>
  );
}

// ── Add-project modal ──────────────────────────────────────────────────────

function AddModal({ onClose, onAdd, existing }: {
  onClose:  () => void;
  onAdd:    (path: string) => Promise<void>;
  existing: string[];
}) {
  const [value,   setValue]   = useState("");
  const [loading, setLoading] = useState(false);
  const [error,   setError]   = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => { inputRef.current?.focus(); }, []);

  const submit = async () => {
    const path = value.trim();
    if (!path) { setError("Path is required."); return; }
    if (!path.startsWith("/") && !/^[A-Z]:\\/.test(path)) {
      setError("Enter an absolute path (e.g. /Users/you/myproject).");
      return;
    }
    if (existing.includes(path)) { setError("Already tracked."); return; }
    setLoading(true);
    setError(null);
    try { await onAdd(path); onClose(); }
    catch (e: unknown) { setError(String(e)); }
    finally { setLoading(false); }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-sm"
      onClick={e => { if (e.target === e.currentTarget) onClose(); }}
    >
      <div className="w-[480px] bg-surface-1 border border-border rounded-xl shadow-card-hover p-5 flex flex-col gap-4">
        <div className="flex items-center justify-between">
          <h2 className="text-[14px] font-semibold text-zinc-100">Add Project</h2>
          <button onClick={onClose} className="text-zinc-600 hover:text-zinc-300 transition-colors">
            <IconX />
          </button>
        </div>

        <div className="flex flex-col gap-1.5">
          <label className="text-[11px] text-zinc-500 font-medium uppercase tracking-wider">
            Absolute path
          </label>
          <input
            ref={inputRef}
            value={value}
            onChange={e => setValue(e.target.value)}
            onKeyDown={e => { if (e.key === "Enter") submit(); if (e.key === "Escape") onClose(); }}
            placeholder="/Users/you/myproject"
            className={[
              "w-full bg-surface-2 border rounded-md px-3 py-2",
              "text-[13px] text-zinc-100 placeholder:text-zinc-600 font-mono",
              "focus:outline-none focus:ring-1 focus:ring-accent transition-colors",
              error ? "border-red-500/60" : "border-border hover:border-zinc-600",
            ].join(" ")}
          />
          {error && <p className="text-[11px] text-red-400">{error}</p>}
          <p className="text-[11px] text-zinc-600">
            Paste the root directory of the project you want to track.
          </p>
        </div>

        <div className="flex justify-end gap-2">
          <button
            onClick={onClose}
            className="px-3 py-1.5 text-[12px] text-zinc-400 hover:text-zinc-200 transition-colors"
          >
            Cancel
          </button>
          <button
            onClick={submit}
            disabled={loading}
            className={[
              "flex items-center gap-1.5 px-4 py-1.5 rounded-md text-[12px] font-medium transition-colors",
              "bg-accent hover:bg-accent-light text-white",
              loading ? "opacity-60 cursor-not-allowed" : "",
            ].join(" ")}
          >
            {loading ? <IconSync spin /> : <IconPlus />}
            Add Project
          </button>
        </div>
      </div>
    </div>
  );
}

// ── Sync cell (inline per-row) ─────────────────────────────────────────────

function SyncCell({ state, onTrigger }: {
  state:     SyncState;
  onTrigger: () => void;
}) {
  if (state.status === "running") {
    const pct = Math.round(state.progress.percent * 100);
    return (
      <div className="flex flex-col gap-1 min-w-0 w-full">
        <div className="flex items-center gap-1.5">
          <IconSync spin />
          <span className="text-[11px] text-zinc-400">
            {state.progress.imported} imported · {pct}%
          </span>
        </div>
        <div className="h-1 w-full bg-surface-3 rounded-full overflow-hidden">
          <div
            className="h-full bg-accent rounded-full transition-all duration-300"
            style={{ width: `${pct}%` }}
          />
        </div>
      </div>
    );
  }
  if (state.status === "done") {
    const r = state.result;
    return (
      <div className="flex items-center gap-1.5">
        <IconCheck />
        <span className="text-[11px] text-zinc-400">
          {r.imported} in · {r.skipped} skip · {fmtMs(r.elapsed_ms)}
        </span>
      </div>
    );
  }
  if (state.status === "error") {
    return (
      <span className="text-[11px] text-red-400 truncate max-w-[200px]" title={state.message}>
        {state.message}
      </span>
    );
  }
  return (
    <button
      onClick={onTrigger}
      className="text-[11px] text-zinc-600 hover:text-accent transition-colors flex items-center gap-1"
    >
      <IconSync /> Sync
    </button>
  );
}

// ── Global sync bar ────────────────────────────────────────────────────────

function GlobalSyncBar({ state }: { state: SyncState }) {
  if (state.status === "idle") return null;
  if (state.status === "running") {
    const pct = Math.round(state.progress.percent * 100);
    return (
      <div className="mb-4 px-4 py-3 bg-surface-2 border border-border rounded-lg flex items-center gap-3">
        <IconSync spin />
        <div className="flex-1 flex flex-col gap-1">
          <div className="flex justify-between text-[11px] text-zinc-400">
            <span>Syncing all codebases…</span>
            <span>{state.progress.imported} imported &nbsp;·&nbsp; {pct}%</span>
          </div>
          <div className="h-1 bg-surface-3 rounded-full overflow-hidden">
            <div className="h-full bg-accent rounded-full transition-all" style={{ width: `${pct}%` }} />
          </div>
        </div>
      </div>
    );
  }
  if (state.status === "done") {
    const r = state.result;
    return (
      <div className="mb-4 px-4 py-3 bg-surface-2 border border-border rounded-lg flex items-center gap-2.5">
        <IconCheck />
        <span className="text-[12px] text-zinc-300">
          Sync complete — {r.imported} imported, {r.skipped} skipped in {fmtMs(r.elapsed_ms)}
        </span>
      </div>
    );
  }
  return (
    <div className="mb-4 px-4 py-3 bg-red-500/10 border border-red-500/30 rounded-lg">
      <span className="text-[12px] text-red-400">{state.message}</span>
    </div>
  );
}

// ── Main page ──────────────────────────────────────────────────────────────

export default function CodebasesPage() {
  const navigate = useNavigate();

  const [rows,       setRows]       = useState<CodebaseRow[]>([]);
  const [loading,    setLoading]    = useState(true);
  const [showAdd,    setShowAdd]    = useState(false);
  const [deletePath, setDeletePath] = useState<string | null>(null);
  const [syncMap,    setSyncMap]    = useState<Record<string, SyncState>>({});
  const [globalSync, setGlobalSync] = useState<SyncState>({ status: "idle" });

  const unlistenRef = useRef<Record<string, () => void>>({});

  // ── Load ──────────────────────────────────────────────────────────────────

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const [journal, tracked]: [JournalCodebase[], string[]] = await Promise.all([
        invoke<JournalCodebase[]>("list_journal_codebases"),
        fetch(`${API}/api/codebases`).then(r => r.json()),
      ]);

      const trackedSet = new Set(tracked);
      const pathMap = new Map<string, CodebaseRow>();

      // entries from journal
      for (const j of journal) {
        pathMap.set(j.project_path, {
          path:    j.project_path,
          name:    j.name || basename(j.project_path),
          count:   j.entry_count,
          tracked: trackedSet.has(j.project_path),
        });
      }

      // tracked paths that have no journal data yet
      for (const t of tracked) {
        if (!pathMap.has(t)) {
          pathMap.set(t, { path: t, name: basename(t), count: 0, tracked: true });
        }
      }

      const sorted = [...pathMap.values()].sort((a, b) => {
        if (a.tracked !== b.tracked) return a.tracked ? -1 : 1;
        return b.count - a.count;
      });

      setRows(sorted);
    } catch {
      setRows([]);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    load();
    return () => { Object.values(unlistenRef.current).forEach(fn => fn()); };
  }, [load]);

  // ── Add ───────────────────────────────────────────────────────────────────

  const addCodebase = async (path: string) => {
    const res = await fetch(`${API}/api/codebases`, {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path }),
    });
    if (!res.ok) throw new Error(await res.text());
    await load();
  };

  // ── Stop tracking ─────────────────────────────────────────────────────────

  const stopTracking = async (path: string) => {
    const res = await fetch(`${API}/api/codebases/remove`, {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path }),
    });
    if (!res.ok) throw new Error(await res.text());
    await load();
  };

  // ── Delete ────────────────────────────────────────────────────────────────

  const handleDelete = async (path: string, opts: DeleteOptions) => {
    if (opts.removeTracking) {
      const res = await fetch(`${API}/api/codebases/remove`, {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ path }),
      });
      if (!res.ok) throw new Error(await res.text());
    }
    if (opts.wipeMemories) {
      const res = await fetch(`${API}/api/codebases/purge`, {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ path }),
      });
      if (!res.ok) throw new Error(await res.text());
    }
    await load();
    setSyncMap(m => { const n = { ...m }; delete n[path]; return n; });
  };

  // ── Sync (per-row) ────────────────────────────────────────────────────────

  const syncPath = useCallback(async (path: string) => {
    unlistenRef.current[path]?.();
    setSyncMap(m => ({
      ...m,
      [path]: {
        status: "running",
        progress: { percent: 0, done: 0, total: 0, imported: 0, skipped: 0, elapsed_ms: 0, current_file: "" },
      },
    }));
    const unlisten = await listen<FullSyncProgress>("full-sync-progress", e => {
      setSyncMap(m => ({ ...m, [path]: { status: "running", progress: e.payload } }));
    });
    unlistenRef.current[path] = unlisten;
    try {
      const result = await invoke<FullSyncResult>("full_sync_codebase", { projectFilter: path });
      setSyncMap(m => ({ ...m, [path]: { status: "done", result } }));
    } catch (e: unknown) {
      setSyncMap(m => ({ ...m, [path]: { status: "error", message: String(e) } }));
    } finally {
      unlisten();
      delete unlistenRef.current[path];
    }
  }, []);

  // ── Sync All ──────────────────────────────────────────────────────────────

  const syncAll = useCallback(async () => {
    setGlobalSync({
      status: "running",
      progress: { percent: 0, done: 0, total: 0, imported: 0, skipped: 0, elapsed_ms: 0, current_file: "" },
    });
    const unlisten = await listen<FullSyncProgress>("full-sync-progress", e => {
      setGlobalSync({ status: "running", progress: e.payload });
    });
    try {
      const result = await invoke<FullSyncResult>("full_sync_codebase", { projectFilter: null });
      setGlobalSync({ status: "done", result });
      await load();
    } catch (e: unknown) {
      setGlobalSync({ status: "error", message: String(e) });
    } finally {
      unlisten();
    }
  }, [load]);

  // ── Render ────────────────────────────────────────────────────────────────

  const trackedPaths = rows.filter(r => r.tracked).map(r => r.path);

  return (
    <div className="flex-1 overflow-y-auto px-8 py-7 min-h-0">
      {/* Header */}
      <div className="flex items-start justify-between mb-6">
        <div>
          <h1 className="text-xl font-semibold text-zinc-100 tracking-tight">Codebase Manager</h1>
          <p className="mt-1 text-[13px] text-zinc-500">
            Tracked projects, memory counts, and sync controls — all in one place.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button
            onClick={syncAll}
            disabled={globalSync.status === "running"}
            className={[
              "flex items-center gap-1.5 px-3.5 py-2 rounded-lg text-[13px] font-medium transition-colors border border-border",
              globalSync.status === "running"
                ? "text-zinc-600 cursor-not-allowed bg-surface-2"
                : "text-zinc-300 hover:text-zinc-100 hover:bg-surface-3 bg-surface-2",
            ].join(" ")}
          >
            <IconSync spin={globalSync.status === "running"} />
            Sync All
          </button>
          <button
            onClick={() => setShowAdd(true)}
            className="flex items-center gap-1.5 px-3.5 py-2 bg-accent hover:bg-accent-light text-white rounded-lg text-[13px] font-medium transition-colors shadow-glow"
          >
            <IconPlus />
            Add Project
          </button>
        </div>
      </div>

      {/* Global sync progress */}
      <GlobalSyncBar state={globalSync} />

      {/* Empty-list info banner */}
      {!loading && rows.length === 0 && (
        <div className="flex items-start gap-2.5 p-3.5 rounded-lg bg-surface-2 border border-border mb-5 text-[12px] text-zinc-500">
          <IconInfo />
          <span>
            No projects discovered yet. Add a project to start strict whitelist mode,
            or run <strong className="text-zinc-400">Sync All</strong> to import existing history.
          </span>
        </div>
      )}

      {/* Table */}
      {loading ? (
        <div className="flex items-center gap-2 text-zinc-600 text-[13px]">
          <IconSync spin />
          Loading…
        </div>
      ) : rows.length > 0 && (
        <>
          {/* Column headers */}
          <div className="grid grid-cols-[1fr_80px_100px_200px_36px] gap-3 px-4 mb-1">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Project</span>
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600 text-right">Memories</span>
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Status</span>
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Last Sync</span>
            <span />
          </div>

          <div className="flex flex-col gap-1.5">
            {rows.map(row => (
              <div
                key={row.path}
                className="grid grid-cols-[1fr_80px_100px_200px_36px] gap-3 items-center px-4 py-3 bg-surface-2 border border-border rounded-lg hover:border-zinc-600 transition-colors group"
              >
                {/* Project name + path */}
                <div className="flex items-center gap-2.5 min-w-0">
                  <span className={`shrink-0 ${row.tracked ? "text-accent" : "text-zinc-600"} group-hover:text-accent/80 transition-colors`}>
                    <IconFolder />
                  </span>
                  <div className="min-w-0">
                    <p className="text-[13px] font-medium text-zinc-100 truncate">{row.name}</p>
                    <p className="text-[10px] text-zinc-600 font-mono truncate mt-0.5">{row.path}</p>
                  </div>
                </div>

                {/* Memory count */}
                <div className="text-right">
                  <span className="text-[13px] font-mono text-zinc-300">
                    {row.count > 0 ? row.count.toLocaleString() : "—"}
                  </span>
                </div>

                {/* Tracked status */}
                <div>
                  {row.tracked ? (
                    <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-emerald-500/10 border border-emerald-500/20 text-[10px] font-medium text-emerald-400">
                      <span className="w-1 h-1 rounded-full bg-emerald-400" />
                      Tracked
                    </span>
                  ) : (
                    <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-surface-3 border border-border text-[10px] text-zinc-600">
                      Untracked
                    </span>
                  )}
                </div>

                {/* Sync cell */}
                <div className="min-w-0">
                  <SyncCell
                    state={syncMap[row.path] ?? { status: "idle" }}
                    onTrigger={() => syncPath(row.path)}
                  />
                </div>

                {/* Action menu */}
                <div className="flex justify-end">
                  <ActionMenu
                    tracked={row.tracked}
                    onSync={() => syncPath(row.path)}
                    onViewMemories={() => navigate(`/codebase?codebase=${encodeURIComponent(row.name)}`)}
                    onStopTracking={() => stopTracking(row.path)}
                    onDelete={() => setDeletePath(row.path)}
                  />
                </div>
              </div>
            ))}
          </div>

          {/* Footer */}
          <p className="mt-4 text-[11px] text-zinc-700">
            {rows.length} codebase{rows.length !== 1 ? "s" : ""} ·{" "}
            {trackedPaths.length} tracked ·{" "}
            {rows.filter(r => !r.tracked).length} untracked
          </p>
        </>
      )}

      {/* Modals */}
      {showAdd && (
        <AddModal
          onClose={() => setShowAdd(false)}
          onAdd={addCodebase}
          existing={trackedPaths}
        />
      )}
      {deletePath && (
        <DeleteDialog
          path={deletePath}
          onClose={() => setDeletePath(null)}
          onConfirm={opts => handleDelete(deletePath, opts)}
        />
      )}
    </div>
  );
}
