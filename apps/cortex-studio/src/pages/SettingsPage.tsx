import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { GLOBAL_MODEL_OPTIONS, useSettingsStore } from "./settings/useSettingsStore";

// ── Constants ──────────────────────────────────────────────────────────────

const API = "http://127.0.0.1:47474";
const APP_VERSION = "1.0.0-rc.1";

// ── Types ──────────────────────────────────────────────────────────────────

interface DaemonStatus {
  paused:       boolean;
  entry_count:  number;
  journal_path: string;
}

interface LlmConfigApiResponse {
  path: string;
  exists: boolean;
  json: unknown;
}

interface ProxyMetricsSnapshot {
  cloud_buffer_ms: number;
  local_decompress_ms: number;
  fallback_forward_count: number;
  fallback_decompress_count: number;
}

interface ProxyMetricsBridgeResponse {
  port: number;
  metrics: ProxyMetricsSnapshot;
}

interface RulesBootstrapSettings {
  enabled: boolean;
  disabled_ides: string[];
  disabled_codebases: string[];
}

interface StudioSettings {
  offline_mode: boolean;
  anonymize_paths: boolean;
  auto_cleanup: boolean;
  debounce_seconds: number;
  exclude_pattern: string;
  launch_on_startup: boolean;
}

interface AdapterResetResponse {
  ok: boolean;
  removed: number;
}

interface DaemonDependencyStatus {
  name: string;
  required: boolean;
  found: boolean;
  path: string | null;
  hint: string;
}

interface DaemonPreflightStatus {
  available: boolean;
  checked_at_ms: number | null;
  ok: boolean;
  missing_required: string[];
  missing_optional: string[];
  dependencies: DaemonDependencyStatus[];
}

// ── Icons ──────────────────────────────────────────────────────────────────

const IconSync = ({ spin = false }: { spin?: boolean }) => (
  <svg className={`w-4 h-4 ${spin ? "animate-spin" : ""}`} viewBox="0 0 16 16"
    fill="none" stroke="currentColor" strokeWidth="1.8"
    strokeLinecap="round" strokeLinejoin="round">
    <path d="M1.5 8a6.5 6.5 0 1 0 1.9-4.6L1.5 5.5" />
    <path d="M1.5 2.5v3h3" />
  </svg>
);

const IconTrash = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M3 4h10M5.5 4V2.5h5V4M6 7v5M10 7v5M4 4l.5 9h7L12 4" />
  </svg>
);

const IconWifi = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M1 5.5a10 10 0 0 1 14 0" />
    <path d="M3.5 8a6.5 6.5 0 0 1 9 0" />
    <path d="M6 10.5a3 3 0 0 1 4 0" />
    <circle cx="8" cy="13" r=".8" fill="currentColor" />
  </svg>
);

const IconShield = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M8 1.5L2.5 4v4c0 3.5 2.5 5.5 5.5 6.5 3-1 5.5-3 5.5-6.5V4L8 1.5z" />
    <path d="M5.5 8l2 2 3-3" strokeWidth="1.8" />
  </svg>
);

const IconInfo = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <circle cx="8" cy="8" r="6.5" />
    <path d="M8 7v4.5M8 5v.5" strokeWidth="1.8" />
  </svg>
);

const IconCog = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="8" r="2.5" />
    <path d="M8 1v1.5M8 13.5V15M1 8h1.5M13.5 8H15M3.1 3.1l1 1M11.9 11.9l1 1M3.1 12.9l1-1M11.9 4.1l1-1" />
  </svg>
);

const IconDatabase = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <ellipse cx="8" cy="4.5" rx="5.5" ry="2" />
    <path d="M2.5 4.5v3c0 1.1 2.46 2 5.5 2s5.5-.9 5.5-2v-3" />
    <path d="M2.5 7.5v3c0 1.1 2.46 2 5.5 2s5.5-.9 5.5-2v-3" />
  </svg>
);

const IconX = () => (
  <svg className="w-3 h-3" viewBox="0 0 12 12" fill="none"
    stroke="currentColor" strokeWidth="2" strokeLinecap="round">
    <path d="M2 2l8 8M10 2l-8 8" />
  </svg>
);

const IconCopy = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <rect x="5" y="5" width="8.5" height="8.5" rx="1.5" />
    <path d="M3 11H2.5A1.5 1.5 0 0 1 1 9.5v-7A1.5 1.5 0 0 1 2.5 1h7A1.5 1.5 0 0 1 11 2.5V3" />
  </svg>
);

// ── Toggle component ───────────────────────────────────────────────────────

function Toggle({ checked, onChange, disabled = false }: {
  checked:  boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <button
      role="switch"
      aria-checked={checked}
      disabled={disabled}
      onClick={() => !disabled && onChange(!checked)}
      className={[
        "relative inline-flex h-5 w-9 shrink-0 cursor-pointer rounded-full",
        "border-2 border-transparent transition-colors duration-200 focus:outline-none",
        disabled ? "opacity-40 cursor-not-allowed" : "",
        checked ? "bg-accent" : "bg-zinc-700",
      ].join(" ")}
    >
      <span
        className={[
          "pointer-events-none inline-block h-4 w-4 rounded-full bg-white shadow",
          "transform transition-transform duration-200",
          checked ? "translate-x-4" : "translate-x-0",
        ].join(" ")}
      />
    </button>
  );
}

// ── SettingRow ─────────────────────────────────────────────────────────────

function SettingRow({ label, description, control }: {
  label:       string;
  description?: string;
  control:     React.ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-4 py-3.5 border-b border-border last:border-0">
      <div className="flex flex-col gap-0.5 min-w-0">
        <div className="flex items-center gap-2">
          <span className="text-[13px] font-medium text-zinc-200">{label}</span>
        </div>
        {description && (
          <span className="text-[11px] text-zinc-600 leading-relaxed">{description}</span>
        )}
      </div>
      <div className="shrink-0">{control}</div>
    </div>
  );
}

// ── Section card ───────────────────────────────────────────────────────────

function Section({ icon, title, children, danger = false }: {
  icon:     React.ReactNode;
  title:    string;
  children: React.ReactNode;
  danger?:  boolean;
}) {
  return (
    <div className={[
      "rounded-xl border px-5 py-4",
      danger
        ? "bg-red-500/5 border-red-500/20"
        : "bg-surface-2 border-border",
    ].join(" ")}>
      <div className="flex items-center gap-2 mb-1 pb-3 border-b border-border">
        <span className={danger ? "text-red-400" : "text-accent"}>{icon}</span>
        <h2 className={`text-[13px] font-semibold uppercase tracking-widest ${danger ? "text-red-400" : "text-zinc-400"}`}>
          {title}
        </h2>
      </div>
      <div>{children}</div>
    </div>
  );
}

function ProviderCard({
  title,
  eyebrow,
  description,
  children,
}: {
  title: string;
  eyebrow: string;
  description: string;
  children: React.ReactNode;
}) {
  return (
    <div className="rounded-xl border border-border bg-surface-1 px-4 py-4 shadow-card-hover">
      <div className="mb-3">
        <p className="text-[10px] font-semibold uppercase tracking-[0.24em] text-zinc-500">{eyebrow}</p>
        <h3 className="mt-1 text-[14px] font-semibold text-zinc-100">{title}</h3>
        <p className="mt-1 text-[12px] leading-relaxed text-zinc-500">{description}</p>
      </div>
      <div className="space-y-3">{children}</div>
    </div>
  );
}

// ── Format confirm dialog ──────────────────────────────────────────────────

function FormatDialog({ onClose, onConfirm }: {
  onClose:   () => void;
  onConfirm: () => Promise<void>;
}) {
  const [confirmed, setConfirmed] = useState(false);
  const [loading,   setLoading]   = useState(false);
  const [error,     setError]     = useState<string | null>(null);

  const submit = async () => {
    if (!confirmed) return;
    setLoading(true);
    setError(null);
    try { await onConfirm(); onClose(); }
    catch (e: unknown) { setError(String(e)); }
    finally { setLoading(false); }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 backdrop-blur-sm"
      onClick={e => { if (e.target === e.currentTarget) onClose(); }}
    >
      <div className="w-[440px] bg-surface-1 border border-red-500/30 rounded-xl shadow-card-hover p-6 flex flex-col gap-4">
        <div className="flex items-center justify-between">
          <h2 className="text-[15px] font-semibold text-zinc-100">Format All Data</h2>
          <button onClick={onClose} className="text-zinc-600 hover:text-zinc-300 transition-colors">
            <IconX />
          </button>
        </div>

        <div className="p-3.5 rounded-lg bg-red-500/10 border border-red-500/20 text-[12px] text-red-300 leading-relaxed">
          This will permanently delete <strong>every memory entry</strong> in the journal.
          Codebase tracking lists and adapter state files are preserved.
          <strong> This cannot be undone.</strong>
        </div>

        <label className="flex items-center gap-3 cursor-pointer select-none">
          <div
            onClick={() => setConfirmed(v => !v)}
            className={[
              "w-4 h-4 rounded border flex items-center justify-center shrink-0 transition-colors",
              confirmed
                ? "bg-red-500 border-red-500"
                : "bg-surface-3 border-zinc-600 hover:border-zinc-400",
            ].join(" ")}
          >
            {confirmed && (
              <svg className="w-2.5 h-2.5 text-white" viewBox="0 0 10 10" fill="none"
                stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
                <path d="M1.5 5l2.5 2.5 4.5-4" />
              </svg>
            )}
          </div>
          <span className="text-[12px] text-zinc-300">
            I understand this will permanently delete all memories.
          </span>
        </label>

        {error && <p className="text-[11px] text-red-400">{error}</p>}

        <div className="flex justify-end gap-2">
          <button onClick={onClose}
            className="px-3 py-1.5 text-[12px] text-zinc-400 hover:text-zinc-200 transition-colors">
            Cancel
          </button>
          <button
            onClick={submit}
            disabled={!confirmed || loading}
            className={[
              "flex items-center gap-1.5 px-4 py-1.5 rounded-md text-[12px] font-medium transition-colors",
              confirmed && !loading
                ? "bg-red-600 hover:bg-red-500 text-white"
                : "bg-surface-3 text-zinc-600 cursor-not-allowed",
            ].join(" ")}
          >
            {loading ? <IconSync spin /> : <IconTrash />}
            Wipe all memories
          </button>
        </div>
      </div>
    </div>
  );
}

// ── Main page ──────────────────────────────────────────────────────────────

export default function SettingsPage() {
  const [status,       setStatus]       = useState<DaemonStatus | null>(null);
  const [loading,      setLoading]      = useState(true);
  const [pauseLoading, setPauseLoading] = useState(false);
  const [showFormat,   setShowFormat]   = useState(false);
  const [formatDone,   setFormatDone]   = useState(false);
  const [copied,       setCopied]       = useState(false);

  const [llmConfigPath,    setLlmConfigPath]    = useState<string>("");
  const [llmConfigText,    setLlmConfigText]    = useState<string>("");
  const [llmConfigLoading, setLlmConfigLoading] = useState(false);
  const [llmConfigSaving,  setLlmConfigSaving]  = useState(false);
  const [llmConfigError,   setLlmConfigError]   = useState<string | null>(null);
  const [llmConfigSaved,   setLlmConfigSaved]   = useState(false);

  const [proxyMetricsPort,    setProxyMetricsPort]    = useState<number | null>(null);
  const [proxyMetrics,        setProxyMetrics]        = useState<ProxyMetricsSnapshot | null>(null);
  const [proxyMetricsLoading, setProxyMetricsLoading] = useState(false);
  const [bootstrapSettings,   setBootstrapSettings]   = useState<RulesBootstrapSettings>({
    enabled: true,
    disabled_ides: [],
    disabled_codebases: [],
  });
  const [studioSettings, setStudioSettings] = useState<StudioSettings>({
    offline_mode: false,
    anonymize_paths: false,
    auto_cleanup: false,
    debounce_seconds: 3,
    exclude_pattern: "",
    launch_on_startup: false,
  });
  const [settingsSaving, setSettingsSaving] = useState(false);
  const [settingsNotice, setSettingsNotice] = useState<string | null>(null);
  const [resettingAdapters, setResettingAdapters] = useState(false);
  const [daemonPreflight, setDaemonPreflight] = useState<DaemonPreflightStatus | null>(null);
  const [installingDep, setInstallingDep] = useState<string | null>(null);
  const [installResult, setInstallResult] = useState<Record<string, { success: boolean; output: string }>>({});
  const {
    anthropicApiKey,
    openaiApiKey,
    ollamaBaseUrl,
    defaultGlobalModel,
    isLoading: providerLoading,
    isSaving: providerSaving,
    saveMessage: providerNotice,
    lastSavedAt: providerLastSavedAt,
    hasUnsavedChanges: providerDirty,
    loadSettings: loadProviderSettings,
    setAnthropicApiKey,
    setOpenaiApiKey,
    setOllamaBaseUrl,
    setDefaultGlobalModel,
    saveSettings: saveProviderSettings,
    resetSettings: resetProviderSettings,
  } = useSettingsStore();

  // ── Load status ────────────────────────────────────────────────────────────

  const fetchStatus = useCallback(async () => {
    try {
      const res  = await fetch(`${API}/api/status`);
      const data = await res.json() as DaemonStatus;
      setStatus(data);
    } catch {
      setStatus(null);
    } finally {
      setLoading(false);
    }
  }, []);

  const fetchLlmConfig = useCallback(async () => {
    setLlmConfigLoading(true);
    setLlmConfigError(null);
    try {
      const res = await fetch(`${API}/api/llm-config`);
      if (!res.ok) throw new Error(await res.text());
      const data = await res.json() as LlmConfigApiResponse;
      setLlmConfigPath(data.path);
      setLlmConfigText(JSON.stringify(data.json, null, 2));
    } catch (e: unknown) {
      setLlmConfigError(String(e));
    } finally {
      setLlmConfigLoading(false);
    }
  }, []);

  const fetchProxyMetrics = useCallback(async () => {
    setProxyMetricsLoading(true);
    try {
      const res = await fetch(`${API}/api/proxy/metrics`);
      if (!res.ok) {
        setProxyMetrics(null);
        setProxyMetricsPort(null);
        return;
      }
      const data = await res.json() as ProxyMetricsBridgeResponse;
      setProxyMetrics(data.metrics);
      setProxyMetricsPort(data.port);
    } catch {
      setProxyMetrics(null);
      setProxyMetricsPort(null);
    } finally {
      setProxyMetricsLoading(false);
    }
  }, []);

  const fetchBootstrapSettings = useCallback(async () => {
    try {
      const res = await fetch(`${API}/api/rules/bootstrap/settings`);
      if (!res.ok) return;
      const data = await res.json() as RulesBootstrapSettings;
      setBootstrapSettings(data);
    } catch {
      // keep fallback
    }
  }, []);

  const fetchStudioSettings = useCallback(async () => {
    try {
      const res = await fetch(`${API}/api/settings`);
      if (!res.ok) return;
      const data = await res.json() as StudioSettings;
      setStudioSettings(prev => ({
        ...prev,
        ...data,
        launch_on_startup: data.launch_on_startup ?? prev.launch_on_startup,
      }));
    } catch {
      // keep fallback
    }
  }, []);

  const fetchAutostartEnabled = useCallback(async () => {
    try {
      const enabled = await invoke<boolean>("get_autostart_enabled");
      setStudioSettings(prev => ({ ...prev, launch_on_startup: enabled }));
    } catch {
      // keep fallback
    }
  }, []);

  const fetchDaemonPreflight = useCallback(async () => {
    try {
      const data = await invoke<DaemonPreflightStatus>("get_daemon_preflight_status");
      setDaemonPreflight(data);
    } catch {
      setDaemonPreflight(null);
    }
  }, []);

  const handleInstallDep = useCallback(async (name: string) => {
    setInstallingDep(name);
    setInstallResult(prev => { const next = { ...prev }; delete next[name]; return next; });
    try {
      const output = await invoke<string>("install_dependencies", { name });
      setInstallResult(prev => ({ ...prev, [name]: { success: true, output } }));
      // Refresh preflight after a successful install to reflect the new state.
      await fetchDaemonPreflight();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setInstallResult(prev => ({ ...prev, [name]: { success: false, output: msg } }));
    } finally {
      setInstallingDep(null);
    }
  }, [fetchDaemonPreflight]);

  const saveStudioSettings = useCallback(async (next: StudioSettings) => {
    setStudioSettings(next);
    setSettingsSaving(true);
    setSettingsNotice(null);
    try {
      const res = await fetch(`${API}/api/settings`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(next),
      });
      if (!res.ok) throw new Error(await res.text());
      setSettingsNotice("Settings saved.");
      setTimeout(() => setSettingsNotice(null), 1800);
    } catch (error) {
      setSettingsNotice(`Save failed: ${String(error)}`);
    } finally {
      setSettingsSaving(false);
    }
  }, []);

  const saveBootstrapSettings = useCallback(async (next: RulesBootstrapSettings) => {
    setBootstrapSettings(next);
    try {
      await fetch(`${API}/api/rules/bootstrap/settings`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(next),
      });
    } catch {
      // optimistic update only
    }
  }, []);

  const saveLlmConfig = async () => {
    setLlmConfigSaving(true);
    setLlmConfigSaved(false);
    setLlmConfigError(null);
    try {
      const parsed = JSON.parse(llmConfigText);
      const res = await fetch(`${API}/api/llm-config`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ json: parsed }),
      });
      if (!res.ok) throw new Error(await res.text());
      setLlmConfigSaved(true);
      setTimeout(() => setLlmConfigSaved(false), 1600);
      await fetchLlmConfig();
    } catch (e: unknown) {
      setLlmConfigError(String(e));
    } finally {
      setLlmConfigSaving(false);
    }
  };

  useEffect(() => {
    fetchStatus();
    void loadProviderSettings();
    fetchLlmConfig();
    fetchProxyMetrics();
    fetchBootstrapSettings();
    fetchStudioSettings();
    fetchAutostartEnabled();
    fetchDaemonPreflight();
  }, [fetchStatus, loadProviderSettings, fetchLlmConfig, fetchProxyMetrics, fetchBootstrapSettings, fetchStudioSettings, fetchAutostartEnabled, fetchDaemonPreflight]);

  // ── Toggle pause ───────────────────────────────────────────────────────────

  const togglePause = async () => {
    setPauseLoading(true);
    try {
      const res  = await fetch(`${API}/api/pause`, { method: "POST" });
      const data = await res.json() as { paused: boolean };
      setStatus(s => s ? { ...s, paused: data.paused } : s);
    } finally {
      setPauseLoading(false);
    }
  };

  // ── Format journal ─────────────────────────────────────────────────────────

  const formatJournal = async () => {
    const res = await fetch(`${API}/api/settings/format`, { method: "POST" });
    if (!res.ok) throw new Error(await res.text());
    setFormatDone(true);
    await fetchStatus();
  };

  // ── Copy journal path ──────────────────────────────────────────────────────

  const copyPath = async () => {
    if (!status?.journal_path) return;
    await navigator.clipboard.writeText(status.journal_path);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };

  const updateStudioSetting = <K extends keyof StudioSettings>(key: K, value: StudioSettings[K]) => {
    void saveStudioSettings({ ...studioSettings, [key]: value });
  };

  const updateLaunchOnStartup = async (value: boolean) => {
    setSettingsSaving(true);
    setSettingsNotice(null);

    const next = { ...studioSettings, launch_on_startup: value };
    setStudioSettings(next);

    try {
      await invoke("set_autostart_enabled", { enabled: value });

      const res = await fetch(`${API}/api/settings`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(next),
      });
      if (!res.ok) throw new Error(await res.text());

      setSettingsNotice("Startup preference saved.");
      setTimeout(() => setSettingsNotice(null), 1800);
    } catch (error) {
      setSettingsNotice(`Save failed: ${String(error)}`);
    } finally {
      setSettingsSaving(false);
    }
  };

  const resetAdapterStates = async () => {
    setResettingAdapters(true);
    setSettingsNotice(null);
    try {
      const res = await fetch(`${API}/api/settings/reset-adapters`, { method: "POST" });
      if (!res.ok) throw new Error(await res.text());
      const data = await res.json() as AdapterResetResponse;
      setSettingsNotice(`Reset ${data.removed} adapter state file(s).`);
    } catch (error) {
      setSettingsNotice(`Reset failed: ${String(error)}`);
    } finally {
      setResettingAdapters(false);
    }
  };

  // ── Render ─────────────────────────────────────────────────────────────────

  const paused = status?.paused ?? false;
  const selectedGlobalModel = GLOBAL_MODEL_OPTIONS.find((option) => option.id === defaultGlobalModel);
  const ideEnabled = (key: string) => !bootstrapSettings.disabled_ides.includes(key);
  const toggleIde = (key: string, enabled: boolean) => {
    const next = new Set(bootstrapSettings.disabled_ides);
    if (enabled) next.delete(key);
    else next.add(key);
    void saveBootstrapSettings({
      ...bootstrapSettings,
      disabled_ides: Array.from(next),
    });
  };

  return (
    <div className="flex-1 overflow-y-auto px-8 py-7 min-h-0 max-w-2xl mx-auto w-full">
      {/* Header */}
      <div className="mb-7">
        <h1 className="text-xl font-semibold text-zinc-100 tracking-tight">Settings</h1>
        <p className="mt-1 text-[13px] text-zinc-500">
          Configure sync behaviour, storage, and privacy preferences.
        </p>
        {settingsNotice && (
          <p className="mt-2 text-[11px] text-zinc-500">{settingsNotice}</p>
        )}
      </div>

      <div className="flex flex-col gap-4">

        <Section icon={<IconDatabase />} title="LLM Command Center">
          <div className="flex flex-col gap-4">
            <div className="flex flex-col gap-3 border-b border-border pb-4 lg:flex-row lg:items-end lg:justify-between">
              <div>
                <p className="text-[13px] font-medium text-zinc-200">Provider credentials and global model routing</p>
                <p className="mt-1 text-[11px] leading-relaxed text-zinc-500">
                  This UI is backed by the local cortex-sync API and persists into backend-managed config files instead of browser-only state.
                </p>
                <p className="mt-2 text-[11px] text-zinc-600">
                  {providerLoading
                    ? "Loading backend LLM settings..."
                    : providerNotice ?? (providerLastSavedAt ? `Last saved ${new Date(providerLastSavedAt).toLocaleTimeString()}` : "No saved LLM changes yet.")}
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <button
                  onClick={resetProviderSettings}
                  disabled={providerSaving || providerLoading}
                  className="px-3 py-1.5 text-[11px] rounded border border-border bg-surface-3 text-zinc-300 hover:bg-zinc-700 disabled:opacity-50"
                >
                  Reset Defaults
                </button>
                <button
                  onClick={() => void saveProviderSettings()}
                  disabled={providerSaving || providerLoading || !providerDirty}
                  className="px-3 py-1.5 text-[11px] rounded border border-accent/40 bg-accent/10 text-accent hover:bg-accent/20 disabled:opacity-50"
                >
                  {providerSaving ? "Saving..." : providerDirty ? "Save LLM Settings" : "Saved"}
                </button>
              </div>
            </div>

            <div className="grid gap-4 xl:grid-cols-3 md:grid-cols-2">
              <ProviderCard
                eyebrow="Anthropic"
                title="Claude API"
                description="Store the API key used when Anthropic-backed models are selected as the global default."
              >
                <label className="block text-[11px] font-semibold uppercase tracking-widest text-zinc-500">
                  API Key
                </label>
                <input
                  type="password"
                  value={anthropicApiKey}
                  onChange={(e) => setAnthropicApiKey(e.target.value)}
                  placeholder="sk-ant-..."
                  disabled={providerLoading}
                  className="w-full rounded-lg border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-200 placeholder:text-zinc-600 focus:outline-none focus:ring-1 focus:ring-accent/30"
                />
              </ProviderCard>

              <ProviderCard
                eyebrow="OpenAI"
                title="OpenAI API"
                description="Use masked credentials for GPT routing and keep the raw JSON editor below only for advanced overrides."
              >
                <label className="block text-[11px] font-semibold uppercase tracking-widest text-zinc-500">
                  API Key
                </label>
                <input
                  type="password"
                  value={openaiApiKey}
                  onChange={(e) => setOpenaiApiKey(e.target.value)}
                  placeholder="sk-proj-..."
                  disabled={providerLoading}
                  className="w-full rounded-lg border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-200 placeholder:text-zinc-600 focus:outline-none focus:ring-1 focus:ring-accent/30"
                />
              </ProviderCard>

              <ProviderCard
                eyebrow="Local / Ollama"
                title="Local Endpoint"
                description="Point Studio at the Ollama base URL used for local model execution and fallback routing."
              >
                <label className="block text-[11px] font-semibold uppercase tracking-widest text-zinc-500">
                  Base URL
                </label>
                <input
                  type="text"
                  value={ollamaBaseUrl}
                  onChange={(e) => setOllamaBaseUrl(e.target.value)}
                  placeholder="http://127.0.0.1:11434"
                  disabled={providerLoading}
                  className="w-full rounded-lg border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-200 placeholder:text-zinc-600 focus:outline-none focus:ring-1 focus:ring-accent/30"
                />
              </ProviderCard>
            </div>

            <div className="rounded-xl border border-border bg-surface-1 px-4 py-4 shadow-card-hover">
              <div className="flex flex-col gap-3 lg:flex-row lg:items-center lg:justify-between">
                <div>
                  <p className="text-[10px] font-semibold uppercase tracking-[0.24em] text-zinc-500">Global Routing</p>
                  <h3 className="mt-1 text-[14px] font-semibold text-zinc-100">Default global model</h3>
                  <p className="mt-1 text-[12px] leading-relaxed text-zinc-500">
                    Choose the default model Studio should assume across the product. Provider-specific credentials stay editable above.
                  </p>
                </div>
                <div className="min-w-[260px] max-w-full">
                  <select
                    value={defaultGlobalModel}
                    onChange={(e) => setDefaultGlobalModel(e.target.value)}
                    disabled={providerLoading}
                    className="w-full rounded-lg border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/30"
                  >
                    {GLOBAL_MODEL_OPTIONS.map((option) => (
                      <option key={option.id} value={option.id}>
                        {option.label}
                      </option>
                    ))}
                  </select>
                </div>
              </div>
              <div className="mt-3 flex flex-wrap items-center gap-2 text-[11px] text-zinc-500">
                <span className="rounded-full border border-border bg-surface-3 px-2.5 py-1 text-zinc-300">
                  Provider: {selectedGlobalModel?.provider ?? "unknown"}
                </span>
                <span className="rounded-full border border-border bg-surface-3 px-2.5 py-1 text-zinc-300">
                  Model: {selectedGlobalModel?.label ?? "Not selected"}
                </span>
              </div>
            </div>
          </div>
        </Section>

        {/* ── Sync & Capture ──────────────────────────────────────────────── */}
        <Section icon={<IconSync />} title="Sync & Capture">
          <SettingRow
            label="Pause all syncing"
            description="When enabled, no new memories are captured from any IDE or tool. Existing data is unaffected."
            control={
              <Toggle
                checked={paused}
                onChange={togglePause}
                disabled={loading || pauseLoading}
              />
            }
          />
          <SettingRow
            label="Auto-sync on startup"
            description="Re-run full sync for all tracked codebases when the daemon starts."
            control={<Toggle checked={bootstrapSettings.enabled} onChange={(v) => void saveBootstrapSettings({ ...bootstrapSettings, enabled: v })} />}
          />
          <SettingRow
            label="Launch on system startup"
            description="Start CortexStudio automatically when you log in."
            control={
              <Toggle
                checked={studioSettings.launch_on_startup}
                onChange={(value) => void updateLaunchOnStartup(value)}
                disabled={settingsSaving}
              />
            }
          />
          <SettingRow
            label="Debounce interval"
            description="Minimum seconds of silence before committing a session to memory (default: 3s)."
            control={
              <input
                type="number"
                min={1}
                max={30}
                value={studioSettings.debounce_seconds}
                onChange={(e) => updateStudioSetting("debounce_seconds", Math.max(1, Math.min(30, Number(e.target.value) || 3)))}
                className="w-16 px-2.5 py-1 bg-surface-3 border border-border rounded text-[11px] font-mono text-zinc-300"
              />
            }
          />
        </Section>

        {/* ── Adapters ─────────────────────────────────────────────────────── */}
        <Section icon={<IconCog />} title="Adapters">
          {[
            { label: "Antigravity", key: "antigravity" },
            { label: "VS Code Copilot", key: "vscodecopilot" },
            { label: "Cursor", key: "cursor" },
            { label: "Claude Code", key: "claudecode" },
            { label: "Windsurf", key: "windsurf" },
            { label: "Gemini CLI", key: "gemini" },
            { label: "Codex CLI", key: "codex" },
          ].map(({ label, key }) => (
            <SettingRow
              key={label}
              label={label}
              control={<Toggle checked={ideEnabled(key)} onChange={(v) => toggleIde(key, v)} />}
            />
          ))}
        </Section>

        {/* ── Network ──────────────────────────────────────────────────────── */}
        <Section icon={<IconWifi />} title="Network">
          <SettingRow
            label="Offline mode"
            description="Block all outbound network requests. Useful in air-gapped environments. Embeddings still run locally."
            control={
              <Toggle
                checked={studioSettings.offline_mode}
                onChange={(value) => updateStudioSetting("offline_mode", value)}
              />
            }
          />
          <div className="py-3.5 border-b border-border">
            <div className="flex items-center justify-between gap-2 mb-2">
              <div>
                <p className="text-[13px] font-medium text-zinc-200">LLM Config JSON (Network Editable)</p>
                <p className="text-[11px] text-zinc-600">Read and write via API: <span className="font-mono">/api/llm-config</span></p>
              </div>
              <div className="flex items-center gap-2">
                <button
                  onClick={fetchLlmConfig}
                  disabled={llmConfigLoading || llmConfigSaving}
                  className="px-2.5 py-1 text-[11px] rounded border border-border bg-surface-3 text-zinc-300 hover:bg-zinc-700 disabled:opacity-50"
                >
                  Reload
                </button>
                <button
                  onClick={saveLlmConfig}
                  disabled={llmConfigLoading || llmConfigSaving || !llmConfigText.trim()}
                  className="px-3 py-1 text-[11px] rounded border border-emerald-500/40 bg-emerald-500/10 text-emerald-300 hover:bg-emerald-500/20 disabled:opacity-50"
                >
                  {llmConfigSaving ? "Saving..." : llmConfigSaved ? "Saved ✓" : "Save"}
                </button>
              </div>
            </div>
            <p className="text-[11px] text-zinc-600 mb-2 truncate" title={llmConfigPath}>
              {llmConfigPath ? `Path: ${llmConfigPath}` : "Path: —"}
            </p>
            <textarea
              value={llmConfigText}
              onChange={(e) => setLlmConfigText(e.target.value)}
              spellCheck={false}
              className="w-full h-44 rounded-lg bg-surface-3 border border-border p-2.5 text-[11px] font-mono text-zinc-200 resize-y focus:outline-none focus:ring-1 focus:ring-accent"
              placeholder="Loading LLM config..."
            />
            {llmConfigError && (
              <p className="mt-2 text-[11px] text-red-400 break-all">{llmConfigError}</p>
            )}
          </div>

          <div className="pt-3.5">
            <div className="flex items-center justify-between mb-2">
              <p className="text-[13px] font-medium text-zinc-200">Proxy Metrics</p>
              <button
                onClick={fetchProxyMetrics}
                disabled={proxyMetricsLoading}
                className="px-2.5 py-1 text-[11px] rounded border border-border bg-surface-3 text-zinc-300 hover:bg-zinc-700 disabled:opacity-50"
              >
                {proxyMetricsLoading ? "Refreshing..." : "Refresh"}
              </button>
            </div>
            {proxyMetrics ? (
              <div className="grid grid-cols-2 gap-2 text-[11px]">
                <div className="rounded border border-border bg-surface-3 px-2.5 py-2">
                  <span className="text-zinc-500">Proxy Port</span>
                  <p className="text-zinc-200 font-mono">{proxyMetricsPort}</p>
                </div>
                <div className="rounded border border-border bg-surface-3 px-2.5 py-2">
                  <span className="text-zinc-500">cloud_buffer_ms</span>
                  <p className="text-zinc-200 font-mono">{proxyMetrics.cloud_buffer_ms}</p>
                </div>
                <div className="rounded border border-border bg-surface-3 px-2.5 py-2">
                  <span className="text-zinc-500">local_decompress_ms</span>
                  <p className="text-zinc-200 font-mono">{proxyMetrics.local_decompress_ms}</p>
                </div>
                <div className="rounded border border-border bg-surface-3 px-2.5 py-2">
                  <span className="text-zinc-500">fallback_forward_count</span>
                  <p className="text-zinc-200 font-mono">{proxyMetrics.fallback_forward_count}</p>
                </div>
                <div className="rounded border border-border bg-surface-3 px-2.5 py-2 col-span-2">
                  <span className="text-zinc-500">fallback_decompress_count</span>
                  <p className="text-zinc-200 font-mono">{proxyMetrics.fallback_decompress_count}</p>
                </div>
              </div>
            ) : (
              <p className="text-[11px] text-zinc-600">Proxy metrics unavailable (proxy may not be running).</p>
            )}
          </div>

          <div className="pt-3.5 border-t border-border mt-3.5">
            <div className="flex items-center justify-between mb-2">
              <div>
                <p className="text-[13px] font-medium text-zinc-200">System Dependencies</p>
                <p className="text-[11px] text-zinc-600">Checked by CortexDaemon for SSH-based fleet operations.</p>
              </div>
              <button
                onClick={() => void fetchDaemonPreflight()}
                className="px-2.5 py-1 text-[11px] rounded border border-border bg-surface-3 text-zinc-300 hover:bg-zinc-700 disabled:opacity-50"
              >
                Refresh
              </button>
            </div>

            {!daemonPreflight || !daemonPreflight.available ? (
              <p className="text-[11px] text-zinc-600">Daemon preflight is unavailable. Start CortexDaemon to collect dependency status.</p>
            ) : (
              <div className="flex flex-col gap-2.5 text-[11px]">
                <div className="flex flex-wrap items-center gap-2 text-zinc-500">
                  <span className={`rounded-full border px-2.5 py-1 ${daemonPreflight.ok ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300" : "border-amber-500/30 bg-amber-500/10 text-amber-300"}`}>
                    {daemonPreflight.ok ? "Required tools available" : `Missing required: ${daemonPreflight.missing_required.join(", ")}`}
                  </span>
                  {daemonPreflight.missing_optional.length > 0 && (
                    <span className="rounded-full border border-border bg-surface-3 px-2.5 py-1 text-zinc-300">
                      Optional missing: {daemonPreflight.missing_optional.join(", ")}
                    </span>
                  )}
                  {daemonPreflight.checked_at_ms && (
                    <span className="text-zinc-600">
                      Checked {new Date(daemonPreflight.checked_at_ms).toLocaleTimeString()}
                    </span>
                  )}
                </div>

                <div className="grid gap-2">
                  {daemonPreflight.dependencies.map((dependency) => (
                    <div key={dependency.name} className="rounded border border-border bg-surface-3 px-3 py-2">
                      <div className="flex items-center justify-between gap-3">
                        <div className="flex items-center gap-2">
                          <span className="font-medium text-zinc-200">{dependency.name}</span>
                          <span className={`rounded-full border px-2 py-0.5 text-[10px] uppercase tracking-wide ${dependency.found ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300" : dependency.required ? "border-red-500/30 bg-red-500/10 text-red-300" : "border-border bg-surface-2 text-zinc-400"}`}>
                            {dependency.found ? "Found" : dependency.required ? "Missing" : "Optional"}
                          </span>
                        </div>
                        <div className="flex items-center gap-2">
                          <span className="text-zinc-600">{dependency.path ?? "Not found in PATH"}</span>
                          {!dependency.found && (
                            <button
                              disabled={installingDep === dependency.name}
                              onClick={() => void handleInstallDep(dependency.name)}
                              className="px-2.5 py-1 text-[11px] rounded border border-border bg-surface-3 text-zinc-300 hover:bg-zinc-700 disabled:opacity-50"
                            >
                              {installingDep === dependency.name ? "Installing…" : "Install"}
                            </button>
                          )}
                        </div>
                      </div>
                      {!dependency.found && (
                        <p className="mt-1 text-zinc-500">{dependency.hint}</p>
                      )}
                      {installResult[dependency.name] && (
                        <p className={`mt-1 text-[10px] font-mono break-all ${installResult[dependency.name].success ? "text-emerald-400" : "text-red-400"}`}>
                          {installResult[dependency.name].success
                            ? "✓ Installed successfully — refreshing status…"
                            : installResult[dependency.name].output.trim().slice(0, 300)}
                        </p>
                      )}
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        </Section>

        {/* ── Privacy ──────────────────────────────────────────────────────── */}
        <Section icon={<IconShield />} title="Privacy">
          <SettingRow
            label="Anonymize file paths"
            description="Replace absolute paths with relative equivalents before writing to the journal."
            control={
              <Toggle
                checked={studioSettings.anonymize_paths}
                onChange={(value) => updateStudioSetting("anonymize_paths", value)}
              />
            }
          />
          <SettingRow
            label="Exclude pattern"
            description="Glob patterns for files or directories to never capture (e.g. **/secrets/**)."
            control={
              <input
                value={studioSettings.exclude_pattern}
                onChange={(e) => updateStudioSetting("exclude_pattern", e.target.value)}
                placeholder="**/secrets/**"
                className="w-44 px-2.5 py-1 bg-surface-3 border border-border rounded text-[11px] text-zinc-300"
              />
            }
          />
          <SettingRow
            label="Auto-cleanup old entries"
            description="Automatically remove journal entries older than a retention window."
            control={
              <Toggle
                checked={studioSettings.auto_cleanup}
                onChange={(value) => updateStudioSetting("auto_cleanup", value)}
              />
            }
          />
        </Section>

        {/* ── About ────────────────────────────────────────────────────────── */}
        <Section icon={<IconInfo />} title="About">
          <div className="py-1 space-y-3">
            {/* Daemon status */}
            <div className="flex items-center justify-between">
              <span className="text-[12px] text-zinc-500">Daemon status</span>
              {loading ? (
                <span className="text-[12px] text-zinc-600 flex items-center gap-1.5">
                  <IconSync spin /> Loading…
                </span>
              ) : status ? (
                <span className="flex items-center gap-1.5">
                  <span className={`w-1.5 h-1.5 rounded-full ${paused ? "bg-yellow-400" : "bg-emerald-400 animate-pulse-slow"}`} />
                  <span className={`text-[12px] font-medium ${paused ? "text-yellow-400" : "text-emerald-400"}`}>
                    {paused ? "Paused" : "Active"}
                  </span>
                </span>
              ) : (
                <span className="text-[12px] text-red-400">Unreachable</span>
              )}
            </div>

            {/* Entry count */}
            <div className="flex items-center justify-between">
              <span className="text-[12px] text-zinc-500">Memory entries</span>
              <span className="text-[12px] font-mono text-zinc-300">
                {status ? status.entry_count.toLocaleString() : "—"}
                {formatDone && (
                  <span className="ml-2 text-emerald-400 text-[11px]">✓ wiped</span>
                )}
              </span>
            </div>

            {/* Journal path */}
            <div className="flex items-start justify-between gap-4">
              <span className="text-[12px] text-zinc-500 shrink-0">Journal file</span>
              <div className="flex items-center gap-1.5 min-w-0">
                <span className="text-[11px] font-mono text-zinc-500 truncate max-w-[260px]" title={status?.journal_path}>
                  {status?.journal_path ?? "—"}
                </span>
                {status?.journal_path && (
                  <button
                    onClick={copyPath}
                    title="Copy path"
                    className="shrink-0 text-zinc-600 hover:text-zinc-300 transition-colors"
                  >
                    {copied ? (
                      <svg className="w-3.5 h-3.5 text-emerald-400" viewBox="0 0 16 16" fill="none"
                        stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                        <path d="M2.5 8.5l3.5 3.5 7-7" />
                      </svg>
                    ) : <IconCopy />}
                  </button>
                )}
              </div>
            </div>

            {/* App version */}
            <div className="flex items-center justify-between">
              <span className="text-[12px] text-zinc-500">Version</span>
              <span className="text-[11px] font-mono text-zinc-600">v{APP_VERSION}</span>
            </div>
            {/* Release tier */}
            <div className="flex items-center justify-between">
              <span className="text-[12px] text-zinc-500">Release tier</span>
              <span className="text-[11px] font-mono text-emerald-500/80">Production-Grade RC.1</span>
            </div>

            {/* Phase label */}
            <div className="flex items-center justify-between">
              <span className="text-[12px] text-zinc-500">Phase</span>
              <span className="text-[11px] font-mono text-zinc-500">Phase 99 — Native Resilience &amp; Lifecycle</span>
            </div>

            {/* Component summary */}
            <div className="flex items-start justify-between gap-4">
              <span className="text-[12px] text-zinc-500 shrink-0">Components</span>
              <div className="text-right space-y-0.5">
                <div className="text-[10px] font-mono text-zinc-600">cortex-mcp · cortex-sync</div>
                <div className="text-[10px] font-mono text-zinc-600">cortex-proxy · cortex-remote</div>
                <div className="text-[10px] font-mono text-zinc-600">cortex-scout · cortex-studio</div>
              </div>
            </div>
          </div>
        </Section>
        {/* ── Danger Zone ──────────────────────────────────────────────────── */}
        <Section icon={<IconDatabase />} title="Danger Zone" danger>
          <SettingRow
            label="Format all data"
            description="Permanently delete every memory entry from the journal. Adapter state and tracked codebase lists are preserved."
            control={
              <button
                onClick={() => { setFormatDone(false); setShowFormat(true); }}
                className="flex items-center gap-1.5 px-3 py-1.5 rounded-md text-[12px] font-medium bg-red-600/20 hover:bg-red-600/30 border border-red-500/30 text-red-400 hover:text-red-300 transition-colors"
              >
                <IconTrash />
                Format
              </button>
            }
          />
          <SettingRow
            label="Reset adapter states"
            description="Clear all persisted session hashes and sticky values. Adapters will re-emit all known sessions on next startup."
            control={
              <button
                onClick={() => void resetAdapterStates()}
                disabled={resettingAdapters || settingsSaving}
                className="flex items-center gap-1.5 px-3 py-1.5 rounded-md text-[12px] font-medium bg-surface-3 hover:bg-zinc-700 border border-border text-zinc-300 hover:text-zinc-100 transition-colors"
              >
                {resettingAdapters ? "Resetting..." : "Reset"}
              </button>
            }
          />
        </Section>

      </div>

      {/* Format dialog */}
      {showFormat && (
        <FormatDialog
          onClose={() => setShowFormat(false)}
          onConfirm={formatJournal}
        />
      )}
    </div>
  );
}
