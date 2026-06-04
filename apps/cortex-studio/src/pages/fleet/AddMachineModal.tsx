import { useEffect, useRef, useState } from "react";
import { FleetProfile, FleetProfileCreate } from "./useClusterStore";

// ─────────────────────────────────────────────────────────────────────────────
// Props
// ─────────────────────────────────────────────────────────────────────────────

interface AddMachineModalProps {
  profile: FleetProfile | null;
  onClose: () => void;
  onSave: (payload: Partial<FleetProfileCreate>, id?: number) => Promise<void>;
  onDeployStart?: (profile: FleetProfile, authSecretOverride?: string) => Promise<void>;
}

// ─────────────────────────────────────────────────────────────────────────────
// Form state
// ─────────────────────────────────────────────────────────────────────────────

interface FormState {
  nodeName: string;
  ipAddress: string;
  osType: "windows" | "linux" | "macos";
  username: string;
  authMethod: "password" | "ssh_key";
  authSecret: string;
  workspacePath: string;
}

interface EnvRow {
  key: string;
  value: string;
}

interface VerifyResponse {
  ok?: boolean;
  status?: string;
  message?: string;
  stdout?: string;
  stderr?: string;
}

const DEFAULT_WORKSPACE_PATHS: Record<FormState["osType"], string> = {
  linux: "/tmp/cortex-workspace",
  macos: "/tmp/cortex-workspace",
  windows: "C:\\cortex-workspace",
};
const API_BASE = "http://127.0.0.1:47474";

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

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

function isKnownDefaultWorkspacePath(path: string): boolean {
  return Object.values(DEFAULT_WORKSPACE_PATHS).includes(path.trim());
}

function buildProfilePayload(form: FormState, envRows: EnvRow[], profile: FleetProfile | null): Partial<FleetProfileCreate> {
  const payload: Partial<FleetProfileCreate> = {
    node_name: form.nodeName.trim(),
    ip_address: form.ipAddress.trim(),
    os_type: form.osType,
    username: form.username.trim(),
    auth_method: form.authMethod,
    default_workspace_path: form.workspacePath.trim(),
  };

  if (profile) {
    if (form.authSecret.trim()) {
      payload.auth_secret = form.authSecret;
    }
  } else {
    payload.auth_secret = form.authSecret;
  }

  const envVars = envRowsToObject(envRows);
  if (Object.keys(envVars).length > 0) {
    payload.env_vars = envVars;
  }

  return payload;
}

// ─────────────────────────────────────────────────────────────────────────────
// AddMachineModal
// ─────────────────────────────────────────────────────────────────────────────

export default function AddMachineModal({ profile, onClose, onSave, onDeployStart }: AddMachineModalProps) {
  const [form, setForm] = useState<FormState>({
    nodeName: profile?.node_name ?? "",
    ipAddress: profile?.ip_address ?? "",
    osType: (profile?.os_type as "windows" | "linux" | "macos") ?? "linux",
    username: profile?.username ?? "",
    authMethod: profile?.auth_method ?? "password",
    authSecret: "",
    workspacePath: profile?.default_workspace_path ?? "",
  });

  const [envRows, setEnvRows] = useState<EnvRow[]>(
    envObjectToRows((profile?.env_vars as Record<string, string> | null) ?? null)
  );

  const [submitting, setSubmitting] = useState(false);
  const [verifying, setVerifying] = useState(false);
  const [deploying, setDeploying] = useState(false);
  const [verifyResult, setVerifyResult] = useState<VerifyResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const nodeNameRef = useRef<HTMLInputElement>(null);

  // Focus node name field on mount
  useEffect(() => nodeNameRef.current?.focus(), []);

  // Close on Escape
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  // Keep workspace defaults in sync with OS selection unless the user entered a custom path.
  useEffect(() => {
    setForm((prev) => {
      const nextDefault = DEFAULT_WORKSPACE_PATHS[prev.osType];
      const currentPath = prev.workspacePath.trim();

      if (currentPath !== "" && !isKnownDefaultWorkspacePath(currentPath)) {
        return prev;
      }

      if (prev.workspacePath === nextDefault) {
        return prev;
      }

      return { ...prev, workspacePath: nextDefault };
    });
  }, [form.osType]);

  // ── Form change handlers ────────────────────────────────────────────────

  function patch(field: keyof FormState, value: string) {
    setForm((prev) => ({ ...prev, [field]: value }));
    setError(null);
    setVerifyResult(null);
  }

  function setEnvRow(index: number, key: "key" | "value", value: string) {
    setEnvRows((prev) =>
      prev.map((row, i) => (i === index ? { ...row, [key]: value } : row))
    );
  }

  function addEnvRow() {
    setEnvRows((prev) => [...prev, { key: "", value: "" }]);
  }

  function removeEnvRow(index: number) {
    setEnvRows((prev) => prev.filter((_, i) => i !== index));
  }

  // ── Submit ──────────────────────────────────────────────────────────────

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();

    // Validation
    if (!form.nodeName.trim()) {
      setError("Node Name is required.");
      return;
    }
    if (!form.ipAddress.trim()) {
      setError("IP Address is required.");
      return;
    }
    if (!form.username.trim()) {
      setError("Username is required.");
      return;
    }
    if (!form.workspacePath.trim()) {
      setError("Default Workspace Path is required.");
      return;
    }
    if (!profile && !form.authSecret.trim()) {
      setError("Auth Secret is required when creating a new machine profile.");
      return;
    }

    setSubmitting(true);
    setError(null);

    try {
      const payload = buildProfilePayload(form, envRows, profile);

      await onSave(payload, profile?.id);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  }

  async function handleVerifyConnection() {
    if (!form.ipAddress.trim()) {
      setError("IP Address is required before verification.");
      return;
    }
    if (!form.username.trim()) {
      setError("Username is required before verification.");
      return;
    }
    if (!form.workspacePath.trim()) {
      setError("Default Workspace Path is required before verification.");
      return;
    }
    if (!profile && !form.authSecret.trim()) {
      setError("Auth Secret is required before verification.");
      return;
    }

    setError(null);
    setVerifying(true);
    setVerifyResult(null);

    try {
      const response = await fetch(`${API_BASE}/api/fleet/verify`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          profile_id: profile?.id,
          node_name: form.nodeName.trim() || undefined,
          ip_address: form.ipAddress.trim(),
          os_type: form.osType,
          username: form.username.trim(),
          auth_method: form.authMethod,
          auth_secret: form.authSecret.trim() || undefined,
          default_workspace_path: form.workspacePath.trim(),
        }),
      });

      const payload = (await response.json().catch(() => ({}))) as VerifyResponse;
      if (!response.ok && !payload.message) {
        throw new Error(`Verification failed with status ${response.status}`);
      }

      setVerifyResult({
        ok: payload.ok === true,
        status: payload.status,
        message: payload.message ?? (payload.ok ? "Connection verified." : "Verification failed."),
        stdout: payload.stdout,
        stderr: payload.stderr,
      });
    } catch (err) {
      setVerifyResult({
        ok: false,
        status: "verify_error",
        message: err instanceof Error ? err.message : "Failed to verify connection.",
      });
    } finally {
      setVerifying(false);
    }
  }

  async function handleDeployStart() {
    if (!profile || !onDeployStart) {
      return;
    }

    if (!form.nodeName.trim()) {
      setError("Node Name is required before deploy.");
      return;
    }
    if (!form.ipAddress.trim()) {
      setError("IP Address is required before deploy.");
      return;
    }
    if (!form.username.trim()) {
      setError("Username is required before deploy.");
      return;
    }
    if (!form.workspacePath.trim()) {
      setError("Default Workspace Path is required before deploy.");
      return;
    }

    setError(null);
    setDeploying(true);
    try {
      const payload = buildProfilePayload(form, envRows, profile);
      await onSave(payload, profile.id);
      const authSecretOverride = form.authSecret.trim() || undefined;

      await onDeployStart({
        ...profile,
        node_name: form.nodeName.trim(),
        ip_address: form.ipAddress.trim(),
        os_type: form.osType,
        username: form.username.trim(),
        auth_method: form.authMethod,
        default_workspace_path: form.workspacePath.trim(),
      }, authSecretOverride);

      setVerifyResult({
        ok: true,
        status: "deploying",
        message: "Deploy started. Waiting for node to come online...",
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setDeploying(false);
    }
  }

  // ── Render ──────────────────────────────────────────────────────────────

  const inputCls = [
    "w-full bg-surface-3 border border-border rounded-lg px-3 py-2",
    "text-[13px] text-zinc-200 placeholder:text-zinc-600",
    "focus:outline-none focus:border-accent/60 focus:ring-1 focus:ring-accent/20",
    "transition-colors",
  ].join(" ");

  const labelCls =
    "text-[11px] font-semibold uppercase tracking-widest text-zinc-500 mb-1 block";

  return (
    /* ── Backdrop ── */
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-sm"
      onClick={onClose}
    >
      {/* ── Panel ── */}
      <div
        className={[
          "relative w-full max-w-2xl mx-4",
          "bg-surface-1 border border-border rounded-2xl shadow-card-hover",
          "animate-fade-in max-h-[90vh] overflow-y-auto",
        ].join(" ")}
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="sticky top-0 bg-surface-1 border-b border-border flex items-center justify-between px-5 pt-5 pb-4">
          <div>
            <h2 className="text-[15px] font-semibold text-zinc-100">
              {profile ? "Edit Remote Machine" : "Add Remote Machine"}
            </h2>
            <p className="text-[12px] text-zinc-500 mt-0.5">
              Configure offline Fleet Vault node details and environment variables.
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="text-zinc-600 hover:text-zinc-300 p-1.5 rounded-lg hover:bg-surface-3 transition-colors flex-shrink-0"
            aria-label="Close"
          >
            <svg
              width="14"
              height="14"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="2.5"
              strokeLinecap="round"
            >
              <path d="M18 6 6 18M6 6l12 12" />
            </svg>
          </button>
        </div>

        {/* Form body */}
        <form onSubmit={handleSubmit} className="px-5 py-4 space-y-4">
          {/* Grid: Node Name, IP, OS Type, Username */}
          <div className="grid grid-cols-2 gap-4">
            <div>
              <label className={labelCls}>
                Node Name <span className="text-accent normal-case tracking-normal font-normal ml-0.5">*</span>
              </label>
              <input
                ref={nodeNameRef}
                type="text"
                value={form.nodeName}
                onChange={(e) => patch("nodeName", e.target.value)}
                placeholder="e.g., ubuntu-box"
                className={inputCls}
              />
            </div>

            <div>
              <label className={labelCls}>
                IP Address <span className="text-accent normal-case tracking-normal font-normal ml-0.5">*</span>
              </label>
              <input
                type="text"
                value={form.ipAddress}
                onChange={(e) => patch("ipAddress", e.target.value)}
                placeholder="e.g., 192.168.1.100"
                className={inputCls}
              />
            </div>

            <div>
              <label className={labelCls}>OS Type</label>
              <select
                value={form.osType}
                onChange={(e) => patch("osType", e.target.value as "windows" | "linux" | "macos")}
                className={inputCls}
              >
                <option value="linux">Linux</option>
                <option value="macos">macOS</option>
                <option value="windows">Windows</option>
              </select>
            </div>

            <div>
              <label className={labelCls}>
                Username <span className="text-accent normal-case tracking-normal font-normal ml-0.5">*</span>
              </label>
              <input
                type="text"
                value={form.username}
                onChange={(e) => patch("username", e.target.value)}
                placeholder="e.g., cloud-user"
                className={inputCls}
              />
            </div>
          </div>

          {/* Grid: Auth Method, Auth Secret */}
          <div className="grid grid-cols-2 gap-4">
            <div>
              <label className={labelCls}>Auth Method</label>
              <select
                value={form.authMethod}
                onChange={(e) => patch("authMethod", e.target.value as "password" | "ssh_key")}
                className={inputCls}
              >
                <option value="password">Password</option>
                <option value="ssh_key">SSH Key</option>
              </select>
            </div>

            <div>
              <label className={labelCls}>
                Auth Secret {profile ? "(leave blank to keep current)" : ""}
                <span className={!profile ? "text-accent normal-case tracking-normal font-normal ml-0.5" : ""}>
                  {!profile && "*"}
                </span>
              </label>
              <input
                type="password"
                value={form.authSecret}
                onChange={(e) => patch("authSecret", e.target.value)}
                placeholder={profile ? "(Unchanged)" : "Password or SSH key content"}
                className={inputCls}
              />
            </div>
          </div>

          {/* Full-width: Workspace Path */}
          <div>
            <label className={labelCls}>
              Default Workspace Path <span className="text-accent normal-case tracking-normal font-normal ml-0.5">*</span>
            </label>
            <input
              type="text"
              value={form.workspacePath}
              onChange={(e) => patch("workspacePath", e.target.value)}
              placeholder={DEFAULT_WORKSPACE_PATHS[form.osType]}
              className={inputCls}
            />
          </div>

          {/* Environment Variables Section */}
          <div className="rounded-xl border border-border p-4 bg-surface-2 space-y-3">
            <div className="flex items-center justify-between">
              <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">
                Environment Variables
              </h3>
              <button
                type="button"
                onClick={addEnvRow}
                className={[
                  "flex items-center gap-1.5 px-2.5 py-1 text-[11px] font-semibold",
                  "bg-accent/10 hover:bg-accent/20 border border-accent/25 text-accent",
                  "rounded-md transition-colors",
                ].join(" ")}
              >
                <svg
                  className="w-3 h-3"
                  viewBox="0 0 16 16"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.8"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                >
                  <path d="M8 3v10M3 8h10" />
                </svg>
                Add Variable
              </button>
            </div>

            {envRows.length === 0 ? (
              <p className="text-[11px] text-zinc-600 italic">No environment variables configured.</p>
            ) : (
              <div className="space-y-2">
                {envRows.map((row, index) => (
                  <div key={index} className="grid grid-cols-[1fr_1.5fr_auto] gap-2 items-start">
                    <input
                      type="text"
                      placeholder="KEY"
                      value={row.key}
                      onChange={(e) => setEnvRow(index, "key", e.target.value)}
                      className={[
                        inputCls.split(" ").slice(0, -1).join(" "),
                        "text-[11px] font-mono px-2.5 py-1.5",
                      ].join(" ")}
                    />
                    <input
                      type="text"
                      placeholder="value"
                      value={row.value}
                      onChange={(e) => setEnvRow(index, "value", e.target.value)}
                      className={[
                        inputCls.split(" ").slice(0, -1).join(" "),
                        "text-[11px] font-mono px-2.5 py-1.5",
                      ].join(" ")}
                    />
                    <button
                      type="button"
                      onClick={() => removeEnvRow(index)}
                      className={[
                        "px-2.5 py-1.5 rounded-md text-[11px] font-medium",
                        "border border-red-500/30 text-red-400",
                        "hover:bg-red-500/10 transition-colors",
                      ].join(" ")}
                    >
                      Remove
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>

          {verifyResult?.message && (
            <p
              className={[
                "text-[12px] border rounded-lg px-3 py-2",
                verifyResult.ok
                  ? "text-emerald-300 bg-emerald-500/10 border-emerald-500/25"
                  : "text-amber-300 bg-amber-500/10 border-amber-500/25",
              ].join(" ")}
            >
              {verifyResult.message}
            </p>
          )}

          {/* Error banner */}
          {error && (
            <p className="text-[12px] text-red-400 bg-red-500/10 border border-red-500/20 rounded-lg px-3 py-2">
              {error}
            </p>
          )}

          {/* Submit row */}
          <div className="flex items-center justify-between gap-2 pt-1 border-t border-border">
            <button
              type="button"
              onClick={handleVerifyConnection}
              disabled={submitting || verifying || deploying}
              className={[
                "text-[13px] font-medium px-4 py-2 rounded-lg transition-colors",
                submitting || verifying || deploying
                  ? "bg-zinc-700/50 text-zinc-500 cursor-not-allowed"
                  : "bg-surface-3 text-zinc-200 hover:bg-surface-2 border border-border",
              ].join(" ")}
            >
              {verifying ? "Verifying…" : "Verify Connection"}
            </button>

            <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              className="text-[13px] text-zinc-500 hover:text-zinc-300 px-4 py-2 rounded-lg hover:bg-surface-3 transition-colors"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={submitting || deploying}
              className={[
                "text-[13px] font-medium px-4 py-2 rounded-lg transition-colors",
                submitting || deploying
                  ? "bg-accent/30 text-accent/50 cursor-not-allowed"
                  : "bg-accent text-white hover:bg-accent/80",
              ].join(" ")}
            >
              {submitting ? "Saving…" : profile ? "Save Changes" : "Create Machine"}
            </button>
            {profile && onDeployStart && (
              <button
                type="button"
                onClick={handleDeployStart}
                disabled={submitting || verifying || deploying}
                className={[
                  "text-[13px] font-medium px-4 py-2 rounded-lg transition-colors",
                  submitting || verifying || deploying
                    ? "bg-emerald-600/20 text-emerald-500 cursor-not-allowed"
                    : "bg-emerald-600 text-white hover:bg-emerald-500",
                ].join(" ")}
              >
                {deploying ? "Deploying…" : "Deploy & Start"}
              </button>
            )}
            </div>
          </div>
        </form>
      </div>
    </div>
  );
}
