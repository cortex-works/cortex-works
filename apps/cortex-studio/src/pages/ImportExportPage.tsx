import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface BundleMetadata {
  memory_entries: number;
  topic_entries: number;
  tracked_codebases: number;
  rules: number;
  code_index_projects: number;
  tools: number;
}

interface BundleManifest {
  version: string;
  exported_at: string;
  llm_config_location: string | null;
  included_files: string[];
  metadata: BundleMetadata;
}

interface ExportResult {
  cancelled: boolean;
  bundle_path: string | null;
  manifest: BundleManifest | null;
}

interface ImportResult {
  cancelled: boolean;
  bundle_path: string | null;
  backup_path: string | null;
  restored_files: string[];
  manifest: BundleManifest | null;
}

const includedItems = [
  "Global memory journal and topic journal",
  "Tracked codebases and rules bootstrap settings",
  "Default sync rules and active LLM config",
  "Raw cortex_lance database snapshot for rules, code index, and project map",
  "Export metadata for tool stats, code index stats, snapshots, and rules",
];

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

const IconSpinner = () => (
  <svg className="w-3.5 h-3.5 animate-spin" viewBox="0 0 24 24" fill="none">
    <circle className="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" strokeWidth="4" />
    <path className="opacity-75" fill="currentColor" d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z" />
  </svg>
);

function SummaryBlock({ manifest }: { manifest: BundleManifest }) {
  return (
    <div className="px-3 py-3 rounded-lg bg-surface-3 border border-border space-y-2">
      <div className="grid grid-cols-2 gap-2 text-[11px] text-zinc-500 tabular-nums">
        <span>Memories: {manifest.metadata.memory_entries.toLocaleString()}</span>
        <span>Topics: {manifest.metadata.topic_entries.toLocaleString()}</span>
        <span>Tracked codebases: {manifest.metadata.tracked_codebases.toLocaleString()}</span>
        <span>Rules: {manifest.metadata.rules.toLocaleString()}</span>
        <span>Indexed projects: {manifest.metadata.code_index_projects.toLocaleString()}</span>
        <span>Tools: {manifest.metadata.tools.toLocaleString()}</span>
      </div>
      <p className="text-[10px] text-zinc-600">
        Bundle version {manifest.version} · Exported {new Date(manifest.exported_at).toLocaleString()}
      </p>
    </div>
  );
}

export default function ImportExportPage() {
  const [exporting, setExporting] = useState(false);
  const [importing, setImporting] = useState(false);
  const [exportResult, setExportResult] = useState<ExportResult | null>(null);
  const [importResult, setImportResult] = useState<ImportResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const doExport = async () => {
    setExporting(true);
    setError(null);
    try {
      const result = await invoke<ExportResult>("export_system_bundle");
      if (!result.cancelled) setExportResult(result);
    } catch (err) {
      setError(String(err));
    } finally {
      setExporting(false);
    }
  };

  const doImport = async () => {
    setImporting(true);
    setError(null);
    try {
      const result = await invoke<ImportResult>("import_system_bundle");
      if (!result.cancelled) setImportResult(result);
    } catch (err) {
      setError(String(err));
    } finally {
      setImporting(false);
    }
  };

  return (
    <div className="px-6 py-5 animate-fade-in">
      <div className="mb-6 max-w-3xl">
        <h1 className="text-lg font-semibold text-zinc-100 mb-0.5">Import / Export</h1>
        <p className="text-[13px] text-zinc-500">
          Create a restorable system bundle for Cortex Studio, including journal data, rules,
          tracked codebases, configs, and the raw code index database snapshot.
        </p>
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-2 gap-5 max-w-4xl">
        <div className="p-4 rounded-xl bg-surface-2 border border-border flex flex-col gap-4">
          <div className="flex items-center gap-2">
            <div className="w-7 h-7 rounded-lg bg-violet-600/15 flex items-center justify-center text-violet-400">
              <IconDownload />
            </div>
            <div>
              <h2 className="text-[13px] font-semibold text-zinc-100">Export System Bundle</h2>
              <p className="text-[11px] text-zinc-600">Choose a destination folder and Studio writes a timestamped export directory.</p>
            </div>
          </div>

          <div className="px-3 py-3 rounded-lg bg-surface-3 border border-border">
            <p className="text-[11px] font-medium text-zinc-400 mb-2">Included</p>
            <ul className="text-[11px] text-zinc-600 space-y-1 list-disc list-inside">
              {includedItems.map((item) => (
                <li key={item}>{item}</li>
              ))}
            </ul>
          </div>

          {exportResult?.manifest && <SummaryBlock manifest={exportResult.manifest} />}

          {exportResult?.bundle_path && (
            <div className="px-3 py-2 rounded-lg bg-emerald-500/5 border border-emerald-500/20">
              <p className="text-[11px] text-emerald-400 font-medium">Export complete</p>
              <p className="text-[11px] text-zinc-500 font-mono break-all mt-1">{exportResult.bundle_path}</p>
            </div>
          )}

          <button
            onClick={doExport}
            disabled={exporting}
            className="flex items-center justify-center gap-2 w-full py-2 rounded-lg text-[13px]
                       font-medium bg-violet-600 hover:bg-violet-500 text-white
                       disabled:opacity-50 disabled:cursor-not-allowed transition-colors"
          >
            {exporting ? <IconSpinner /> : <IconDownload />}
            {exporting ? "Exporting…" : "Choose Export Path"}
          </button>
        </div>

        <div className="p-4 rounded-xl bg-surface-2 border border-border flex flex-col gap-4">
          <div className="flex items-center gap-2">
            <div className="w-7 h-7 rounded-lg bg-emerald-600/15 flex items-center justify-center text-emerald-400">
              <IconUpload />
            </div>
            <div>
              <h2 className="text-[13px] font-semibold text-zinc-100">Import System Bundle</h2>
              <p className="text-[11px] text-zinc-600">Select an exported bundle folder and Studio restores the snapshot.</p>
            </div>
          </div>

          <div className="px-3 py-3 rounded-lg bg-surface-3 border border-border space-y-2 text-[11px] text-zinc-600">
            <p>Import restores the exported journal files, rules bootstrap settings, LLM config, and raw cortex_lance database snapshot.</p>
            <p>Existing local files are backed up first under <span className="font-mono text-zinc-500">~/.cortexast/import-backups</span>.</p>
          </div>

          {importResult?.manifest && <SummaryBlock manifest={importResult.manifest} />}

          {importResult?.bundle_path && (
            <div className="px-3 py-2 rounded-lg bg-emerald-500/5 border border-emerald-500/20 space-y-1">
              <p className="text-[11px] text-emerald-400 font-medium">Import complete</p>
              <p className="text-[11px] text-zinc-500 font-mono break-all">Bundle: {importResult.bundle_path}</p>
              {importResult.backup_path && (
                <p className="text-[11px] text-zinc-500 font-mono break-all">Backup: {importResult.backup_path}</p>
              )}
              {importResult.restored_files.length > 0 && (
                <p className="text-[11px] text-zinc-500">Restored: {importResult.restored_files.join(", ")}</p>
              )}
            </div>
          )}

          <button
            onClick={doImport}
            disabled={importing}
            className="flex items-center justify-center gap-2 w-full py-2 rounded-lg text-[13px]
                       font-medium bg-emerald-700 hover:bg-emerald-600 text-white
                       disabled:opacity-50 disabled:cursor-not-allowed transition-colors"
          >
            {importing ? <IconSpinner /> : <IconUpload />}
            {importing ? "Importing…" : "Choose Bundle Folder"}
          </button>
        </div>
      </div>

      {error && <p className="mt-4 text-[12px] text-red-400 max-w-4xl">{error}</p>}
    </div>
  );
}