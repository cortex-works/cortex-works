import { useEffect, useRef, useState, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";

const API = "http://127.0.0.1:47474";

// ─────────────────────────────────────────────────────────────────────────────
// Types — mirror the JSON returned by GET /fleet/network-map
// ─────────────────────────────────────────────────────────────────────────────

interface FleetNode {
  hostname: string;
  os: string;
  arch: string;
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

interface FleetProfile {
  id: number;
  node_name: string;
  ip_address: string;
  os_type: string;
  username: string;
  auth_method: "password" | "ssh_key";
  auth_secret: string;
  default_workspace_path: string;
  env_vars?: Record<string, string> | null;
  remote_binary_path?: string | null;
  is_online: boolean;
}

interface FleetProfilePayload {
  node_name: string;
  ip_address: string;
  os_type: "windows" | "linux" | "macos";
  username: string;
  auth_method: "password" | "ssh_key";
  auth_secret?: string;
  default_workspace_path: string;
  env_vars?: Record<string, string>;
}

type EnvRow = { key: string; value: string };

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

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

function envObjectToRows(env?: Record<string, string> | null): EnvRow[] {
  if (!env || typeof env !== "object") return [];
  return Object.entries(env).map(([key, value]) => ({ key, value: String(value ?? "") }));
}

function envRowsToObject(rows: EnvRow[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const row of rows) {
    const key = row.key.trim();
    if (!key) continue;
    out[key] = row.value;
  }
  return out;
}

// ─────────────────────────────────────────────────────────────────────────────
// Sub-components
// ─────────────────────────────────────────────────────────────────────────────

function StatusBadge({ status }: { status: "ONLINE" | "OFFLINE" }) {
  const online = status === "ONLINE";
  return (
    <span
      className={[
        "inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[12px] font-semibold select-none",
        online
          ? "bg-emerald-500/10 text-emerald-400 ring-1 ring-emerald-500/25"
          : "bg-zinc-500/10   text-zinc-500   ring-1 ring-zinc-500/25",
      ].join(" ")}
    >
      <span
        className={[
          "w-1.5 h-1.5 rounded-full",
          online ? "bg-emerald-500 animate-pulse" : "bg-zinc-500",
        ].join(" ")}
      />
      {online ? "ONLINE" : "OFFLINE"}
    </span>
  );
}

function NodeCard({ node }: { node: FleetNode }) {
  return (
    <div className="flex items-start gap-3 p-4 rounded-xl border border-border bg-surface-2 hover:bg-surface-3 transition-colors duration-150">
      <span className="text-2xl leading-none mt-0.5 select-none">{osIcon(node.os)}</span>
      <div className="flex flex-col gap-1 min-w-0 flex-1">
        <span className="text-[13px] font-semibold text-zinc-100 truncate">{node.hostname}</span>
        <div className="flex items-center gap-1.5 flex-wrap">
          <span className="text-[10px] px-1.5 py-0.5 rounded bg-zinc-800 text-zinc-400 border border-zinc-700 font-mono">
            {node.os}
          </span>
          <span className="text-[10px] px-1.5 py-0.5 rounded bg-zinc-800 text-zinc-400 border border-zinc-700 font-mono">
            {node.arch}
          </span>
        </div>
      </div>
      {/* Connected indicator */}
      <span className="mt-1 w-2 h-2 rounded-full bg-emerald-500 shadow-[0_0_6px_rgba(52,211,153,0.6)] flex-shrink-0" />
    </div>
  );
}

function MirrorRow({ mirror, index }: { mirror: ActiveMirror; index: number }) {
  const dest = mirror.target_path
    ? `${mirror.target_node}:${shortPath(mirror.target_path)}`
    : mirror.target_node;

  return (
    <tr
      className={[
        "text-[12px]",
        index % 2 === 0 ? "bg-surface-2" : "bg-surface-1",
      ].join(" ")}
    >
      <td className="px-4 py-2.5 font-mono text-zinc-400 max-w-[220px] truncate" title={mirror.local_workspace}>
        {shortPath(mirror.local_workspace)}
      </td>
      <td className="px-2 py-2.5 text-zinc-600 text-center select-none">→</td>
      <td className="px-4 py-2.5 text-zinc-200 font-medium truncate" title={dest}>
        {dest}
      </td>
    </tr>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Header stat card
// ─────────────────────────────────────────────────────────────────────────────

function StatCard({ label, value, sub }: { label: string; value: string | number; sub?: string }) {
  return (
    <div className="flex flex-col gap-1 px-5 py-4 rounded-xl border border-border bg-surface-2">
      <span className="text-[11px] font-semibold uppercase tracking-widest text-zinc-600">{label}</span>
      <span className="text-[22px] font-bold text-zinc-100 leading-none">{value}</span>
      {sub && <span className="text-[11px] text-zinc-500">{sub}</span>}
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Scheduled Tasks table
// ─────────────────────────────────────────────────────────────────────────────

function ScheduleRow({ job, index }: { job: ScheduledJob; index: number }) {
  return (
    <tr className={["text-[12px]", index % 2 === 0 ? "bg-surface-2" : "bg-surface-1"].join(" ")}>
      <td className="px-4 py-2.5 font-mono text-zinc-500 text-[11px] max-w-[180px] truncate" title={job.job_id}>
        {job.job_id.slice(0, 8)}…
      </td>
      <td className="px-4 py-2.5 font-medium text-zinc-200 truncate">{job.target_node}</td>
      <td className="px-4 py-2.5 font-mono text-zinc-300 truncate">{job.tool_name}</td>
      <td className="px-4 py-2.5 font-mono text-zinc-400 text-[11px]">{job.cron_expr}</td>
    </tr>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Active Pipelines table
// ─────────────────────────────────────────────────────────────────────────────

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
    <tr className={["text-[12px]", index % 2 === 0 ? "bg-surface-2" : "bg-surface-1"].join(" ")}>
      <td className="px-4 py-2.5 font-mono text-zinc-500 text-[11px] max-w-[180px] truncate" title={pipeline.id}>
        {pipeline.id.slice(0, 8)}…
      </td>
      <td className="px-4 py-2.5 font-medium text-zinc-200 truncate">{pipeline.name}</td>
      <td className="px-4 py-2.5">
        <PipelineStatusBadge status={pipeline.status} />
      </td>
      <td className="px-4 py-2.5 text-zinc-400 tabular-nums">{progress}</td>
    </tr>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Artifact row
// ─────────────────────────────────────────────────────────────────────────────

function ArtifactRow({ artifact, index }: { artifact: ArtifactEntry; index: number }) {
  return (
    <tr className={["text-[12px]", index % 2 === 0 ? "bg-surface-2" : "bg-surface-1"].join(" ")}>
      <td className="px-4 py-2.5 font-mono text-zinc-300 truncate max-w-[300px]" title={artifact.filename}>
        {artifact.filename}
      </td>
      <td className="px-4 py-2.5 text-zinc-500 tabular-nums text-right">
        {formatBytes(artifact.size_bytes)}
      </td>
      <td className="px-4 py-2.5">
        <a
          href={artifact.download_url}
          target="_blank"
          rel="noreferrer"
          className="inline-flex items-center gap-1 text-accent text-[11px] font-medium hover:underline"
        >
          <svg className="w-3 h-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6"
            strokeLinecap="round" strokeLinejoin="round">
            <path d="M8 2v9M4.5 7.5 8 11l3.5-3.5M2 13h12" />
          </svg>
          Download
        </a>
      </td>
    </tr>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// OTA dialog
// ─────────────────────────────────────────────────────────────────────────────

const DEFAULT_OTA_TEMPLATE =
  "https://github.com/your-org/cortex-remote/releases/latest/download/cortex-remote-{os}-{arch}.tar.gz";

function OtaDialog({
  onClose,
}: {
  onClose: () => void;
}) {
  const [template, setTemplate] = useState(DEFAULT_OTA_TEMPLATE);
  const [loading, setLoading]   = useState(false);
  const [result, setResult]     = useState<string | null>(null);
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
      onClick={(e) => { if (e.target === e.currentTarget) onClose(); }}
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
            Use <code className="text-zinc-400 bg-zinc-800 px-1 rounded text-[10px]">{"{os}"}</code> and{" "}
            <code className="text-zinc-400 bg-zinc-800 px-1 rounded text-[10px]">{"{arch}"}</code> as per-node placeholders.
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

function FleetProfileDialog({
  profile,
  onClose,
  onSave,
}: {
  profile: FleetProfile | null;
  onClose: () => void;
  onSave: (payload: FleetProfilePayload, id?: number) => Promise<void>;
}) {
  const [nodeName, setNodeName] = useState(profile?.node_name ?? "");
  const [ipAddress, setIpAddress] = useState(profile?.ip_address ?? "");
  const [osType, setOsType] = useState<"windows" | "linux" | "macos">(
    (profile?.os_type as "windows" | "linux" | "macos") ?? "linux"
  );
  const [username, setUsername] = useState(profile?.username ?? "");
  const [authMethod, setAuthMethod] = useState<"password" | "ssh_key">(
    profile?.auth_method ?? "password"
  );
  const [authSecret, setAuthSecret] = useState("");
  const [workspacePath, setWorkspacePath] = useState(profile?.default_workspace_path ?? "");
  const [envRows, setEnvRows] = useState<EnvRow[]>(
    envObjectToRows((profile?.env_vars as Record<string, string> | null) ?? null)
  );
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const setEnvRow = (index: number, key: "key" | "value", value: string) => {
    setEnvRows((prev) =>
      prev.map((row, i) => (i === index ? { ...row, [key]: value } : row))
    );
  };

  const addEnvRow = () => setEnvRows((prev) => [...prev, { key: "", value: "" }]);
  const removeEnvRow = (index: number) => setEnvRows((prev) => prev.filter((_, i) => i !== index));

  const submit = async () => {
    setSaving(true);
    setError(null);
    try {
      const payload: FleetProfilePayload = {
        node_name: nodeName.trim(),
        ip_address: ipAddress.trim(),
        os_type: osType,
        username: username.trim(),
        auth_method: authMethod,
        default_workspace_path: workspacePath.trim(),
      };

      if (authSecret.trim()) {
        payload.auth_secret = authSecret;
      }

      const envVars = envRowsToObject(envRows);
      if (Object.keys(envVars).length > 0) {
        payload.env_vars = envVars;
      }

      if (!payload.node_name || !payload.ip_address || !payload.username || !payload.default_workspace_path) {
        throw new Error("node_name, ip_address, username, and default_workspace_path are required");
      }

      if (!profile && !payload.auth_secret) {
        throw new Error("auth_secret is required when creating a machine profile");
      }

      await onSave(payload, profile?.id);
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 bg-black/60 backdrop-blur-sm flex items-center justify-center z-50"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="bg-surface-1 border border-border rounded-2xl p-6 w-[760px] max-w-[95vw] max-h-[90vh] overflow-auto flex flex-col gap-4 shadow-2xl">
        <div className="flex items-start justify-between gap-3">
          <div>
            <h3 className="text-[15px] font-semibold text-zinc-100">
              {profile ? "Edit Machine Profile" : "Add Machine Profile"}
            </h3>
            <p className="text-[12px] text-zinc-500 mt-0.5">
              Configure offline Fleet Vault node details and environment variables.
            </p>
          </div>
          <button
            onClick={onClose}
            className="p-1 rounded text-zinc-600 hover:text-zinc-300 hover:bg-surface-3 transition-colors"
          >
            <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
              <path d="M3 3l10 10M13 3L3 13" />
            </svg>
          </button>
        </div>

        <div className="grid grid-cols-2 gap-3">
          <label className="text-[12px] text-zinc-400 flex flex-col gap-1">
            Node Name
            <input value={nodeName} onChange={(e) => setNodeName(e.target.value)} className="px-3 py-2 rounded-lg bg-surface-3 border border-border text-zinc-200" />
          </label>
          <label className="text-[12px] text-zinc-400 flex flex-col gap-1">
            IP Address
            <input value={ipAddress} onChange={(e) => setIpAddress(e.target.value)} className="px-3 py-2 rounded-lg bg-surface-3 border border-border text-zinc-200" />
          </label>
          <label className="text-[12px] text-zinc-400 flex flex-col gap-1">
            OS Type
            <select value={osType} onChange={(e) => setOsType(e.target.value as "windows" | "linux" | "macos")} className="px-3 py-2 rounded-lg bg-surface-3 border border-border text-zinc-200">
              <option value="windows">windows</option>
              <option value="linux">linux</option>
              <option value="macos">macos</option>
            </select>
          </label>
          <label className="text-[12px] text-zinc-400 flex flex-col gap-1">
            Username
            <input value={username} onChange={(e) => setUsername(e.target.value)} className="px-3 py-2 rounded-lg bg-surface-3 border border-border text-zinc-200" />
          </label>
          <label className="text-[12px] text-zinc-400 flex flex-col gap-1">
            Auth Method
            <select value={authMethod} onChange={(e) => setAuthMethod(e.target.value as "password" | "ssh_key")} className="px-3 py-2 rounded-lg bg-surface-3 border border-border text-zinc-200">
              <option value="password">password</option>
              <option value="ssh_key">ssh_key</option>
            </select>
          </label>
          <label className="text-[12px] text-zinc-400 flex flex-col gap-1">
            Auth Secret {profile ? "(leave blank to keep current)" : ""}
            <input type="password" value={authSecret} onChange={(e) => setAuthSecret(e.target.value)} className="px-3 py-2 rounded-lg bg-surface-3 border border-border text-zinc-200" />
          </label>
        </div>

        <label className="text-[12px] text-zinc-400 flex flex-col gap-1">
          Default Workspace Path
          <input value={workspacePath} onChange={(e) => setWorkspacePath(e.target.value)} className="px-3 py-2 rounded-lg bg-surface-3 border border-border text-zinc-200" />
        </label>

        <div className="rounded-xl border border-border p-3 bg-surface-2">
          <div className="flex items-center justify-between mb-2">
            <h4 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">Environment Variables</h4>
            <button onClick={addEnvRow} className="px-2.5 py-1 rounded-md bg-accent/10 border border-accent/25 text-accent text-[11px] font-medium">
              Add Variable
            </button>
          </div>

          {envRows.length === 0 ? (
            <p className="text-[11px] text-zinc-600">No custom env vars configured for this machine.</p>
          ) : (
            <div className="space-y-2">
              {envRows.map((row, index) => (
                <div key={index} className="grid grid-cols-[1fr_1fr_auto] gap-2">
                  <input
                    placeholder="KEY"
                    value={row.key}
                    onChange={(e) => setEnvRow(index, "key", e.target.value)}
                    className="px-2.5 py-1.5 rounded-md bg-surface-3 border border-border text-zinc-200 text-[12px] font-mono"
                  />
                  <input
                    placeholder="value"
                    value={row.value}
                    onChange={(e) => setEnvRow(index, "value", e.target.value)}
                    className="px-2.5 py-1.5 rounded-md bg-surface-3 border border-border text-zinc-200 text-[12px] font-mono"
                  />
                  <button
                    onClick={() => removeEnvRow(index)}
                    className="px-2 py-1.5 rounded-md border border-red-500/30 text-red-400 text-[11px]"
                  >
                    Remove
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>

        {error && <p className="text-[12px] text-red-400">{error}</p>}

        <div className="flex justify-end gap-2.5">
          <button onClick={onClose} className="px-4 py-1.5 rounded-lg border border-border text-zinc-400 text-[12px] font-medium hover:bg-surface-3">
            Cancel
          </button>
          <button
            onClick={submit}
            disabled={saving}
            className="px-4 py-1.5 rounded-lg bg-accent/15 hover:bg-accent/25 border border-accent/30 text-accent text-[12px] font-semibold disabled:opacity-50"
          >
            {saving ? "Saving..." : profile ? "Save Changes" : "Create Machine"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// FleetPage
// ─────────────────────────────────────────────────────────────────────────────

export default function FleetPage() {
  const [data, setData]       = useState<FleetNetworkMap | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError]     = useState<string | null>(null);
  const [lastRefresh, setLastRefresh] = useState<Date | null>(null);
  const [artifacts, setArtifacts]     = useState<ArtifactEntry[]>([]);
  const [profiles, setProfiles] = useState<FleetProfile[]>([]);
  const [profilesLoading, setProfilesLoading] = useState(false);
  const [profilesError, setProfilesError] = useState<string | null>(null);
  const [showProfileDialog, setShowProfileDialog] = useState(false);
  const [editingProfile, setEditingProfile] = useState<FleetProfile | null>(null);
  const [showOtaDialog, setShowOtaDialog] = useState(false);

  const fetchData = useCallback(async () => {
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
  }, []);

  const fetchArtifacts = useCallback(async () => {
    try {
      const result = await invoke<ArtifactEntry[]>("get_artifacts");
      setArtifacts(result);
    } catch {
      // Fleet may not be running yet — silently ignore
    }
  }, []);

  const fetchProfiles = useCallback(async () => {
    setProfilesLoading(true);
    try {
      const res = await fetch(`${API}/api/fleet/profiles`);
      if (!res.ok) throw new Error(await res.text());
      const payload = (await res.json()) as FleetProfile[];
      setProfiles(payload);
      setProfilesError(null);
    } catch (err) {
      setProfilesError(String(err));
    } finally {
      setProfilesLoading(false);
    }
  }, []);

  const saveProfile = useCallback(async (payload: FleetProfilePayload, id?: number) => {
    const isEdit = typeof id === "number";
    const res = await fetch(
      isEdit ? `${API}/api/fleet/profiles/${id}` : `${API}/api/fleet/profiles`,
      {
        method: isEdit ? "PUT" : "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      }
    );
    if (!res.ok) {
      throw new Error(await res.text());
    }
    await fetchProfiles();
  }, [fetchProfiles]);

  const deleteProfile = useCallback(async (id: number) => {
    const confirmed = window.confirm("Delete this machine profile from Fleet Vault?");
    if (!confirmed) return;

    const res = await fetch(`${API}/api/fleet/profiles/${id}`, { method: "DELETE" });
    if (!res.ok) {
      throw new Error(await res.text());
    }
    await fetchProfiles();
  }, [fetchProfiles]);

  // Initial load + auto-refresh every 5 s
  useEffect(() => {
    let active = true;
    fetchData();
    fetchArtifacts();
    fetchProfiles();
    const id = setInterval(() => {
      if (active) {
        fetchData();
        fetchArtifacts();
      }
    }, 5000);
    return () => {
      active = false;
      clearInterval(id);
    };
  }, [fetchData, fetchArtifacts, fetchProfiles]);

  // ── Loading ───────────────────────────────────────────────────────────────
  if (loading) {
    return (
      <div className="flex flex-col items-center justify-center h-64 gap-3 animate-fade-in">
        <span className="w-6 h-6 rounded-full border-2 border-accent border-t-transparent animate-spin" />
        <span className="text-[13px] text-zinc-500">Connecting to fleet server…</span>
      </div>
    );
  }

  // ── Offline / error ───────────────────────────────────────────────────────
  if (error || !data) {
    return (
      <div className="px-6 py-5 animate-fade-in">
        <h1 className="text-lg font-semibold text-zinc-100 mb-1">Fleet Command Dashboard</h1>
        <div className="mt-8 flex flex-col items-center gap-4 text-center">
          <span className="text-4xl select-none">📡</span>
          <p className="text-[14px] font-medium text-zinc-300">Fleet server unreachable</p>
          <p className="text-[12px] text-zinc-500 max-w-sm leading-relaxed">
            {error ?? "Unknown error"}<br />
            Make sure <code className="px-1 bg-zinc-800 rounded text-zinc-300 text-[11px]">cortex-mcp</code> is running,
            then try refreshing.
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
      {showProfileDialog && (
        <FleetProfileDialog
          profile={editingProfile}
          onClose={() => {
            setShowProfileDialog(false);
            setEditingProfile(null);
          }}
          onSave={saveProfile}
        />
      )}

      {/* ── Page header ─────────────────────────────────────────────────── */}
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
              setShowProfileDialog(true);
            }}
            className="flex items-center gap-1.5 px-3 py-1.5 rounded-md bg-accent/10 hover:bg-accent/20 border border-accent/25 text-accent text-[12px] font-semibold transition-colors"
            title="Add a new offline machine profile to Fleet Vault"
          >
            <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
              <path d="M8 3v10M3 8h10" />
            </svg>
            Add Machine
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

      {/* ── Fleet Vault machine profiles ─────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Offline Machine Profiles
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({profiles.length})</span>
        </h2>

        {profilesLoading ? (
          <div className="flex items-center gap-2 px-4 py-3 rounded-lg border border-border bg-surface-2 text-zinc-500 text-[12px]">
            <span className="w-3 h-3 rounded-full border border-zinc-500 border-t-transparent animate-spin" />
            Loading Fleet Vault profiles...
          </div>
        ) : profilesError ? (
          <div className="px-4 py-3 rounded-lg border border-red-500/25 bg-red-500/10 text-red-300 text-[12px]">
            {profilesError}
          </div>
        ) : profiles.length === 0 ? (
          <div className="flex items-center gap-3 px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            No machine profiles yet. Click "Add Machine" to create your first Fleet Vault profile.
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
                  <th className="px-4 py-2 text-right text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Actions</th>
                </tr>
              </thead>
              <tbody>
                {profiles.map((profile, index) => (
                  <tr key={profile.id} className={["text-[12px]", index % 2 === 0 ? "bg-surface-2" : "bg-surface-1"].join(" ")}>
                    <td className="px-4 py-2.5 text-zinc-200 font-medium">{profile.node_name}</td>
                    <td className="px-4 py-2.5 text-zinc-400 font-mono">{profile.ip_address}</td>
                    <td className="px-4 py-2.5 text-zinc-300">{profile.os_type}</td>
                    <td className="px-4 py-2.5 text-zinc-400">{profile.auth_method}</td>
                    <td className="px-4 py-2.5 text-zinc-400">{Object.keys((profile.env_vars as Record<string, string>) ?? {}).length}</td>
                    <td className="px-4 py-2.5 text-right">
                      <div className="inline-flex gap-2">
                        <button
                          onClick={() => {
                            setEditingProfile(profile);
                            setShowProfileDialog(true);
                          }}
                          className="px-2.5 py-1 rounded border border-border text-zinc-300 text-[11px] hover:bg-surface-3"
                        >
                          Edit
                        </button>
                        <button
                          onClick={() => void deleteProfile(profile.id).catch((err) => setProfilesError(String(err)))}
                          className="px-2.5 py-1 rounded border border-red-500/30 text-red-400 text-[11px]"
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

      {/* ── Stat cards row ───────────────────────────────────────────────── */}
      <div className="grid grid-cols-4 gap-3">
        <div className="flex flex-col gap-1 px-5 py-4 rounded-xl border border-border bg-surface-2">
          <span className="text-[11px] font-semibold uppercase tracking-widest text-zinc-600">Fleet Status</span>
          <div className="mt-1">
            <StatusBadge status={data.fleet_status} />
          </div>
        </div>
        <StatCard
          label="Active Nodes"
          value={data.active_nodes_count}
          sub={isOnline ? "connected to hub" : "no nodes connected"}
        />
        <StatCard
          label="Scheduled Jobs"
          value={data.schedules.length}
          sub={data.schedules.length === 0 ? "no jobs scheduled" : "cron jobs active"}
        />
        <StatCard
          label="Pipelines"
          value={data.pipelines.length}
          sub={data.pipelines.filter(p => p.status === "RUNNING").length + " running"}
        />
      </div>

      {/* ── Active nodes ─────────────────────────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Active Nodes
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({data.nodes.length})</span>
        </h2>

        {data.nodes.length === 0 ? (
          <div className="flex flex-col items-center justify-center gap-3 py-10 rounded-xl border border-dashed border-zinc-800 bg-surface-2 text-center">
            <span className="text-3xl select-none">🛰️</span>
            <p className="text-[13px] font-medium text-zinc-400">No remote nodes currently connected.</p>
            <p className="text-[12px] text-zinc-600 max-w-xs leading-relaxed">
              Run the install script on a target machine to add nodes to your fleet.
            </p>
            <code className="mt-1 text-[11px] px-3 py-1.5 rounded-md bg-zinc-900 border border-zinc-700 text-zinc-300 font-mono select-all">
              curl -fsSL …/install_remote.sh | sudo bash -s -- --hub-host &lt;this-host&gt;
            </code>
          </div>
        ) : (
          <div className="grid grid-cols-2 gap-3">
            {data.nodes.map((node) => (
              <NodeCard key={node.hostname} node={node} />
            ))}
          </div>
        )}
      </section>

      {/* ── Active mirrors ───────────────────────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Active Mirror Links
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({data.active_mirrors.length})</span>
        </h2>

        {data.active_mirrors.length === 0 ? (
          <div className="flex items-center gap-3 px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            <svg className="w-4 h-4 flex-shrink-0" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
              strokeLinecap="round" strokeLinejoin="round">
              <circle cx="8" cy="8" r="6.5" />
              <path d="M8 5v3.5M8 10.5v.5" strokeWidth="1.8" />
            </svg>
            No mirror links active. Use{" "}
            <code className="px-1 bg-zinc-800 rounded text-zinc-400 text-[10px]">cortex_fleet_link_mirror</code>
            {" "}to start real-time AST sync to a remote node.
          </div>
        ) : (
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full border-collapse">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
                    Local Workspace
                  </th>
                  <th className="px-2 py-2 w-8" />
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
                    Target Node : Path
                  </th>
                </tr>
              </thead>
              <tbody>
                {data.active_mirrors.map((mirror, i) => (
                  <MirrorRow key={mirror.local_workspace} mirror={mirror} index={i} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* ── Scheduled Tasks ──────────────────────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Scheduled Tasks
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({data.schedules.length})</span>
        </h2>

        {data.schedules.length === 0 ? (
          <div className="flex items-center gap-3 px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            No recurring jobs scheduled. Use{" "}
            <code className="px-1 bg-zinc-800 rounded text-zinc-400 text-[10px]">cortex_fleet_schedule_task</code>
            {" "}to set up cron-based automation.
          </div>
        ) : (
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full border-collapse">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Job ID</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Target Node</th>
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
        )}
      </section>

      {/* ── Active Pipelines ─────────────────────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Active Pipelines
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({data.pipelines.length})</span>
        </h2>

        {data.pipelines.length === 0 ? (
          <div className="flex items-center gap-3 px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            No pipelines have been run. Use{" "}
            <code className="px-1 bg-zinc-800 rounded text-zinc-400 text-[10px]">cortex_fleet_run_pipeline</code>
            {" "}to orchestrate multi-step fleet workflows.
          </div>
        ) : (
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full border-collapse">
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
        )}
      </section>

      {/* ── Generated Artifacts ──────────────────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Generated Artifacts
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({artifacts.length})</span>
        </h2>

        {artifacts.length === 0 ? (
          <div className="flex items-center gap-3 px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            <svg className="w-4 h-4 flex-shrink-0" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
              strokeLinecap="round" strokeLinejoin="round">
              <path d="M4 13V6l4-4 4 4v7H4z" />
              <path d="M6 13V9h4v4" />
            </svg>
            No packaged workspaces found. Use{" "}
            <code className="px-1 bg-zinc-800 rounded text-zinc-400 text-[10px]">cortex_os_archive_workspace</code>
            {" "}to export a workspace as a distributable archive.
          </div>
        ) : (
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full border-collapse">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">File</th>
                  <th className="px-4 py-2 text-right text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Size</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Action</th>
                </tr>
              </thead>
              <tbody>
                {artifacts.map((a, i) => (
                  <ArtifactRow key={a.filename} artifact={a} index={i} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

    </div>
  );
}
