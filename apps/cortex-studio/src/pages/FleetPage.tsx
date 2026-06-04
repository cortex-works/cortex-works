import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useClusterStore, FleetProfile, FleetProfileCreate } from "./fleet/useClusterStore";
import AddMachineModal from "./fleet/AddMachineModal";

// Types
interface NodeTelemetry {
  cpu_usage_percent?:    number | null;
  cpu_temp_celsius?:     number | null;
  memory_total_bytes?:   number | null;
  memory_available_bytes?: number | null;
  vram_used_bytes?:      number | null;
  vram_total_bytes?:     number | null;
  vram_pressure?:        number | null;
  // Phase 101: observability fields pushed by every heartbeat
  service_status?:       string | null;  // "active" | "inactive" | "failed" | "unknown"
  agent_version?:        string | null;  // semver, e.g. "1.0.0-rc.1"
}

interface FleetNode {
  hostname:        string;
  os:              string;
  arch:            string;
  heartbeat_ms_ago?: number;
  telemetry?:      NodeTelemetry;
}

interface ActiveMirror {
  local_workspace: string;
  target_node: string;
  target_path?: string;
}

interface ScheduledJob {
  job_id: string;
  cron_expr: string;
  target_node: string;
  tool_name: string;
}

interface ActivePipeline {
  id: string;
  name: string;
  total_steps: number;
  current_step: number;
  status: "RUNNING" | "COMPLETED" | "FAILED";
}

interface FleetNetworkMap {
  fleet_status: "ONLINE" | "OFFLINE";
  active_nodes_count: number;
  nodes: FleetNode[];
  active_mirrors: ActiveMirror[];
  schedules: ScheduledJob[];
  pipelines: ActivePipeline[];
}

interface ArtifactEntry {
  filename: string;
  size_bytes: number;
  download_url: string;
}

interface DiscoveredFleetNode {
  instance_name: string;
  hostname: string;
  ip_address: string;
  port: number;
  os?: string | null;
  arch?: string | null;
  version?: string | null;
  username?: string | null;
}

// Helpers
function osIcon(os: string): string {
  switch (os.toLowerCase()) {
    case "linux":   return "🐧";
    case "macos":
    case "darwin":  return "🍎";
    case "windows": return "🪟";
    default:        return "💻";
  }
}

function shortPath(p: string): string {
  const parts = p.split("/").filter(Boolean);
  if (parts.length <= 2) return p;
  return "…/" + parts.slice(-2).join("/");
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function TelemetryBar({
  label, pct, colorClass,
}: {
  label: string;
  pct: number;
  colorClass: string;
}) {
  // Phase 100: Ensure bounds are clamped safely, even on anomalous remote readings.
  // Protects against NaN, Infinity, or negative values that could crash the UI.
  const clamped = isFinite(pct) ? Math.min(100, Math.max(0, pct)) : 0;
  const danger  = clamped >= 90;
  return (
    <div className="flex items-center gap-1.5 w-full">
      <span className="text-[9px] text-zinc-500 w-7 flex-shrink-0">{label}</span>
      <div className="flex-1 h-[3px] bg-zinc-800 rounded-full overflow-hidden">
        <div
          className={`h-full rounded-full transition-all ${danger ? 'bg-red-400' : colorClass}`}
          style={{ width: `${clamped}%` }}
        />
      </div>
      <span className="text-[9px] font-mono text-zinc-500 w-7 text-right flex-shrink-0">
        {clamped.toFixed(0)}%
      </span>
    </div>
  );
}

// Sub-components
function NodeCard({ node }: { node: FleetNode }) {
  const [showLogs, setShowLogs] = useState(false);
  const [bootstrapping, setBootstrapping] = useState(false);

  const t = node.telemetry;
  const cpuPct = t?.cpu_usage_percent ?? null;
  const memPct =
    t?.memory_total_bytes && t.memory_available_bytes != null
      ? (1 - t.memory_available_bytes / t.memory_total_bytes) * 100
      : null;
  const vramPct =
    t?.vram_pressure != null
      ? t.vram_pressure * 100
      : t?.vram_used_bytes && t.vram_total_bytes
      ? (t.vram_used_bytes / t.vram_total_bytes) * 100
      : null;

  // Phase 101: service status badge config
  const serviceStatus = t?.service_status ?? null;
  const serviceBadge = (() => {
    switch (serviceStatus) {
      case "active":   return { dot: "bg-emerald-500", text: "text-emerald-400", label: "service active" };
      case "inactive": return { dot: "bg-yellow-400", text: "text-yellow-400", label: "service inactive" };
      case "failed":   return { dot: "bg-red-500 animate-pulse", text: "text-red-400", label: "service failed" };
      default:         return null;
    }
  })();

  // Phase 101: version mismatch detection
  const agentVersion = t?.agent_version ?? null;
  const versionMismatch = agentVersion != null && agentVersion !== APP_VERSION;

  const handleRebootstrap = async () => {
    setBootstrapping(true);
    try {
      await invoke("trigger_fleet_bootstrap", { nodeName: node.hostname });
    } finally {
      setBootstrapping(false);
    }
  };

  return (
    <>
      {showLogs && <LogViewerModal nodeName={node.hostname} onClose={() => setShowLogs(false)} />}
      <div className="flex flex-col gap-2 p-4 rounded-xl border border-border bg-surface-2 hover:bg-surface-3 transition-colors duration-150">
        <div className="flex items-start gap-3">
          <span className="text-2xl leading-none mt-0.5 select-none">{osIcon(node.os)}</span>
          <div className="flex flex-col gap-1 min-w-0 flex-1">
            <p className="text-[12px] font-semibold text-zinc-100 truncate">{node.hostname}</p>
            <div className="flex items-center gap-1.5 flex-wrap">
              <span className="text-[10px] px-1.5 py-0.5 rounded bg-zinc-800 text-zinc-400 border border-zinc-700 font-mono">
                {node.os}
              </span>
              <span className="text-[10px] px-1.5 py-0.5 rounded bg-zinc-800 text-zinc-400 border border-zinc-700 font-mono">
                {node.arch}
              </span>
              {/* Phase 101: service health */}
              {serviceBadge && (
                <span className={`inline-flex items-center gap-1 text-[10px] font-mono ${serviceBadge.text}`}>
                  <span className={`w-1.5 h-1.5 rounded-full ${serviceBadge.dot}`} />
                  {serviceBadge.label}
                </span>
              )}
              {/* Phase 101: agent version */}
              {agentVersion && (
                <span className="text-[10px] px-1.5 py-0.5 rounded bg-zinc-800 text-zinc-500 border border-zinc-700 font-mono">
                  v{agentVersion}
                </span>
              )}
            </div>
          </div>
          <span className="mt-1 w-2 h-2 rounded-full bg-emerald-500 shadow-[0_0_6px_rgba(52,211,153,0.6)] flex-shrink-0" />
        </div>

        {/* Phase 101: version mismatch warning */}
        {versionMismatch && (
          <div className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg bg-orange-500/10 border border-orange-500/25">
            <div className="flex items-center gap-1.5 min-w-0">
              <span className="text-orange-400 text-[11px]">⚠</span>
              <span className="text-[11px] text-orange-300 font-medium truncate">
                Update Required — agent v{agentVersion} ≠ hub v{APP_VERSION}
              </span>
            </div>
            <button
              onClick={handleRebootstrap}
              disabled={bootstrapping}
              className="flex-shrink-0 text-[10px] px-2 py-0.5 rounded bg-orange-500/20 hover:bg-orange-500/35 border border-orange-500/40 text-orange-300 font-semibold transition-colors disabled:opacity-50"
            >
              {bootstrapping ? "…" : "Re-deploy"}
            </button>
          </div>
        )}

        {(cpuPct != null || memPct != null || vramPct != null) && (
          <div className="flex flex-col gap-1 mt-0.5">
            {cpuPct  != null && <TelemetryBar label="CPU" pct={cpuPct}  colorClass="bg-blue-400" />}
            {memPct  != null && <TelemetryBar label="MEM" pct={memPct}  colorClass="bg-violet-400" />}
            {vramPct != null && <TelemetryBar label="GPU" pct={vramPct} colorClass="bg-amber-400" />}
          </div>
        )}

        {/* Phase 101: View Logs button */}
        <button
          onClick={() => setShowLogs(true)}
          className="mt-0.5 self-start flex items-center gap-1 text-[10px] text-zinc-600 hover:text-zinc-400 transition-colors"
          title="View agent log"
        >
          <svg className="w-3 h-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
            <path d="M2 4h12M2 8h8M2 12h5" />
          </svg>
          View Logs
        </button>
      </div>
    </>
  );
}

function MirrorRow({ mirror, index }: { mirror: ActiveMirror; index: number }) {
  const dest = mirror.target_path
    ? `${mirror.target_node}:${shortPath(mirror.target_path)}`
    : mirror.target_node;
  return (
    <tr className={index % 2 === 0 ? "bg-surface-2 text-[12px]" : "bg-surface-1 text-[12px]"}>
      <td className="px-4 py-2.5 font-mono text-zinc-400 max-w-[220px] truncate" title={mirror.local_workspace}>{shortPath(mirror.local_workspace)}</td>
      <td className="px-2 py-2.5 text-zinc-600 text-center select-none">→</td>
      <td className="px-4 py-2.5 text-zinc-200 font-medium truncate" title={dest}>{dest}</td>
    </tr>
  );
}

function StatCard({ label, value, sub }: { label: string; value: string | number; sub?: string }) {
  return (
    <div className="flex flex-col gap-1 px-5 py-4 rounded-xl border border-border bg-surface-2">
      <span className="text-[11px] font-semibold uppercase tracking-widest text-zinc-600">{label}</span>
      <span className="text-[22px] font-bold text-zinc-100 leading-none">{value}</span>
      {sub && <span className="text-[11px] text-zinc-500">{sub}</span>}
    </div>
  );
}

function ScheduleRow({ job, index }: { job: ScheduledJob; index: number }) {
  return (
    <tr className={index % 2 === 0 ? "bg-surface-2 text-[12px]" : "bg-surface-1 text-[12px]"}>
      <td className="px-4 py-2.5 font-mono text-zinc-500 text-[11px] max-w-[180px] truncate" title={job.job_id}>{job.job_id.slice(0, 8)}…</td>
      <td className="px-4 py-2.5 font-medium text-zinc-200 truncate">{job.target_node}</td>
      <td className="px-4 py-2.5 font-mono text-zinc-300 truncate">{job.tool_name}</td>
      <td className="px-4 py-2.5 font-mono text-zinc-400 text-[11px]">{job.cron_expr}</td>
    </tr>
  );
}

function PipelineStatusBadge({ status }: { status: ActivePipeline["status"] }) {
  const cfg = {
    RUNNING:   { dot: "bg-yellow-400 animate-pulse", text: "text-yellow-400", ring: "ring-yellow-500/25", bg: "bg-yellow-500/10" },
    COMPLETED: { dot: "bg-emerald-500", text: "text-emerald-400", ring: "ring-emerald-500/25", bg: "bg-emerald-500/10" },
    FAILED:    { dot: "bg-red-500", text: "text-red-400", ring: "ring-red-500/25", bg: "bg-red-500/10" },
  }[status];

  return (
    <span className={`inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[11px] font-semibold select-none ring-1 ${cfg.bg} ${cfg.text} ${cfg.ring}`}>
      <span className={`w-1.5 h-1.5 rounded-full ${cfg.dot}`} />
      {status}
    </span>
  );
}

function PipelineRow({ pipeline, index }: { pipeline: ActivePipeline; index: number }) {
  const progress = pipeline.status === "COMPLETED"
    ? `${pipeline.total_steps} / ${pipeline.total_steps}`
    : `Step ${pipeline.current_step + 1} of ${pipeline.total_steps}`;

  return (
    <tr className={index % 2 === 0 ? "bg-surface-2 text-[12px]" : "bg-surface-1 text-[12px]"}>
      <td className="px-4 py-2.5 font-mono text-zinc-500 text-[11px] max-w-[180px] truncate" title={pipeline.id}>{pipeline.id.slice(0, 8)}…</td>
      <td className="px-4 py-2.5 font-medium text-zinc-200 truncate">{pipeline.name}</td>
      <td className="px-4 py-2.5"><PipelineStatusBadge status={pipeline.status} /></td>
      <td className="px-4 py-2.5 text-zinc-400 tabular-nums">{progress}</td>
    </tr>
  );
}

function ArtifactRow({ artifact, index }: { artifact: ArtifactEntry; index: number }) {
  return (
    <tr className={index % 2 === 0 ? "bg-surface-2 text-[12px]" : "bg-surface-1 text-[12px]"}>
      <td className="px-4 py-2.5 font-mono text-zinc-300 truncate max-w-[300px]" title={artifact.filename}>{artifact.filename}</td>
      <td className="px-4 py-2.5 text-zinc-500 tabular-nums text-right">{formatBytes(artifact.size_bytes)}</td>
      <td className="px-4 py-2.5">
        <a href={artifact.download_url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 text-accent text-[11px] font-medium hover:underline">
          <svg className="w-3 h-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
            <path d="M8 2v9M4.5 7.5 8 11l3.5-3.5M2 13h12" />
          </svg>
          Download
        </a>
      </td>
    </tr>
  );
}

// Phase 101: local app version used for remote agent version comparison
const APP_VERSION = "1.0.0-rc.1";

// OTA Dialog
const DEFAULT_OTA_TEMPLATE = "https://github.com/your-org/cortex-remote/releases/latest/download/cortex-remote-{os}-{arch}.tar.gz";

// Phase 101: Log viewer modal — shows last N lines of cortex-remote.log for a node
function LogViewerModal({
  nodeName,
  onClose,
}: {
  nodeName: string;
  onClose: () => void;
}) {
  const [loading, setLoading] = useState(true);
  const [logContent, setLogContent] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [lineCount, setLineCount] = useState<number>(0);

  useEffect(() => {
    (async () => {
      try {
        const result = await invoke<{
          log_content: string;
          line_count: number;
          log_path: string;
        }>("get_fleet_node_logs", { nodeName, lines: 100 });
        setLogContent(result.log_content);
        setLineCount(result.line_count);
      } catch (err) {
        setError(String(err));
      } finally {
        setLoading(false);
      }
    })();
  }, [nodeName]);

  return (
    <div
      className="fixed inset-0 bg-black/70 backdrop-blur-sm flex items-center justify-center z-50"
      onClick={(e) => { if (e.target === e.currentTarget) onClose(); }}
    >
      <div className="bg-surface-1 border border-border rounded-2xl p-5 w-[700px] max-w-[95vw] max-h-[80vh] flex flex-col gap-3 shadow-2xl">
        <div className="flex items-start justify-between gap-3 flex-shrink-0">
          <div>
            <h3 className="text-[14px] font-semibold text-zinc-100 font-mono">{nodeName} — agent log</h3>
            {!loading && !error && (
              <p className="text-[11px] text-zinc-500 mt-0.5">{lineCount} lines · ~/.cortex/logs/cortex-remote.log</p>
            )}
          </div>
          <button
            onClick={onClose}
            className="p-1 rounded text-zinc-600 hover:text-zinc-300 hover:bg-surface-3 transition-colors flex-shrink-0"
          >
            <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
              <path d="M3 3l10 10M13 3L3 13" />
            </svg>
          </button>
        </div>

        <div className="flex-1 overflow-auto min-h-0">
          {loading && (
            <div className="flex items-center justify-center h-32 gap-2 text-zinc-500">
              <span className="w-4 h-4 rounded-full border-2 border-zinc-500 border-t-transparent animate-spin" />
              <span className="text-[12px]">Fetching log…</span>
            </div>
          )}
          {error && (
            <div className="p-3 rounded-lg bg-red-500/10 border border-red-500/30">
              <p className="text-[12px] text-red-400 font-mono break-all">{error}</p>
            </div>
          )}
          {!loading && !error && (
            <pre className="text-[11px] font-mono text-zinc-300 bg-zinc-950 border border-zinc-800 rounded-lg p-3 whitespace-pre-wrap break-all leading-relaxed overflow-auto max-h-[calc(80vh-130px)]">
              {logContent || "(empty log)"}
            </pre>
          )}
        </div>

        <div className="flex justify-end flex-shrink-0">
          <button
            onClick={onClose}
            className="px-4 py-1.5 rounded-lg border border-border text-zinc-400 text-[12px] font-medium hover:bg-surface-3 transition-colors"
          >
            Close
          </button>
        </div>
      </div>
    </div>
  );
}

function OtaDialog({ onClose }: { onClose: () => void }) {
  const [template, setTemplate] = useState(DEFAULT_OTA_TEMPLATE);
  const [loading, setLoading] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, []);

  const handleBroadcast = async () => {
    if (!template.trim()) return;
    setLoading(true);
    setResult(null);
    try {
      const res = await invoke<Record<string, unknown>>("trigger_ota_update", { template });
      setResult(JSON.stringify(res, null, 2));
    } catch (err) {
      setResult(`Error: ${String(err)}`);
    } finally {
      setLoading(false);
    }
  };

  return (
    <div
      className="fixed inset-0 bg-black/60 backdrop-blur-sm flex items-center justify-center z-50"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="bg-surface-1 border border-border rounded-2xl p-6 w-[520px] max-w-[95vw] flex flex-col gap-4 shadow-2xl">
        <div className="flex items-start justify-between gap-3">
          <div>
            <h3 className="text-[15px] font-semibold text-zinc-100">Broadcast OTA Update</h3>
            <p className="text-[12px] text-zinc-500 mt-0.5">
              Sends a download + install + restart command to every connected fleet node.
            </p>
          </div>
          <button
            onClick={onClose}
            className="p-1 rounded text-zinc-600 hover:text-zinc-300 hover:bg-surface-3 transition-colors"
          >
            <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6"
              strokeLinecap="round" strokeLinejoin="round">
              <path d="M3 3l10 10M13 3L3 13" />
            </svg>
          </button>
        </div>

        <div className="flex flex-col gap-1.5">
          <label className="text-[11px] font-semibold uppercase tracking-wider text-zinc-500">
            Download URL Template
          </label>
          <input
            ref={inputRef}
            type="text"
            value={template}
            onChange={(e) => setTemplate(e.target.value)}
            placeholder="https://…/cortex-remote-{os}-{arch}.tar.gz"
            className="w-full px-3 py-2 rounded-lg bg-surface-3 border border-border text-zinc-200 text-[12px] font-mono placeholder-zinc-600 focus:outline-none focus:ring-1 focus:ring-accent/50"
          />
          <p className="text-[11px] text-zinc-600">
            Use placeholders for per-node customization.
          </p>
        </div>

        {result && (
          <pre className="max-h-48 overflow-auto text-[11px] font-mono text-zinc-300 bg-surface-3 border border-border rounded-lg p-3 whitespace-pre-wrap break-all">
            {result}
          </pre>
        )}

        <div className="flex gap-2.5 justify-end">
          <button
            onClick={onClose}
            className="px-4 py-1.5 rounded-lg border border-border text-zinc-400 text-[12px] font-medium hover:bg-surface-3 transition-colors"
          >
            Close
          </button>
          <button
            onClick={handleBroadcast}
            disabled={loading || !template.trim()}
            className="px-4 py-1.5 rounded-lg bg-orange-500/15 hover:bg-orange-500/25 border border-orange-500/30 text-orange-300 text-[12px] font-semibold transition-colors disabled:opacity-50 disabled:cursor-not-allowed flex items-center gap-1.5"
          >
            {loading ? (
              <>
                <span className="w-3 h-3 rounded-full border border-orange-400 border-t-transparent animate-spin" />
                Sending…
              </>
            ) : (
              "Broadcast Update"
            )}
          </button>
        </div>
      </div>
    </div>
  );
}

// Main Component
export default function FleetPage () {
  const [data, setData] = useState<FleetNetworkMap | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [lastRefresh, setLastRefresh] = useState<Date | null>(null);
  const [artifacts, setArtifacts] = useState<ArtifactEntry[]>([]);
  const [showOtaDialog, setShowOtaDialog] = useState(false);
  const [showAddMachineModal, setShowAddMachineModal] = useState(false);
  const [editingProfile, setEditingProfile] = useState<FleetProfile | null>(null);
  const [deployState, setDeployState] = useState<Record<number, string>>({});
  const [killInProgress, setKillInProgress] = useState<Record<number, boolean>>({});
  const [discovering, setDiscovering] = useState(false);
  const [discovered, setDiscovered] = useState<DiscoveredFleetNode[]>([]);
  const [discoverError, setDiscoverError] = useState<string | null>(null);

  const clusterStore = useClusterStore(null);

  const fetchData = async () => {
    try {
      const result = await invoke<FleetNetworkMap>("get_fleet_network_map");
      setData(result);
      setError(null);
      setLastRefresh(new Date());
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  };

  const fetchArtifacts = async () => {
    try {
      const result = await invoke<ArtifactEntry[]>("get_artifacts");
      setArtifacts(result);
    } catch {
      // Silently ignore
    }
  };

  const fetchDiscoveredNodes = async () => {
    setDiscovering(true);
    try {
      const rows = await invoke<DiscoveredFleetNode[]>("discover_fleet_nodes", { timeoutMs: 1600 });
      setDiscovered(rows);
      setDiscoverError(null);
    } catch (err) {
      setDiscoverError(String(err));
    } finally {
      setDiscovering(false);
    }
  };

  useEffect(() => {
    let active = true;
    fetchData();
    fetchArtifacts();
    fetchDiscoveredNodes();
    clusterStore.fetchProfiles().catch(() => {});
    const id = setInterval(() => {
      if (active) {
        fetchData();
        fetchArtifacts();
        fetchDiscoveredNodes();
      }
    }, 12000);
    return () => {
      active = false;
      clearInterval(id);
    };
  }, []);

  const handleAddDiscovered = async (node: DiscoveredFleetNode) => {
    const rawOs = (node.os || "linux").toLowerCase();
    const osType: "windows" | "linux" | "macos" = rawOs.includes("win")
      ? "windows"
      : rawOs.includes("darwin") || rawOs.includes("mac")
      ? "macos"
      : "linux";
    const defaultWorkspacePath = osType === "windows"
      ? "C:\\Users\\Public\\cortex-workspace"
      : "~/cortex-workspace";

    const nodeName = (node.hostname || node.instance_name || node.ip_address)
      .replace(/\.local$/i, "")
      .trim();

    const payload: FleetProfileCreate = {
      node_name: nodeName || `node-${node.ip_address.replace(/\./g, "-")}`,
      ip_address: node.ip_address,
      os_type: osType,
      username: node.username?.trim() || (osType === "windows" ? "Administrator" : "root"),
      auth_method: "ssh_key",
      auth_secret: "~/.ssh/id_ed25519",
      default_workspace_path: defaultWorkspacePath,
      env_vars: undefined,
    };

    await clusterStore.createProfile(payload);
    await clusterStore.fetchProfiles();
  };

  const handleSaveProfile = async (payload: Partial<FleetProfileCreate>, id?: number) => {
    try {
      if (id) {
        await clusterStore.updateProfile(id, payload);
      } else {
        if (!payload.auth_secret || !payload.auth_secret.trim()) {
          throw new Error("Auth Secret is required when creating a new machine profile.");
        }
        if (
          !payload.node_name ||
          !payload.ip_address ||
          !payload.os_type ||
          !payload.username ||
          !payload.auth_method ||
          !payload.default_workspace_path
        ) {
          throw new Error("Missing required profile fields.");
        }

        const createPayload: FleetProfileCreate = {
          node_name: payload.node_name,
          ip_address: payload.ip_address,
          os_type: payload.os_type,
          username: payload.username,
          auth_method: payload.auth_method,
          auth_secret: payload.auth_secret,
          default_workspace_path: payload.default_workspace_path,
          env_vars: payload.env_vars,
        };

        await clusterStore.createProfile(createPayload);
      }
    } catch (err) {
      throw err;
    }
  };

  const handleDeleteProfile = async (id: number) => {
    try {
      await clusterStore.deleteProfile(id);
    } catch (err) {
      // Error already shown in store
    }
  };

  const handleDeployProfile = async (profile: FleetProfile, authSecretOverride?: string) => {
    setDeployState((current) => ({ ...current, [profile.id]: "Deploying..." }));
    try {
      await invoke("trigger_fleet_bootstrap", {
        nodeName: profile.node_name,
        authSecretOverride,
      });

      const startedAt = Date.now();
      const timeoutMs = 30000;
      let online = false;
      while (Date.now() - startedAt < timeoutMs) {
        const map = await invoke<FleetNetworkMap>("get_fleet_network_map");
        const isNodeOnline = map.nodes.some((node) => node.hostname === profile.node_name);
        if (isNodeOnline) {
          online = true;
          break;
        }
        await new Promise((resolve) => window.setTimeout(resolve, 1500));
      }

      setDeployState((current) => ({
        ...current,
        [profile.id]: online ? "Online" : "Started (waiting for heartbeat)",
      }));

      await fetchData();
      await clusterStore.fetchProfiles();
    } catch (err) {
      setDeployState((current) => ({
        ...current,
        [profile.id]: `Failed: ${String(err)}`,
      }));
      throw err;
    }
  };

  const handleForceKill = async (profile: FleetProfile) => {
    setKillInProgress((current) => ({ ...current, [profile.id]: true }));
    setDeployState((current) => ({
      ...current,
      [profile.id]: "Force-killing jobs...",
    }));

    try {
      const result = await invoke<{ message?: string }>("force_kill_all_jobs", {
        nodeName: profile.node_name,
      });
      setDeployState((current) => ({
        ...current,
        [profile.id]: result?.message || "Jobs force-killed",
      }));
      await fetchData();
    } catch (err) {
      setDeployState((current) => ({
        ...current,
        [profile.id]: `Force kill failed: ${String(err)}`,
      }));
    } finally {
      setKillInProgress((current) => ({ ...current, [profile.id]: false }));
    }
  };

  if (loading) {
    return (
      <div className="flex flex-col items-center justify-center h-64 gap-3 animate-fade-in">
        <span className="w-6 h-6 rounded-full border-2 border-accent border-t-transparent animate-spin" />
        <span className="text-[13px] text-zinc-500">Connecting to fleet server…</span>
      </div>
    );
  }

  if (error || !data) {
    return (
      <div className="px-6 py-5 animate-fade-in">
        <h1 className="text-lg font-semibold text-zinc-100 mb-1">Fleet Command Dashboard</h1>
        <div className="mt-8 flex flex-col items-center gap-4 text-center">
          <span className="text-4xl select-none">📡</span>
          <p className="text-[14px] font-medium text-zinc-300">Fleet server unreachable</p>
          <p className="text-[12px] text-zinc-500 max-w-sm leading-relaxed">
            {error ?? "Unknown error"}<br />
            Make sure cortex-mcp is running, then try refreshing.
          </p>
          <button
            onClick={fetchData}
            className="mt-2 px-4 py-1.5 rounded-md bg-accent/10 hover:bg-accent/20 border border-accent/20 text-accent text-[12px] font-medium transition-colors"
          >
            Retry
          </button>
        </div>
      </div>
    );
  }

  const isOnline = data.fleet_status === "ONLINE";

  return (
    <div className="px-6 py-5 animate-fade-in space-y-6">
      {showOtaDialog && <OtaDialog onClose={() => setShowOtaDialog(false)} />}
      {showAddMachineModal && (
        <AddMachineModal
          profile={editingProfile}
          onClose={() => {
            setShowAddMachineModal(false);
            setEditingProfile(null);
          }}
          onSave={handleSaveProfile}
          onDeployStart={handleDeployProfile}
        />
      )}

      <div className="flex items-start justify-between gap-4">
        <div>
          <h1 className="text-lg font-semibold text-zinc-100">Fleet Command Dashboard</h1>
          <p className="text-[13px] text-zinc-500 mt-0.5">
            Real-time topology from the cortex-mcp Fleet Commander.
          </p>
        </div>
        <div className="flex items-center gap-3 flex-shrink-0">
          {lastRefresh && (
            <span className="text-[11px] text-zinc-600">
              Updated {lastRefresh.toLocaleTimeString()}
            </span>
          )}
          <button
            onClick={() => {
              setEditingProfile(null);
              setShowAddMachineModal(true);
            }}
            className="flex items-center gap-1.5 px-3 py-1.5 rounded-md bg-accent/10 hover:bg-accent/20 border border-accent/25 text-accent text-[12px] font-semibold transition-colors"
            title="Add a new offline machine profile to Fleet Vault"
          >
            <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
              <path d="M8 3v10M3 8h10" />
            </svg>
            Add Remote Machine
          </button>
          <button
            onClick={() => setShowOtaDialog(true)}
            className="flex items-center gap-1.5 px-3 py-1.5 rounded-md bg-orange-500/10 hover:bg-orange-500/20 border border-orange-500/25 text-orange-400 text-[12px] font-semibold transition-colors"
            title="Broadcast an OTA update command to all connected fleet nodes"
          >
            <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6"
              strokeLinecap="round" strokeLinejoin="round">
              <path d="M8 1.5 10.5 6H14l-3 2.5 1.5 4.5L8 10.5l-4.5 2.5 1.5-4.5L2 6h3.5z" />
            </svg>
            Broadcast OTA Update
          </button>
          <button
            onClick={fetchData}
            title="Refresh"
            className="p-1.5 rounded-md hover:bg-surface-3 text-zinc-500 hover:text-zinc-300 transition-colors"
          >
            <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6"
              strokeLinecap="round" strokeLinejoin="round">
              <path d="M2 8a6 6 0 1 0 1.5-3.9" />
              <path d="M2 4.5V8h3.5" />
            </svg>
          </button>
        </div>
      </div>

      {/* Phase 103: LAN auto-discovery via mDNS */}
      <section>
        <div className="flex items-center justify-between mb-3">
          <h2 className="text-[13px] font-semibold text-zinc-300">
            Discovered Nodes (mDNS)
            <span className="ml-2 text-[11px] text-zinc-600 font-normal">({discovered.length})</span>
          </h2>
          <button
            onClick={fetchDiscoveredNodes}
            disabled={discovering}
            className="px-2.5 py-1 rounded border border-border text-zinc-400 text-[11px] hover:bg-surface-3 transition-colors disabled:opacity-50"
          >
            {discovering ? "Scanning…" : "Scan LAN"}
          </button>
        </div>

        {discoverError ? (
          <div className="px-4 py-3 rounded-lg border border-red-500/25 bg-red-500/10 text-red-300 text-[12px]">
            {discoverError}
          </div>
        ) : discovered.length === 0 ? (
          <div className="px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            No `_cortex-remote._tcp.local` services found on this network.
          </div>
        ) : (
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full border-collapse">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Host</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">IP</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">OS/Arch</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Version</th>
                  <th className="px-4 py-2 text-right text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Action</th>
                </tr>
              </thead>
              <tbody>
                {discovered.map((node, index) => {
                  const exists = clusterStore.profiles.some((p) => p.ip_address === node.ip_address);
                  return (
                    <tr key={`${node.ip_address}-${node.instance_name}`} className={index % 2 === 0 ? "bg-surface-2 text-[12px]" : "bg-surface-1 text-[12px]"}>
                      <td className="px-4 py-2.5 text-zinc-200 font-medium">{node.hostname.replace(/\.local$/i, "")}</td>
                      <td className="px-4 py-2.5 text-zinc-400 font-mono text-[11px]">{node.ip_address}</td>
                      <td className="px-4 py-2.5 text-zinc-400 font-mono text-[11px]">{node.os || "unknown"} / {node.arch || "?"}</td>
                      <td className="px-4 py-2.5 text-zinc-500 font-mono text-[11px]">{node.version || "-"}</td>
                      <td className="px-4 py-2.5 text-right">
                        {exists ? (
                          <span className="text-[11px] text-emerald-400">Already in Fleet Vault</span>
                        ) : (
                          <button
                            onClick={() => handleAddDiscovered(node)}
                            className="px-2.5 py-1 rounded border border-accent/30 text-accent text-[11px] hover:bg-accent/10 transition-colors"
                          >
                            Add to Fleet Vault
                          </button>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* Offline Machine Profiles Section */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Offline Machine Profiles
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({clusterStore.profiles.length})</span>
        </h2>

        {clusterStore.profilesLoading ? (
          <div className="flex items-center gap-2 px-4 py-3 rounded-lg border border-border bg-surface-2 text-zinc-500 text-[12px]">
            <span className="w-3 h-3 rounded-full border border-zinc-500 border-t-transparent animate-spin" />
            Loading Fleet Vault profiles…
          </div>
        ) : clusterStore.profilesError ? (
          <div className="px-4 py-3 rounded-lg border border-red-500/25 bg-red-500/10 text-red-300 text-[12px] space-y-2">
            <p className="font-medium">Backend Offline: Error loading profiles</p>
            <p className="text-[11px]">{clusterStore.profilesError}</p>
            <button
              onClick={() => clusterStore.fetchProfiles()}
              className="mt-2 text-[11px] px-2 py-1 bg-red-500/20 hover:bg-red-500/30 rounded border border-red-500/40 transition-colors"
            >
              Retry
            </button>
          </div>
        ) : clusterStore.profiles.length === 0 ? (
          <div className="flex items-center gap-3 px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            No machine profiles yet. Click "Add Remote Machine" to create one.
          </div>
        ) : (
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full border-collapse">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Node</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">IP</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">OS</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Auth</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Env Vars</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Deploy Status</th>
                  <th className="px-4 py-2 text-right text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Actions</th>
                </tr>
              </thead>
              <tbody>
                {clusterStore.profiles.map((profile, index) => (
                  <tr key={profile.id} className={index % 2 === 0 ? "bg-surface-2 text-[12px]" : "bg-surface-1 text-[12px]"}>
                    <td className="px-4 py-2.5 text-zinc-200 font-medium">{profile.node_name}</td>
                    <td className="px-4 py-2.5 text-zinc-400 font-mono text-[11px]">{profile.ip_address}</td>
                    <td className="px-4 py-2.5 text-zinc-300">{profile.os_type}</td>
                    <td className="px-4 py-2.5 text-zinc-400">{profile.auth_method}</td>
                    <td className="px-4 py-2.5 text-zinc-400">
                      {Object.keys((profile.env_vars as Record<string, string>) ?? {}).length > 0 ? (
                        <span className="inline-block px-2 py-0.5 bg-accent/10 border border-accent/25 rounded text-accent text-[10px] font-mono">
                          {Object.keys(profile.env_vars as Record<string, string>).length}
                        </span>
                      ) : (
                        <span className="text-zinc-600">—</span>
                      )}
                    </td>
                    <td className="px-4 py-2.5 text-[11px]">
                      {deployState[profile.id] ? (
                        <span className="text-zinc-300">{deployState[profile.id]}</span>
                      ) : (
                        <span className="text-zinc-600">Idle</span>
                      )}
                    </td>
                    <td className="px-4 py-2.5 text-right">
                      <div className="inline-flex gap-2">
                        <button
                          onClick={() => handleDeployProfile(profile)}
                          className="px-2.5 py-1 rounded border border-emerald-500/30 text-emerald-300 text-[11px] hover:bg-emerald-500/10 transition-colors"
                        >
                          Deploy & Start
                        </button>
                        <button
                          onClick={() => handleForceKill(profile)}
                          disabled={Boolean(killInProgress[profile.id])}
                          className="px-2.5 py-1 rounded border border-amber-500/30 text-amber-300 text-[11px] hover:bg-amber-500/10 transition-colors disabled:opacity-50 disabled:cursor-not-allowed"
                        >
                          {killInProgress[profile.id] ? "Killing..." : "Force Kill"}
                        </button>
                        <button
                          onClick={() => {
                            setEditingProfile(profile);
                            setShowAddMachineModal(true);
                          }}
                          className="px-2.5 py-1 rounded border border-border text-zinc-300 text-[11px] hover:bg-surface-3 transition-colors"
                        >
                          Edit
                        </button>
                        <button
                          onClick={() => handleDeleteProfile(profile.id)}
                          className="px-2.5 py-1 rounded border border-red-500/30 text-red-400 text-[11px] hover:bg-red-500/10 transition-colors"
                        >
                          Delete
                        </button>
                      </div>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* Stats row */}
      <div className="grid grid-cols-4 gap-3">
        <StatCard label="Fleet Status" value={isOnline ? "ONLINE" : "OFFLINE"} sub={`${data.active_nodes_count} active node${data.active_nodes_count !== 1 ? "s" : ""}`} />
        <StatCard label="Active Mirrors" value={data.active_mirrors.length} />
        <StatCard label="Scheduled Jobs" value={data.schedules.length} />
        <StatCard label="Pipelines" value={data.pipelines.length} sub={data.pipelines.filter(p => p.status === "RUNNING").length + " running"} />
      </div>

      {/* Connected Nodes */}
      {data.nodes.length > 0 && (
        <section>
          <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">Connected Nodes</h2>
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-3">
            {data.nodes.map((node) => (
              <NodeCard key={node.hostname} node={node} />
            ))}
          </div>
        </section>
      )}

      {/* Active Mirrors */}
      {data.active_mirrors.length > 0 && (
        <section>
          <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">Active Mirrors</h2>
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Local</th>
                  <th className="px-2 text-center text-[10px] font-semibold text-zinc-600">→</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Remote</th>
                </tr>
              </thead>
              <tbody>
                {data.active_mirrors.map((mirror, i) => (
                  <MirrorRow key={`${mirror.local_workspace}-${i}`} mirror={mirror} index={i} />
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}

      {/* Scheduled Jobs */}
      {data.schedules.length > 0 && (
        <section>
          <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">Scheduled Tasks</h2>
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Job ID</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Node</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Tool</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Cron</th>
                </tr>
              </thead>
              <tbody>
                {data.schedules.map((job, i) => (
                  <ScheduleRow key={job.job_id} job={job} index={i} />
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}

      {/* Active Pipelines */}
      {data.pipelines.length > 0 && (
        <section>
          <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">Active Pipelines</h2>
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Pipeline ID</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Name</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Status</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Progress</th>
                </tr>
              </thead>
              <tbody>
                {data.pipelines.map((pipeline, i) => (
                  <PipelineRow key={pipeline.id} pipeline={pipeline} index={i} />
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}

      {/* Artifacts */}
      {artifacts.length > 0 && (
        <section>
          <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">Available Artifacts</h2>
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Filename</th>
                  <th className="px-4 py-2 text-right text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Size</th>
                  <th className="px-4 py-2 text-right text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Download</th>
                </tr>
              </thead>
              <tbody>
                {artifacts.map((artifact, i) => (
                  <ArtifactRow key={artifact.filename} artifact={artifact} index={i} />
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}
    </div>
  );
}
