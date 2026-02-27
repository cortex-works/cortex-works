import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MemoryEntry } from "../types/memory";

// ── Types ──────────────────────────────────────────────────────────────────

interface ImportResult {
  imported: number;
  skipped:  number;
  errors:   number;
}

// ── Helpers ────────────────────────────────────────────────────────────────

function downloadBlob(content: string, filename: string) {
  const blob = new Blob([content], { type: "application/x-ndjson" });
  const url  = URL.createObjectURL(blob);
  const a    = document.createElement("a");
  a.href     = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

function todayStr() {
  return new Date().toISOString().slice(0, 10);
}

function countLines(text: string) {
  return text.split("\n").filter(l => l.trim()).length;
}

// ── Icons ──────────────────────────────────────────────────────────────────

const IconDownload = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor"
    strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
    <path d="M8 2v8M4.5 7l3.5 3.5L11.5 7" />
    <path d="M2.5 12h11" />
  </svg>
);

const IconUpload = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor"
    strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
    <path d="M8 10V2M4.5 5l3.5-3.5L11.5 5" />
    <path d="M2.5 12h11" />
  </svg>
);

const IconFile = () => (
  <svg className="w-5 h-5 text-zinc-600" viewBox="0 0 16 16" fill="none" stroke="currentColor"
    strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M3 2h7l3 3v9H3V2z" />
    <path d="M10 2v3h3" />
    <path d="M5 7h6M5 10h4" />
  </svg>
);

const IconSpinner = () => (
  <svg className="w-3.5 h-3.5 animate-spin" viewBox="0 0 24 24" fill="none">
    <circle className="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" strokeWidth="4" />
    <path className="opacity-75" fill="currentColor" d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z" />
  </svg>
);

// ── Export Panel ───────────────────────────────────────────────────────────

function ExportPanel({ codebases }: { codebases: string[] }) {
  const [filter,     setFilter]     = useState<string>("__all__");
  const [exporting,  setExporting]  = useState(false);
  const [lineCount,  setLineCount]  = useState<number | null>(null);

  const doExport = async () => {
    setExporting(true);
    try {
      const content = await invoke<string>("export_memories", {
        codebaseFilter: filter === "__all__" ? null : filter,
      });
      const lines = countLines(content);
      setLineCount(lines);
      const suffix  = filter === "__all__" ? "all" : filter.replace(/[^a-zA-Z0-9]/g, "_");
      const filename = `cortex-sync-${suffix}-${todayStr()}.jsonl`;
      downloadBlob(content, filename);
    } catch (err) {
      console.error("export_memories:", err);
    } finally {
      setExporting(false);
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-center gap-2 mb-1">
        <div className="w-7 h-7 rounded-lg bg-violet-600/15 flex items-center justify-center text-violet-400">
          <IconDownload />
        </div>
        <div>
          <h2 className="text-[13px] font-semibold text-zinc-100">Export</h2>
          <p className="text-[11px] text-zinc-600">Download memories as JSONL</p>
        </div>
      </div>

      {/* Filter dropdown */}
      <div className="space-y-1">
        <label className="text-[11px] text-zinc-500 font-medium uppercase tracking-wider">
          Scope
        </label>
        <select
          value={filter}
          onChange={e => setFilter(e.target.value)}
          className="w-full px-3 py-2 rounded-lg bg-surface-3 border border-border text-[12px]
                     text-zinc-200 focus:outline-none focus:border-violet-500 transition-colors
                     appearance-none cursor-pointer"
        >
          <option value="__all__">All memories</option>
          {codebases.map(name => (
            <option key={name} value={name}>{name}</option>
          ))}
        </select>
      </div>

      {/* Format info */}
      <div className="px-3 py-2 rounded-lg bg-surface-3 border border-border space-y-1">
        <p className="text-[11px] font-medium text-zinc-400">Format: JSONL</p>
        <p className="text-[11px] text-zinc-600 leading-relaxed">
          One <code className="text-zinc-400">MemoryEntry</code> JSON object per line.
          Compatible with cortex-studio import and CortexAST vector store ingestion.
        </p>
      </div>

      {lineCount !== null && (
        <p className="text-[11px] text-emerald-400">
          ✓ Exported {lineCount.toLocaleString()} {lineCount === 1 ? "entry" : "entries"}
        </p>
      )}

      <button
        onClick={doExport}
        disabled={exporting}
        className="flex items-center justify-center gap-2 w-full py-2 rounded-lg text-[13px]
                   font-medium bg-violet-600 hover:bg-violet-500 text-white
                   disabled:opacity-50 disabled:cursor-not-allowed transition-colors"
      >
        {exporting ? <IconSpinner /> : <IconDownload />}
        {exporting ? "Exporting…" : "Export JSONL"}
      </button>
    </div>
  );
}

// ── Import Panel ───────────────────────────────────────────────────────────

function ImportPanel({ onDone }: { onDone: () => void }) {
  const [dragging,  setDragging]  = useState(false);
  const [fileInfo,  setFileInfo]  = useState<{ name: string; content: string; lines: number } | null>(null);
  const [importing, setImporting] = useState(false);
  const [result,    setResult]    = useState<ImportResult | null>(null);
  const [error,     setError]     = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const loadFile = (file: File) => {
    const reader = new FileReader();
    reader.onload = e => {
      const content = e.target?.result as string ?? "";
      setFileInfo({ name: file.name, content, lines: countLines(content) });
      setResult(null);
      setError(null);
    };
    reader.readAsText(file);
  };

  const onDrop = (e: React.DragEvent) => {
    e.preventDefault();
    setDragging(false);
    const file = e.dataTransfer.files[0];
    if (file) loadFile(file);
  };

  const onFileChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (file) loadFile(file);
  };

  const doImport = async () => {
    if (!fileInfo) return;
    setImporting(true);
    setError(null);
    try {
      const res = await invoke<ImportResult>("import_memories", {
        jsonlContent: fileInfo.content,
      });
      setResult(res);
      onDone();
    } catch (err) {
      setError(String(err));
    } finally {
      setImporting(false);
    }
  };

  const reset = () => {
    setFileInfo(null);
    setResult(null);
    setError(null);
    if (inputRef.current) inputRef.current.value = "";
  };

  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-center gap-2 mb-1">
        <div className="w-7 h-7 rounded-lg bg-emerald-600/15 flex items-center justify-center text-emerald-400">
          <IconUpload />
        </div>
        <div>
          <h2 className="text-[13px] font-semibold text-zinc-100">Import</h2>
          <p className="text-[11px] text-zinc-600">Add entries from a JSONL file</p>
        </div>
      </div>

      {/* Drop zone */}
      {!fileInfo ? (
        <div
          onDragOver={e => { e.preventDefault(); setDragging(true); }}
          onDragLeave={() => setDragging(false)}
          onDrop={onDrop}
          onClick={() => inputRef.current?.click()}
          className={[
            "flex flex-col items-center justify-center gap-2 py-8 rounded-xl border-2 border-dashed",
            "cursor-pointer transition-colors select-none",
            dragging
              ? "border-emerald-500 bg-emerald-500/5"
              : "border-border hover:border-zinc-500 hover:bg-surface-3",
          ].join(" ")}
        >
          <IconFile />
          <p className="text-[12px] text-zinc-500">
            Drop a <span className="text-zinc-300 font-mono">.jsonl</span> file here
          </p>
          <p className="text-[11px] text-zinc-700">or click to browse</p>
          <input
            ref={inputRef}
            type="file"
            accept=".jsonl,.ndjson,.json"
            onChange={onFileChange}
            className="hidden"
          />
        </div>
      ) : (
        <div className="space-y-3">
          {/* File preview card */}
          <div className="flex items-center gap-3 px-3 py-2.5 rounded-lg bg-surface-3 border border-border">
            <IconFile />
            <div className="flex-1 min-w-0">
              <p className="text-[12px] text-zinc-200 font-mono truncate">{fileInfo.name}</p>
              <p className="text-[11px] text-zinc-600 tabular-nums">
                {fileInfo.lines.toLocaleString()} {fileInfo.lines === 1 ? "entry" : "entries"}
              </p>
            </div>
            <button
              onClick={reset}
              className="text-zinc-600 hover:text-zinc-300 transition-colors p-1"
              title="Remove file"
            >
              <svg className="w-3 h-3" viewBox="0 0 12 12" fill="none" stroke="currentColor"
                strokeWidth="2" strokeLinecap="round">
                <path d="M2 2l8 8M10 2l-8 8" />
              </svg>
            </button>
          </div>

          {/* Import result */}
          {result && (
            <div className="px-3 py-2 rounded-lg bg-emerald-500/5 border border-emerald-500/20 text-[11px]">
              <p className="text-emerald-400 font-medium mb-0.5">Import complete</p>
              <p className="text-zinc-500 tabular-nums">
                {result.imported} imported · {result.skipped} skipped
                {result.errors > 0 && ` · ${result.errors} errors`}
              </p>
            </div>
          )}

          {error && (
            <p className="text-[11px] text-red-400 px-1">{error}</p>
          )}

          {!result && (
            <button
              onClick={doImport}
              disabled={importing}
              className="flex items-center justify-center gap-2 w-full py-2 rounded-lg text-[13px]
                         font-medium bg-emerald-700 hover:bg-emerald-600 text-white
                         disabled:opacity-50 disabled:cursor-not-allowed transition-colors"
            >
              {importing ? <IconSpinner /> : <IconUpload />}
              {importing ? "Importing…" : `Import ${fileInfo.lines.toLocaleString()} entries`}
            </button>
          )}
        </div>
      )}

      {/* Format hint */}
      <div className="px-3 py-2 rounded-lg bg-surface-3 border border-border space-y-1">
        <p className="text-[11px] font-medium text-zinc-400">Accepted formats</p>
        <ul className="text-[11px] text-zinc-600 space-y-0.5 list-disc list-inside">
          <li>cortex-studio JSONL export <span className="text-zinc-500">(.jsonl)</span></li>
          <li>Newline-delimited JSON <span className="text-zinc-500">(.ndjson)</span></li>
        </ul>
        <p className="text-[10px] text-zinc-700 pt-0.5">
          Duplicate entries (matching <code className="text-zinc-500">session_id</code>) are
          automatically skipped — safe to re-import.
        </p>
      </div>
    </div>
  );
}

// ── Main page ─────────────────────────────────────────────────────────────

export default function ImportExportPage() {
  const [codebases, setCodebases] = useState<string[]>([]);
  const [refreshKey, setRefreshKey] = useState(0);

  useEffect(() => {
    invoke<MemoryEntry[]>("get_memories", { limit: 1000, since: null })
      .then(entries => {
        const names = [...new Set(
          entries.map(e => e.codebase).filter(Boolean)
        )].sort();
        setCodebases(names);
      })
      .catch(() => {});
  }, [refreshKey]);

  return (
    <div className="px-6 py-5 animate-fade-in">
      <div className="mb-6">
        <h1 className="text-lg font-semibold text-zinc-100 mb-0.5">Import / Export</h1>
        <p className="text-[13px] text-zinc-500">
          Back up your memory journal or import entries from another machine.
        </p>
      </div>

      {/* Two-column layout */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-5 max-w-3xl">
        {/* Export */}
        <div className="p-4 rounded-xl bg-surface-2 border border-border">
          <ExportPanel codebases={codebases} />
        </div>

        {/* Import */}
        <div className="p-4 rounded-xl bg-surface-2 border border-border">
          <ImportPanel onDone={() => setRefreshKey(k => k + 1)} />
        </div>
      </div>

      {/* Journal info */}
      <div className="mt-6 max-w-3xl px-4 py-3 rounded-xl bg-surface-2 border border-border">
        <p className="text-[11px] text-zinc-500 font-medium mb-1">Journal location</p>
        <code className="text-[11px] text-zinc-400 font-mono break-all">
          ~/.cortexast/global_memory.jsonl
        </code>
        <p className="text-[10px] text-zinc-700 mt-1.5">
          Append-only JSONL — one <code className="text-zinc-600">MemoryEntry</code> per line.
          Safe to copy, version-control, or sync between machines.
        </p>
      </div>
    </div>
  );
}
